use super::color_masks::{
    build_rotoscoping_spline_json, emit_kdenlive_mask_apply, emit_kdenlive_mask_start_chain,
    emit_lumetri_as_kdenlive_filters, mask_blend_to_roto_alpha_op,
};
use crate::fcpxml::time::xml_escape;
use nle_core::{
    BlendMode, Clip, ClipSourceKind, ConversionMessage, ConversionOptions, ConversionReport,
    Marker, MediaAsset, MediaKind, NleError, NleFormat, NleResult, Project, ProjectWriter,
    Rational, RetimeInterpolation, Sequence, SequenceKind, Severity, SubtitleTrack, TextAlignment,
    TextStyle, TitleData, Track, TrackKind, Transition, flatten_nested_and_multicam_clips,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

pub struct KdenliveWriter;

impl ProjectWriter for KdenliveWriter {
    fn format(&self) -> NleFormat {
        NleFormat::Kdenlive
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_kdenlive_file(project, output_path, options)
    }
}

/// Write a Kdenlive (`.kdenlive` MLT 7 XML, `docproperties.version = 1.1`) project file,
/// plus companion `.ass` subtitle sidecars when sequences contain subtitle tracks.
pub fn write_kdenlive_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let mut messages: Vec<ConversionMessage> = Vec::new();
    let project_cow: Cow<'_, Project> = if options.flatten_nested_and_multicam {
        let mut cloned = project.clone();
        let flat = flatten_nested_and_multicam_clips(&mut cloned);
        messages.extend(flat.messages);
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(project)
    };
    let project = project_cow.as_ref();

    let mut selected_seqs: Vec<&Sequence> = if options.selected_sequence_ids.is_empty() {
        project.sequences.iter().collect()
    } else {
        project
            .sequences
            .iter()
            .filter(|s| options.selected_sequence_ids.contains(&s.id))
            .collect()
    };

    // Include any nested sequence dependencies referenced by selected sequences
    if !options.selected_sequence_ids.is_empty() {
        let mut needed: HashSet<String> = selected_seqs.iter().map(|s| s.id.clone()).collect();
        let mut changed = true;
        while changed {
            changed = false;
            let current_ids: Vec<String> = needed.iter().cloned().collect();
            for sid in current_ids {
                if let Some(seq) = project.sequences.iter().find(|s| s.id == sid) {
                    for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                        for clip in &tr.clips {
                            if clip.source_kind.is_nested_container()
                                && !clip.media_id.is_empty()
                                && needed.insert(clip.media_id.clone())
                            {
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
        selected_seqs = project
            .sequences
            .iter()
            .filter(|s| needed.contains(&s.id))
            .collect();
    }

    if selected_seqs.is_empty() {
        return Err(NleError::InvalidFormat(
            "No sequences selected for Kdenlive export".into(),
        ));
    }

    // Order sequences so nested dependencies appear before parents in MLT XML.
    // Primary sequence (the first non-compound timeline) becomes active timeline.
    let primary_seq_id = selected_seqs
        .iter()
        .find(|s| s.kind == SequenceKind::Timeline)
        .unwrap_or(&selected_seqs[0])
        .id
        .clone();
    let ordered_seqs = topo_order_sequences(&selected_seqs);

    let primary_seq = ordered_seqs
        .iter()
        .copied()
        .find(|s| s.id == primary_seq_id)
        .unwrap_or(ordered_seqs[0]);
    let profile_fps = primary_seq.frame_rate;
    let profile_w = primary_seq.width.max(1);
    let profile_h = primary_seq.height.max(1);
    let profile_par = primary_seq
        .metadata
        .get("pixel_aspect_ratio")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|&v| v.is_finite() && (0.05..=20.0).contains(&v));

    let root_dir_str = output_path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    // Assign stable Kdenlive UUIDs and numeric IDs to sequences & assets
    let mut seq_uuid_map: HashMap<String, String> = HashMap::new();
    let mut seq_kid_map: HashMap<String, usize> = HashMap::new();
    let mut next_kid = 3usize;
    for seq in &ordered_seqs {
        let uuid_str = if seq.id.starts_with('{') && seq.id.ends_with('}') {
            seq.id.clone()
        } else {
            format!("{{{}}}", Uuid::new_v4())
        };
        seq_uuid_map.insert(seq.id.clone(), uuid_str);
        seq_kid_map.insert(seq.id.clone(), next_kid);
        next_kid += 1;
    }

    // Index MediaAssets and collect all used media paths
    let asset_by_id: HashMap<&str, &MediaAsset> = project
        .media_assets
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    let asset_by_path: HashMap<String, &MediaAsset> = project
        .media_assets
        .iter()
        .filter(|a| !a.path.is_empty())
        .map(|a| (a.path.to_ascii_lowercase(), a))
        .collect();

    struct BinAssetEntry {
        chain_id: String,
        kdenlive_id: usize,
        control_uuid: String,
        path: String,
        proxy_path: Option<String>,
        name: String,
        width: u32,
        height: u32,
        fps: Rational,
        duration_frames: i64,
        audio_channels: u32,
        audio_stream_channels: Vec<u32>,
        audio_sample_rate: u32,
        media_kind: MediaKind,
        folder_id: String,
        source_tc: String,
        description: Option<String>,
        rotation_deg: Option<u16>,
        tag_color: Option<String>,
        markers: Vec<Marker>,
    }

    let mut bin_assets: Vec<BinAssetEntry> = Vec::new();
    let mut bin_asset_idx_by_path: HashMap<String, usize> = HashMap::new();
    let mut bin_asset_idx_by_id: HashMap<String, usize> = HashMap::new();

    // Folder map (project bins -> kdenlive folder IDs starting at 10; folder 2 = Sequences)
    let mut folder_id_map: HashMap<String, usize> = HashMap::new();
    let mut path_to_folder: HashMap<String, String> = HashMap::new();
    let mut bins_created = 0usize;
    if options.include_bins {
        for (next_fid, bin) in (10usize..).zip(project.bins.iter()) {
            folder_id_map.insert(bin.id.clone(), next_fid);
            for mp in &bin.media_paths {
                path_to_folder.insert(mp.to_ascii_lowercase(), next_fid.to_string());
            }
            bins_created += 1;
        }
    }

    let mut next_chain_idx = 0usize;
    let mut next_producer_idx = 1usize; // producer0 is black_track
    let mut next_playlist_idx = 0usize;
    let mut next_tractor_idx = 0usize;
    let mut next_filter_idx = 0usize;
    let mut next_transition_idx = 0usize;
    let mut next_link_idx = 0usize;

    // Collect used media paths first if include_unused_media is false
    let mut used_paths: HashSet<String> = HashSet::new();
    for seq in &ordered_seqs {
        for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &tr.clips {
                if clip.source_kind == ClipSourceKind::Media && !clip.media_path.is_empty() {
                    used_paths.insert(clip.media_path.to_ascii_lowercase());
                }
            }
        }
    }

    // Register project media assets for main_bin
    for asset in &project.media_assets {
        if asset.path.is_empty() {
            continue;
        }
        let pkey = asset.path.to_ascii_lowercase();
        if !options.include_unused_media && !used_paths.contains(&pkey) {
            continue;
        }
        if bin_asset_idx_by_path.contains_key(&pkey) {
            continue;
        }
        let idx = bin_assets.len();
        let kid = next_kid;
        next_kid += 1;
        let chain_id = format!("bin_chain{idx}");
        let folder_id = path_to_folder
            .get(&pkey)
            .cloned()
            .unwrap_or_else(|| "-1".to_string());
        let description = asset
            .metadata
            .get("Description")
            .or_else(|| asset.metadata.get("Comments"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        bin_assets.push(BinAssetEntry {
            chain_id,
            kdenlive_id: kid,
            control_uuid: format!("{{{}}}", Uuid::new_v4()),
            path: asset.path.clone(),
            proxy_path: asset.proxy_path.clone(),
            name: asset.name.clone(),
            width: if asset.width > 0 { asset.width } else { profile_w },
            height: if asset.height > 0 {
                asset.height
            } else {
                profile_h
            },
            fps: if asset.frame_rate.num > 0 {
                asset.frame_rate
            } else {
                profile_fps
            },
            duration_frames: asset.duration_frames.max(250),
            audio_channels: asset.audio_channels,
            audio_stream_channels: asset.audio_stream_channels.clone(),
            audio_sample_rate: if asset.audio_sample_rate > 0 {
                asset.audio_sample_rate
            } else {
                48_000
            },
            media_kind: asset.media_kind,
            folder_id,
            source_tc: asset.source_tc_string.clone(),
            description,
            rotation_deg: asset.rotation_deg,
            tag_color: None,
            markers: Vec::new(),
        });
        bin_asset_idx_by_path.insert(pkey, idx);
        bin_asset_idx_by_id.insert(asset.id.clone(), idx);
    }

    // Ensure every timeline clip with a media_path has a registered bin asset
    for seq in &ordered_seqs {
        for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &tr.clips {
                if clip.source_kind != ClipSourceKind::Media || clip.media_path.is_empty() {
                    continue;
                }
                let pkey = clip.media_path.to_ascii_lowercase();
                if let Some(&idx) = bin_asset_idx_by_path.get(&pkey) {
                    if clip.source_out_frame > bin_assets[idx].duration_frames {
                        bin_assets[idx].duration_frames = clip.source_out_frame;
                    }
                    if options.include_clip_colors
                        && bin_assets[idx].tag_color.is_none()
                        && let Some(lbl) = &clip.label_name
                    {
                        bin_assets[idx].tag_color = Some(lbl.clone());
                    }
                    if options.include_markers {
                        for m in &clip.markers {
                            let src_frame = (clip.source_in_frame + m.frame).max(0);
                            if !bin_assets[idx]
                                .markers
                                .iter()
                                .any(|ex| ex.frame == src_frame && ex.comment == m.comment)
                            {
                                let mut bm = m.clone();
                                bm.frame = src_frame;
                                bin_assets[idx].markers.push(bm);
                            }
                        }
                    }
                    continue;
                }
                let idx = bin_assets.len();
                let kid = next_kid;
                next_kid += 1;
                let folder_id = path_to_folder
                    .get(&pkey)
                    .cloned()
                    .unwrap_or_else(|| "-1".to_string());
                let mut init_markers = Vec::new();
                if options.include_markers {
                    for m in &clip.markers {
                        let mut bm = m.clone();
                        bm.frame = (clip.source_in_frame + m.frame).max(0);
                        init_markers.push(bm);
                    }
                }
                bin_assets.push(BinAssetEntry {
                    chain_id: format!("bin_chain{idx}"),
                    kdenlive_id: kid,
                    control_uuid: format!("{{{}}}", Uuid::new_v4()),
                    path: clip.media_path.clone(),
                    proxy_path: None,
                    name: clip.name.clone(),
                    width: if clip.source_width > 0 {
                        clip.source_width
                    } else {
                        profile_w
                    },
                    height: if clip.source_height > 0 {
                        clip.source_height
                    } else {
                        profile_h
                    },
                    fps: clip.source_fps,
                    duration_frames: clip
                        .source_out_frame
                        .max(clip.duration_frames())
                        .max(250),
                    audio_channels: if tr.kind == TrackKind::Audio {
                        tr.audio_channels.max(clip.audio_channel).max(1)
                    } else {
                        2
                    },
                    audio_stream_channels: Vec::new(),
                    audio_sample_rate: 48_000,
                    media_kind: clip.media_kind,
                    folder_id,
                    source_tc: String::new(),
                    description: None,
                    rotation_deg: None,
                    tag_color: if options.include_clip_colors {
                        clip.label_name.clone()
                    } else {
                        None
                    },
                    markers: init_markers,
                });
                bin_asset_idx_by_path.insert(pkey, idx);
                if !clip.media_id.is_empty() {
                    bin_asset_idx_by_id.insert(clip.media_id.clone(), idx);
                }
            }
        }
    }

    // ── Start Building MLT XML ───────────────────────────────────────────────
    let mut xml = String::with_capacity(16 * 1024);
    xml.push_str("<?xml version='1.0' encoding='utf-8'?>\n");
    xml.push_str(&format!(
        "<mlt LC_NUMERIC=\"en_US.UTF-8\" producer=\"main_bin\" root=\"{}\" version=\"7.28.0\">\n",
        xml_escape(&root_dir_str)
    ));

    // <profile>
    let (sar_n, sar_d) = ratio_from_par(profile_par.unwrap_or(1.0));
    let (dar_n, dar_d) = reduced_ratio(
        (profile_w as i64).saturating_mul(sar_n),
        (profile_h as i64).saturating_mul(sar_d),
    );
    let colorspace_num = match project
        .color_config
        .working_space
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
    {
        s if s.contains("2020") => "2020",
        s if s.contains("601") => "601",
        _ => "709",
    };
    xml.push_str(&format!(
        " <profile colorspace=\"{colorspace_num}\" description=\"{profile_w}x{profile_h} {} fps\" display_aspect_den=\"{dar_d}\" display_aspect_num=\"{dar_n}\" frame_rate_den=\"{}\" frame_rate_num=\"{}\" height=\"{profile_h}\" progressive=\"1\" sample_aspect_den=\"{sar_d}\" sample_aspect_num=\"{sar_n}\" width=\"{profile_w}\"/>\n",
        profile_fps.label(),
        profile_fps.den,
        profile_fps.num,
    ));

    // black_track producer0
    let max_dur_frames = ordered_seqs
        .iter()
        .map(|s| s.computed_duration_frames())
        .max()
        .unwrap_or(250)
        .max(250);
    let black_out = format_mlt_clock(
        max_dur_frames.saturating_add((profile_fps.as_f64().round() as i64).saturating_mul(300)),
        profile_fps,
    );
    xml.push_str(&format!(
        " <producer id=\"producer0\" in=\"00:00:00.000\" out=\"{black_out}\">\n\
         \x20 <property name=\"length\">2147483647</property>\n\
         \x20 <property name=\"eof\">continue</property>\n\
         \x20 <property name=\"resource\">black</property>\n\
         \x20 <property name=\"aspect_ratio\">1</property>\n\
         \x20 <property name=\"mlt_service\">color</property>\n\
         \x20 <property name=\"kdenlive:playlistid\">black_track</property>\n\
         \x20 <property name=\"mlt_image_format\">rgba</property>\n\
         \x20 <property name=\"set.test_audio\">0</property>\n\
         \x20</producer>\n"
    ));

    let mut total_v_clips = 0usize;
    let mut total_a_clips = 0usize;
    let mut total_markers = 0usize;
    let mut total_grades = 0usize;
    let mut extra_bin_producers: Vec<(String, i64)> = Vec::new(); // (producer_id, dur_frames) for titles/colors
    let mut companion_subtitle_files: Vec<(std::path::PathBuf, String)> = Vec::new();

    // ── Emit each Sequence (tracks + sequence tractor) ───────────────────────
    for (seq_order_idx, seq) in ordered_seqs.iter().enumerate() {
        let seq_fps = seq.frame_rate;
        let seq_fps_f = seq_fps.as_f64().max(1.0);
        let seq_w = seq.width.max(1);
        let seq_h = seq.height.max(1);
        let seq_uuid = seq_uuid_map[&seq.id].clone();
        let seq_kid = seq_kid_map[&seq.id];
        let seq_dur = seq.computed_duration_frames().max(1);

        // Track tractors emitted in MLT order:
        // Audio tracks REVERSED (A_N .. A1), then Video tracks FORWARD (V1 .. V_M)
        struct EmittedTrackInfo {
            tractor_id: String,
            kind: TrackKind,
            hide_attr: Option<&'static str>,
            transitions: Vec<Transition>,
        }
        let mut emitted_tracks: Vec<EmittedTrackInfo> = Vec::new();
        // link_group_id -> Vec<(group_track_idx, start_frame)>
        let mut link_groups: BTreeMap<String, Vec<(usize, i64)>> = BTreeMap::new();

        // Build ordered slice of tracks: reversed audio, then forward video
        let track_refs: Vec<(&Track, TrackKind)> = seq
            .audio_tracks
            .iter()
            .rev()
            .map(|t| (t, TrackKind::Audio))
            .chain(seq.video_tracks.iter().map(|t| (t, TrackKind::Video)))
            .collect();

        for (group_track_idx, (track, kind)) in track_refs.into_iter().enumerate() {
            let pl_a_id = format!("playlist{next_playlist_idx}");
            next_playlist_idx += 1;
            let pl_b_id = format!("playlist{next_playlist_idx}");
            next_playlist_idx += 1;
            let tr_id = format!("tractor{next_tractor_idx}");
            next_tractor_idx += 1;

            let mut sorted_clips: Vec<&Clip> = track.clips.iter().collect();
            sorted_clips.sort_by_key(|c| (c.start_frame, c.end_frame));

            // Plan dual-playlist same-track mixes (`trackmodel.cpp:2150-2205`, `2773-2850`):
            // When a transition bridges two adjacent clips `i` and `i+1` on the same track,
            // alternate `i+1` onto the opposite sub-playlist (A <-> B), extend their in/out
            // handles across the overlap, and emit the mix `<transition>` inside the track tractor.
            struct TrackMixPlan<'a> {
                in_frame: i64,
                out_frame: i64,
                mix_cut: i64,
                reverse: bool,
                transition: &'a Transition,
            }

            let n_clips = sorted_clips.len();
            let mut clip_playlist: Vec<usize> = vec![0; n_clips];
            let mut clip_start_ext: Vec<i64> = sorted_clips.iter().map(|c| c.start_frame).collect();
            let mut clip_end_ext: Vec<i64> = sorted_clips.iter().map(|c| c.end_frame).collect();
            let mut clip_left_shift_seq: Vec<i64> = vec![0; n_clips];
            let mut track_mixes: Vec<TrackMixPlan<'_>> = Vec::new();
            let mut matched_transition_indices: HashSet<usize> = HashSet::new();

            if n_clips >= 2 && !track.transitions.is_empty() {
                for i in 0..(n_clips - 1) {
                    let c1 = sorted_clips[i];
                    let c2 = sorted_clips[i + 1];
                    let cut = c1.end_frame;
                    if (c2.start_frame - cut).abs() > 1 {
                        continue;
                    }
                    // Find a track transition spanning this cut
                    let found = track.transitions.iter().enumerate().find(|(tidx, tr)| {
                        !matched_transition_indices.contains(tidx)
                            && tr.start_frame < cut
                            && tr.end_frame > cut
                    });
                    let Some((tidx, tr)) = found else {
                        continue;
                    };

                    // Only apply dual-playlist overlap for normal 100% forward clips (skip speed
                    // ramps, freeze frames, and constant/reversed retimes whose source ranges
                    // or clip-relative time maps would slip out of sync when left-extended).
                    let is_retimed = |c: &Clip| {
                        let is_speed_ramp = c.speed_keyframes.len() >= 2;
                        let is_freeze =
                            c.speed_percent.abs() < 1e-4 && c.speed_keyframes.is_empty();
                        let is_const_retime = !is_speed_ramp
                            && !is_freeze
                            && ((c.speed_percent - 100.0).abs() > 0.05 || c.reversed);
                        is_speed_ramp || is_freeze || is_const_retime
                    };
                    if is_retimed(c1) || is_retimed(c2) {
                        continue;
                    }

                    let src2_fps = c2.source_fps.as_f64().max(1.0);
                    let avail_left_seq =
                        ((c2.source_in_frame.max(0) as f64) * (seq_fps_f / src2_fps)).floor()
                            as i64;
                    let gap_to_c2 = (c2.start_frame - cut).max(0);
                    let max_left = (cut - c1.start_frame - 1)
                        .max(0)
                        .min((avail_left_seq - gap_to_c2).max(0));
                    let max_right = (c2.end_frame - cut - 1).max(0);
                    let ext_left = (cut - tr.start_frame).clamp(0, max_left);
                    let ext_right = (tr.end_frame - cut).clamp(0, max_right);
                    if ext_left + ext_right <= 0 {
                        continue;
                    }

                    // Ensure extending c1 right / c2 left does not collide with an earlier clip
                    // on the same sub-playlist.
                    let pl1 = clip_playlist[i];
                    let pl2 = 1 - pl1;
                    let prev_on_pl2_end = (0..i)
                        .rev()
                        .find(|&k| clip_playlist[k] == pl2)
                        .map(|k| clip_end_ext[k])
                        .unwrap_or(0);
                    let eff_in = (cut - ext_left).max(prev_on_pl2_end);
                    let eff_left = (c2.start_frame - eff_in).max(0);
                    let mix_cut = (cut - eff_in).max(0);
                    let eff_out = cut + ext_right;
                    if eff_out <= eff_in {
                        continue;
                    }

                    clip_playlist[i + 1] = pl2;
                    clip_end_ext[i] = eff_out;
                    clip_start_ext[i + 1] = eff_in;
                    clip_left_shift_seq[i + 1] = eff_left;
                    matched_transition_indices.insert(tidx);
                    track_mixes.push(TrackMixPlan {
                        in_frame: eff_in,
                        out_frame: eff_out,
                        mix_cut,
                        reverse: pl1 == 1,
                        transition: tr,
                    });
                }
            }

            let remaining_transitions: Vec<Transition> = track
                .transitions
                .iter()
                .enumerate()
                .filter(|(tidx, _)| !matched_transition_indices.contains(tidx))
                .map(|(_, tr)| tr.clone())
                .collect();

            let mut playlist_bodies = [String::new(), String::new()];
            let mut cursors = [0i64, 0i64];
            let mut track_max_frame = 0i64;

            for (clip_idx, clip) in sorted_clips.into_iter().enumerate() {
                let pl_idx = clip_playlist[clip_idx];
                let start = clip_start_ext[clip_idx].max(cursors[pl_idx]);
                let dur = (clip_end_ext[clip_idx] - start).max(0);
                if dur <= 0 {
                    continue;
                }
                let left_shift_seq = clip_left_shift_seq[clip_idx];
                if start > cursors[pl_idx] {
                    let gap = start - cursors[pl_idx];
                    playlist_bodies[pl_idx].push_str(&format!(
                        "  <blank length=\"{}\"/>\n",
                        format_mlt_clock(gap, seq_fps)
                    ));
                }

                // Resolve producer ID for this clip
                let (producer_id, entry_in_f, entry_out_f, clip_kid) =
                    match clip.source_kind {
                        ClipSourceKind::NestedSequence
                        | ClipSourceKind::CompoundClip
                        | ClipSourceKind::MulticamClip => {
                            if let Some(target_uuid) = seq_uuid_map.get(&clip.media_id) {
                                let tin = (clip.source_in_frame - left_shift_seq).max(0);
                                let tout = (tin + dur - 1).max(tin);
                                let tkid = seq_kid_map.get(&clip.media_id).copied().unwrap_or(3);
                                (target_uuid.clone(), tin, tout, tkid)
                            } else {
                                // Fallback placeholder if nested target wasn't included
                                let pid = format!("producer{next_producer_idx}");
                                next_producer_idx += 1;
                                let kid = next_kid;
                                next_kid += 1;
                                emit_color_producer(&mut xml, &pid, kid, &clip.name, "0x000000ff", dur, seq_fps);
                                (pid, 0, dur - 1, kid)
                            }
                        }
                        ClipSourceKind::Title => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            let td = clip.title_data.clone().unwrap_or_else(|| TitleData {
                                text: clip.name.clone(),
                                ..Default::default()
                            });
                            emit_title_producer(&mut xml, &pid, kid, &clip.name, &td, dur, seq_w, seq_h, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::AdjustmentLayer => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            emit_color_producer(&mut xml, &pid, kid, &clip.name, "0x00000000", dur, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            messages.push(ConversionMessage {
                                severity: Severity::Info,
                                code: "KDENLIVE_ADJUSTMENT_LAYER".into(),
                                sequence: Some(seq.name.clone()),
                                clip: Some(clip.name.clone()),
                                message: "Adjustment layer exported as transparent clip placeholder in Kdenlive.".into(),
                            });
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::SolidColor => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            let sc = clip.solid_color.unwrap_or_default();
                            let a = (sc.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                            let hex = format!(
                                "0x{:02x}{:02x}{:02x}{:02x}",
                                sc.color_rgb[0], sc.color_rgb[1], sc.color_rgb[2], a
                            );
                            emit_color_producer(&mut xml, &pid, kid, &clip.name, &hex, dur, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::Media if clip.media_path.is_empty() => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            emit_color_producer(&mut xml, &pid, kid, &clip.name, "0x000000ff", dur, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::Media => {
                            let pkey = clip.media_path.to_ascii_lowercase();
                            let bidx = bin_asset_idx_by_path
                                .get(&pkey)
                                .copied()
                                .or_else(|| bin_asset_idx_by_id.get(&clip.media_id).copied());
                            let (kid, cuuid, asset_dur, asset_audio_ch, asset_kind) =
                                if let Some(bi) = bidx {
                                    let b = &bin_assets[bi];
                                    (
                                        b.kdenlive_id,
                                        b.control_uuid.clone(),
                                        b.duration_frames,
                                        b.audio_channels,
                                        b.media_kind,
                                    )
                                } else {
                                    let k = next_kid;
                                    next_kid += 1;
                                    (
                                        k,
                                        format!("{{{}}}", Uuid::new_v4()),
                                        clip.source_out_frame.max(dur).max(250),
                                        2,
                                        clip.media_kind,
                                    )
                                };

                            let matched_asset = asset_by_id
                                .get(clip.media_id.as_str())
                                .copied()
                                .or_else(|| asset_by_path.get(&pkey).copied());
                            let src_fps = clip.source_fps;
                            let fps_scale = seq_fps_f / src_fps.as_f64().max(1.0);
                            let in_seq_f = (((clip.source_in_frame.max(0) as f64) * fps_scale)
                                .round() as i64)
                                .saturating_sub(left_shift_seq)
                                .max(0);
                            let out_seq_f =
                                ((clip.source_out_frame.max(clip.source_in_frame.max(0)) as f64)
                                    * fps_scale)
                                    .round() as i64;
                            let is_freeze = clip.speed_percent.abs() < 1e-4
                                && clip.speed_keyframes.is_empty();
                            let is_speed_ramp = clip.speed_keyframes.len() >= 2;
                            let is_const_retime = !is_speed_ramp
                                && !is_freeze
                                && ((clip.speed_percent - 100.0).abs() > 0.05 || clip.reversed);

                            let asset_dur_seq =
                                ((asset_dur as f64) * fps_scale).round().max(1.0) as i64;
                            if is_speed_ramp || is_freeze {
                                // Emit <chain> with <link> timeremap
                                let cid = format!("chain{next_chain_idx}");
                                next_chain_idx += 1;
                                let lid = format!("link{next_link_idx}");
                                next_link_idx += 1;
                                let time_map = if is_freeze {
                                    let hold_sec = clip.source_in_frame.max(0) as f64
                                        / src_fps.as_f64().max(1.0);
                                    let dur_clock = format_mlt_clock(dur, seq_fps);
                                    format!("00:00:00.000={hold_sec:.6};{dur_clock}={hold_sec:.6}")
                                } else {
                                    clip.speed_keyframes
                                        .iter()
                                        .map(|k| {
                                            let t_f = (k.timeline_sec * seq_fps_f).round() as i64;
                                            format!(
                                                "{}={:.6}",
                                                format_mlt_clock(t_f, seq_fps),
                                                k.source_sec.max(0.0)
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join(";")
                                };
                                let img_mode = match clip.retime_interpolation {
                                    RetimeInterpolation::FrameBlending => "blend",
                                    _ => "nearest",
                                };
                                let pitch_flag = if clip.maintain_audio_pitch.unwrap_or(false) {
                                    "1"
                                } else {
                                    "0"
                                };
                                let chain_dur = dur.max(asset_dur_seq);
                                emit_media_chain(
                                    &mut xml,
                                    &cid,
                                    kid,
                                    &cuuid,
                                    &clip.media_path,
                                    chain_dur,
                                    seq_fps,
                                    kind,
                                    clip.enabled,
                                    clip.audio_channel,
                                    asset_audio_ch,
                                    asset_kind,
                                    matched_asset,
                                    Some((&lid, &time_map, img_mode, pitch_flag)),
                                );
                                (cid, 0, dur - 1, kid)
                            } else if is_const_retime {
                                // Emit <producer> with mlt_service="timewarp"
                                let pid = format!("producer{next_producer_idx}");
                                next_producer_idx += 1;
                                let mut spd = clip.speed_percent / 100.0;
                                if clip.reversed && spd > 0.0 {
                                    spd = -spd;
                                }
                                let abs_spd = spd.abs().max(0.01);
                                let warped_in = if spd > 0.0 {
                                    (in_seq_f as f64 / abs_spd).round() as i64
                                } else {
                                    ((asset_dur_seq.saturating_sub(out_seq_f)).max(0) as f64
                                        / abs_spd)
                                        .round() as i64
                                };
                                let warped_out = (warped_in + dur - 1).max(warped_in);
                                let warped_len = ((asset_dur_seq as f64 / abs_spd).ceil() as i64)
                                    .max(warped_out + 1)
                                    .max(1);
                                emit_timewarp_producer(
                                    &mut xml,
                                    &pid,
                                    kid,
                                    &cuuid,
                                    &clip.media_path,
                                    spd,
                                    clip.maintain_audio_pitch.unwrap_or(false),
                                    warped_len,
                                    seq_fps,
                                    kind,
                                    clip.enabled,
                                    clip.audio_channel,
                                    asset_kind,
                                    matched_asset,
                                );
                                (pid, warped_in, warped_out, kid)
                            } else {
                                // Normal 100% media <chain>
                                let cid = format!("chain{next_chain_idx}");
                                next_chain_idx += 1;
                                let tout = (in_seq_f + dur - 1).max(in_seq_f);
                                let chain_dur = asset_dur_seq.max(tout + 1);
                                emit_media_chain(
                                    &mut xml,
                                    &cid,
                                    kid,
                                    &cuuid,
                                    &clip.media_path,
                                    chain_dur,
                                    seq_fps,
                                    kind,
                                    clip.enabled,
                                    clip.audio_channel,
                                    asset_audio_ch,
                                    asset_kind,
                                    matched_asset,
                                    None,
                                );
                                (cid, in_seq_f, tout, kid)
                            }
                        }
                    };

                // Record link group membership
                if let Some(gid) = &clip.link_group_id {
                    link_groups
                        .entry(gid.clone())
                        .or_default()
                        .push((group_track_idx, start));
                }

                // Emit <entry> + clip-level filters
                let in_clock = format_mlt_clock(entry_in_f, seq_fps);
                let out_clock = format_mlt_clock(entry_out_f, seq_fps);
                playlist_bodies[pl_idx].push_str(&format!(
                    "  <entry in=\"{in_clock}\" out=\"{out_clock}\" producer=\"{}\">\n",
                    xml_escape(&producer_id)
                ));
                playlist_bodies[pl_idx].push_str(&format!(
                    "   <property name=\"kdenlive:id\">{clip_kid}</property>\n"
                ));
                if !clip.enabled {
                    playlist_bodies[pl_idx]
                        .push_str("   <property name=\"kdenlive:disabled\">1</property>\n");
                }

                let filter_origin_in_f = entry_in_f.saturating_add(left_shift_seq);
                total_grades += emit_clip_filters(
                    &mut playlist_bodies[pl_idx],
                    clip,
                    kind,
                    entry_in_f,
                    entry_out_f,
                    filter_origin_in_f,
                    dur,
                    seq_w,
                    seq_h,
                    seq_fps,
                    options.include_lumetri_grades,
                    &mut next_filter_idx,
                );

                playlist_bodies[pl_idx].push_str("  </entry>\n");

                cursors[pl_idx] = start + dur;
                track_max_frame = track_max_frame.max(cursors[pl_idx]);

                match kind {
                    TrackKind::Video => total_v_clips += 1,
                    TrackKind::Audio => total_a_clips += 1,
                }
            }

            // Emit Playlist A & Playlist B
            xml.push_str(&format!(" <playlist id=\"{pl_a_id}\">\n"));
            if kind == TrackKind::Audio {
                xml.push_str("  <property name=\"kdenlive:audio_track\">1</property>\n");
            }
            xml.push_str(&playlist_bodies[0]);
            xml.push_str(" </playlist>\n");

            if playlist_bodies[1].is_empty() && kind != TrackKind::Audio {
                xml.push_str(&format!(" <playlist id=\"{pl_b_id}\"/>\n"));
            } else {
                xml.push_str(&format!(" <playlist id=\"{pl_b_id}\">\n"));
                if kind == TrackKind::Audio {
                    xml.push_str("  <property name=\"kdenlive:audio_track\">1</property>\n");
                }
                xml.push_str(&playlist_bodies[1]);
                xml.push_str(" </playlist>\n");
            }

            // Emit Track Tractor
            let track_out_attr = if track_max_frame > 0 {
                format!(
                    " out=\"{}\"",
                    format_mlt_clock(track_max_frame - 1, seq_fps)
                )
            } else {
                String::new()
            };
            xml.push_str(&format!(
                " <tractor id=\"{tr_id}\" in=\"00:00:00.000\"{track_out_attr}>\n"
            ));
            if kind == TrackKind::Audio {
                xml.push_str("  <property name=\"kdenlive:audio_track\">1</property>\n");
            }
            if !track.name.is_empty() {
                xml.push_str(&format!(
                    "  <property name=\"kdenlive:track_name\">{}</property>\n",
                    xml_escape(&track.name)
                ));
            }
            if track.locked {
                xml.push_str("  <property name=\"kdenlive:locked_track\">1</property>\n");
            }
            xml.push_str("  <property name=\"kdenlive:trackheight\">57</property>\n");
            xml.push_str("  <property name=\"kdenlive:timeline_active\">1</property>\n");
            let inner_hide = if kind == TrackKind::Audio {
                "video"
            } else {
                "audio"
            };
            xml.push_str(&format!(
                "  <track hide=\"{inner_hide}\" producer=\"{pl_a_id}\"/>\n"
            ));
            xml.push_str(&format!(
                "  <track hide=\"{inner_hide}\" producer=\"{pl_b_id}\"/>\n"
            ));

            // Emit native Kdenlive same-track mix transitions inside this track tractor
            for mix in &track_mixes {
                emit_same_track_mix_transition(
                    &mut xml,
                    mix.transition,
                    kind,
                    mix.in_frame,
                    mix.out_frame,
                    mix.mix_cut,
                    mix.reverse,
                    seq_fps,
                    &mut next_transition_idx,
                );
            }

            if kind == TrackKind::Audio {
                let f_vol = format!("filter{next_filter_idx}");
                next_filter_idx += 1;
                let f_pan = format!("filter{next_filter_idx}");
                next_filter_idx += 1;
                let f_lvl = format!("filter{next_filter_idx}");
                next_filter_idx += 1;
                let vol_has_gain = track.volume_db.is_finite() && track.volume_db.abs() > 1e-3;
                let vol_level_prop = if vol_has_gain {
                    format!(
                        "   <property name=\"level\">{:.6}</property>\n",
                        track.volume_db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0)
                    )
                } else {
                    String::new()
                };
                let vol_disable = if vol_has_gain { 0 } else { 1 };
                let pan_active = track.pan.is_finite() && track.pan.abs() > 1e-3;
                let pan_start = ((track.pan.clamp(-100.0, 100.0) + 100.0) / 200.0).clamp(0.0, 1.0);
                let pan_disable = if pan_active { 0 } else { 1 };
                xml.push_str(&format!(
                    "  <filter id=\"{f_vol}\">\n\
                     \x20  <property name=\"window\">75</property>\n\
                     \x20  <property name=\"max_gain\">20dB</property>\n\
                     {vol_level_prop}\
                     \x20  <property name=\"channel_mask\">-1</property>\n\
                     \x20  <property name=\"mlt_service\">volume</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"disable\">{vol_disable}</property>\n\
                     \x20 </filter>\n\
                     \x20 <filter id=\"{f_pan}\">\n\
                     \x20  <property name=\"channel\">-1</property>\n\
                     \x20  <property name=\"mlt_service\">panner</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"start\">{pan_start:.6}</property>\n\
                     \x20  <property name=\"disable\">{pan_disable}</property>\n\
                     \x20 </filter>\n\
                     \x20 <filter id=\"{f_lvl}\">\n\
                     \x20  <property name=\"iec_scale\">0</property>\n\
                     \x20  <property name=\"prefix\">meta.media.audio_level.</property>\n\
                     \x20  <property name=\"mlt_service\">audiolevel</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"dbpeak\">1</property>\n\
                     \x20  <property name=\"disable\">1</property>\n\
                     \x20 </filter>\n"
                ));
            }
            xml.push_str(" </tractor>\n");

            let hide_attr = match kind {
                TrackKind::Audio if track.muted => Some("audio"),
                TrackKind::Video if !track.enabled => Some("video"),
                _ => None,
            };
            emitted_tracks.push(EmittedTrackInfo {
                tractor_id: tr_id,
                kind,
                hide_attr,
                transitions: remaining_transitions,
            });
        }

        // ── Emit Sequence Tractor ────────────────────────────────────────────
        let seq_out_clock = format_mlt_clock((seq_dur - 1).max(0), seq_fps);
        let seq_dur_clock = format_mlt_clock(seq_dur, seq_fps);
        xml.push_str(&format!(
            " <tractor id=\"{}\" in=\"00:00:00.000\" out=\"{seq_out_clock}\">\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:uuid\">{}</property>\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:clipname\">{}</property>\n",
            xml_escape(&seq.name)
        ));
        xml.push_str("  <property name=\"kdenlive:sequenceproperties.hasAudio\">1</property>\n");
        xml.push_str("  <property name=\"kdenlive:sequenceproperties.hasVideo\">1</property>\n");
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.tracksCount\">{}</property>\n",
            emitted_tracks.len()
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.documentuuid\">{}</property>\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:control_uuid\">{}</property>\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:duration\">{seq_dur_clock}</property>\n"
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:maxduration\">{seq_dur}</property>\n"
        ));
        xml.push_str("  <property name=\"kdenlive:producer_type\">17</property>\n");
        xml.push_str(&format!(
            "  <property name=\"kdenlive:id\">{seq_kid}</property>\n"
        ));
        xml.push_str("  <property name=\"kdenlive:clip_type\">0</property>\n");
        xml.push_str("  <property name=\"kdenlive:folderid\">2</property>\n");
        if let (Some(zi), Some(zo)) = (seq.mark_in, seq.mark_out)
            && zo > zi
        {
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.zonein\">{zi}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.zoneout\">{zo}</property>\n"
            ));
        }

        // Groups JSON
        let groups_json = build_groups_json(&link_groups);
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.groups\">{}</property>\n",
            xml_escape(&groups_json)
        ));

        // Guides (sequence markers, including ranged duration in frames per MarkerListModel::toJson)
        let guides_json = if options.include_markers {
            let mut marker_entries = Vec::new();
            for m in &seq.markers {
                marker_entries.push(serde_json::json!({
                    "comment": if !m.comment.is_empty() { &m.comment } else { &m.name },
                    "pos": m.frame.max(0),
                    "duration": if m.duration_frames > 1 { m.duration_frames } else { 0 },
                    "type": marker_color_to_category_index(&m.color),
                }));
                total_markers += 1;
            }
            serde_json::to_string_pretty(&marker_entries).unwrap_or_else(|_| "[]".to_string())
        } else {
            "[]".to_string()
        };
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.guides\">{}</property>\n",
            xml_escape(&guides_json)
        ));

        // Subtitles sidecars (`.ass`) — emit ALL non-empty subtitle tracks into `subtitlesList`
        let mut subtitle_filter_filename: Option<String> = None;
        let non_empty_sub_tracks: Vec<&SubtitleTrack> = seq
            .subtitle_tracks
            .iter()
            .filter(|t| !t.cues.is_empty())
            .collect();
        if !non_empty_sub_tracks.is_empty() {
            let base_name = output_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("project.kdenlive");
            let mut sub_list_entries = Vec::with_capacity(non_empty_sub_tracks.len());
            for (sub_idx, sub_track) in non_empty_sub_tracks.iter().enumerate() {
                let ass_filename = if seq_order_idx == 0 && sub_idx == 0 {
                    format!("{base_name}.ass")
                } else if seq_order_idx == 0 {
                    format!("{base_name}.track{}.ass", sub_idx + 1)
                } else if sub_idx == 0 {
                    format!("{base_name}.{}.ass", seq_order_idx + 1)
                } else {
                    format!("{base_name}.{}.track{}.ass", seq_order_idx + 1, sub_idx + 1)
                };
                let ass_path = output_path
                    .parent()
                    .map(|p| p.join(&ass_filename))
                    .unwrap_or_else(|| std::path::PathBuf::from(&ass_filename));
                let ass_content = render_ass_subtitles(sub_track, seq_w, seq_h, seq_fps);
                companion_subtitle_files.push((ass_path.clone(), ass_content));
                if sub_idx == 0 {
                    subtitle_filter_filename = Some(ass_filename.clone());
                }
                sub_list_entries.push(serde_json::json!({
                    "file": ass_path.to_string_lossy(),
                    "id": sub_idx,
                    "name": sub_track.name,
                }));
            }
            let sub_list_str = serde_json::to_string_pretty(&sub_list_entries)
                .unwrap_or_else(|_| "[]".to_string());
            let first_enabled = non_empty_sub_tracks[0].enabled;
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.hidesubtitle\">{}</property>\n",
                if first_enabled { 0 } else { 1 }
            ));
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.subtitlesList\">{}</property>\n",
                xml_escape(&sub_list_str)
            ));
        }

        // Sequence <track> references: track 0 = producer0 (black_track), 1..=N = track tractors
        xml.push_str("  <track producer=\"producer0\"/>\n");
        for et in &emitted_tracks {
            if let Some(hide) = et.hide_attr {
                xml.push_str(&format!(
                    "  <track hide=\"{hide}\" producer=\"{}\"/>\n",
                    et.tractor_id
                ));
            } else {
                xml.push_str(&format!("  <track producer=\"{}\"/>\n", et.tractor_id));
            }
        }

        // Internal transitions + any unmatched standalone video transitions (e.g. head/tail dissolves)
        let mut prev_video_track_idx = 0usize;
        for (i, et) in emitted_tracks.iter().enumerate() {
            let b_track = i + 1;
            let a_track_for_video = if et.kind == TrackKind::Video {
                let lower = prev_video_track_idx;
                prev_video_track_idx = b_track;
                lower
            } else {
                0
            };
            // Only emit unmatched video transitions on the sequence tractor (audio `mix` is
            // track-tractor only per Kdenlive's `meltBuilder.cpp:321`).
            if et.kind == TrackKind::Video {
                for tr in &et.transitions {
                    let start = tr.start_frame.max(0);
                    let end_incl = (tr.end_frame - 1).max(start);
                    let tid = format!("transition{next_transition_idx}");
                    next_transition_idx += 1;
                    let (svc, kid) = map_transition_to_kdenlive_service(tr);
                    xml.push_str(&format!(
                        "  <transition id=\"{tid}\" in=\"{}\" out=\"{}\">\n\
                         \x20  <property name=\"a_track\">{a_track_for_video}</property>\n\
                         \x20  <property name=\"b_track\">{b_track}</property>\n\
                         \x20  <property name=\"mlt_service\">{svc}</property>\n\
                         \x20  <property name=\"kdenlive_id\">{kid}</property>\n\
                         \x20 </transition>\n",
                        format_mlt_clock(start, seq_fps),
                        format_mlt_clock(end_incl, seq_fps),
                    ));
                }
            }

            // Emit Kdenlive internal track mix / compositing transition
            let tid = format!("transition{next_transition_idx}");
            next_transition_idx += 1;
            if et.kind == TrackKind::Audio {
                xml.push_str(&format!(
                    "  <transition id=\"{tid}\">\n\
                     \x20  <property name=\"a_track\">0</property>\n\
                     \x20  <property name=\"b_track\">{b_track}</property>\n\
                     \x20  <property name=\"mlt_service\">mix</property>\n\
                     \x20  <property name=\"kdenlive_id\">mix</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"always_active\">1</property>\n\
                     \x20  <property name=\"accepts_blanks\">1</property>\n\
                     \x20  <property name=\"sum\">1</property>\n\
                     \x20 </transition>\n"
                ));
            } else {
                xml.push_str(&format!(
                    "  <transition id=\"{tid}\">\n\
                     \x20  <property name=\"a_track\">0</property>\n\
                     \x20  <property name=\"b_track\">{b_track}</property>\n\
                     \x20  <property name=\"compositing\">0</property>\n\
                     \x20  <property name=\"distort\">0</property>\n\
                     \x20  <property name=\"rotate_center\">0</property>\n\
                     \x20  <property name=\"mlt_service\">qtblend</property>\n\
                     \x20  <property name=\"kdenlive_id\">qtblend</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"always_active\">1</property>\n\
                     \x20 </transition>\n"
                ));
            }
        }

        // Internal master volume/panner + optional subtitle filter
        let mf_vol = format!("filter{next_filter_idx}");
        next_filter_idx += 1;
        let mf_pan = format!("filter{next_filter_idx}");
        next_filter_idx += 1;
        xml.push_str(&format!(
            "  <filter id=\"{mf_vol}\">\n\
             \x20  <property name=\"window\">75</property>\n\
             \x20  <property name=\"max_gain\">20dB</property>\n\
             \x20  <property name=\"channel_mask\">-1</property>\n\
             \x20  <property name=\"mlt_service\">volume</property>\n\
             \x20  <property name=\"internal_added\">237</property>\n\
             \x20  <property name=\"disable\">1</property>\n\
             \x20 </filter>\n\
             \x20 <filter id=\"{mf_pan}\">\n\
             \x20  <property name=\"channel\">-1</property>\n\
             \x20  <property name=\"mlt_service\">panner</property>\n\
             \x20  <property name=\"internal_added\">237</property>\n\
             \x20  <property name=\"start\">0.5</property>\n\
             \x20  <property name=\"disable\">1</property>\n\
             \x20 </filter>\n"
        ));

        if let Some(sub_fname) = subtitle_filter_filename {
            let sf_id = format!("filter{next_filter_idx}");
            next_filter_idx += 1;
            xml.push_str(&format!(
                "  <filter id=\"{sf_id}\">\n\
                 \x20  <property name=\"mlt_service\">avfilter.subtitles</property>\n\
                 \x20  <property name=\"av.alpha\">1</property>\n\
                 \x20  <property name=\"internal_added\">237</property>\n\
                 \x20  <property name=\"av.filename\">{}</property>\n\
                 \x20 </filter>\n",
                xml_escape(&sub_fname)
            ));
        }

        xml.push_str(" </tractor>\n");
    }

    // ── Emit Master Bin Chains for main_bin ──────────────────────────────────
    for b in &bin_assets {
        let prof_dur = nle_core::convert_frames(b.duration_frames, b.fps, profile_fps).max(1);
        let out_clock = format_mlt_clock(prof_dur.saturating_sub(1), profile_fps);
        xml.push_str(&format!(
            " <chain id=\"{}\" out=\"{out_clock}\">\n",
            b.chain_id
        ));
        xml.push_str(&format!(
            "  <property name=\"length\">{prof_dur}</property>\n",
        ));
        xml.push_str("  <property name=\"eof\">pause</property>\n");
        xml.push_str(&format!(
            "  <property name=\"resource\">{}</property>\n",
            xml_escape(&b.path)
        ));
        xml.push_str("  <property name=\"mlt_service\">avformat-novalidate</property>\n");
        xml.push_str("  <property name=\"seekable\">1</property>\n");
        xml.push_str(&format!(
            "  <property name=\"kdenlive:id\">{}</property>\n",
            b.kdenlive_id
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:control_uuid\">{}</property>\n",
            b.control_uuid
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:clipname\">{}</property>\n",
            xml_escape(&b.name)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:folderid\">{}</property>\n",
            b.folder_id
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.width\">{}</property>\n",
            b.width
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.height\">{}</property>\n",
            b.height
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_num\">{}</property>\n",
            b.fps.num
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_den\">{}</property>\n",
            b.fps.den
        ));
        if !b.source_tc.is_empty() && b.source_tc != "00:00:00:00" {
            xml.push_str(&format!(
                "  <property name=\"meta.attr.timecode.markup\">{}</property>\n",
                xml_escape(&b.source_tc)
            ));
        }
        if let Some(proxy) = &b.proxy_path
            && !proxy.is_empty()
        {
            xml.push_str(&format!(
                "  <property name=\"kdenlive:proxy\">{}</property>\n",
                xml_escape(proxy)
            ));
            xml.push_str(&format!(
                "  <property name=\"kdenlive:originalurl\">{}</property>\n",
                xml_escape(&b.path)
            ));
        }
        if let Some(desc) = &b.description
            && !desc.is_empty()
        {
            xml.push_str(&format!(
                "  <property name=\"kdenlive:description\">{}</property>\n",
                xml_escape(desc)
            ));
        }
        if let Some(rot) = b.rotation_deg
            && matches!(rot, 90 | 180 | 270)
        {
            xml.push_str(&format!("  <property name=\"rotate\">{rot}</property>\n"));
        }
        if let Some(tag_col) = &b.tag_color {
            let hex = label_color_to_hex(tag_col);
            xml.push_str(&format!(
                "  <property name=\"kdenlive:tags\">{hex}</property>\n"
            ));
        }
        if !b.markers.is_empty() {
            let marker_entries: Vec<serde_json::Value> = b
                .markers
                .iter()
                .map(|m| {
                    total_markers += 1;
                    serde_json::json!({
                        "comment": if !m.comment.is_empty() { &m.comment } else { &m.name },
                        "pos": m.frame.max(0),
                        "duration": if m.duration_frames > 1 { m.duration_frames } else { 0 },
                        "type": marker_color_to_category_index(&m.color),
                    })
                })
                .collect();
            let markers_json = serde_json::to_string(&marker_entries)
                .unwrap_or_else(|_| "[]".to_string());
            xml.push_str(&format!(
                "  <property name=\"kdenlive:markers\">{}</property>\n",
                xml_escape(&markers_json)
            ));
        }
        emit_stream_meta_props(
            &mut xml,
            b.media_kind,
            b.width,
            b.height,
            b.audio_channels,
            b.audio_sample_rate,
            &b.audio_stream_channels,
        );
        xml.push_str(" </chain>\n");
    }

    // ── Emit main_bin ────────────────────────────────────────────────────────
    let primary_uuid = seq_uuid_map[&primary_seq_id].clone();
    let active_uuid = project
        .active_sequence_id()
        .and_then(|aid| seq_uuid_map.get(aid))
        .cloned()
        .unwrap_or_else(|| primary_uuid.clone());
    let mut open_seq_uuids: Vec<String> = Vec::new();
    for oid in project.open_sequence_ids() {
        if let Some(u) = seq_uuid_map.get(&oid)
            && !open_seq_uuids.contains(u)
        {
            open_seq_uuids.push(u.clone());
        }
    }
    if !open_seq_uuids.contains(&active_uuid) {
        open_seq_uuids.push(active_uuid.clone());
    }
    let open_sequences_prop = open_seq_uuids.join(";");
    let doc_audio_channels = ordered_seqs
        .iter()
        .flat_map(|s| {
            s.audio_buses
                .iter()
                .map(|b| b.channels)
                .chain(s.audio_tracks.iter().map(|t| t.audio_channels))
        })
        .max()
        .map(|ch| if ch >= 6 { 6 } else { 2 })
        .unwrap_or(2);
    xml.push_str(" <playlist id=\"main_bin\">\n");
    xml.push_str("  <property name=\"kdenlive:folder.-1.2\">Sequences</property>\n");
    xml.push_str("  <property name=\"kdenlive:sequenceFolder\">2</property>\n");
    if options.include_bins {
        for bin in &project.bins {
            if let Some(&fid) = folder_id_map.get(&bin.id) {
                let parent_fid = bin
                    .parent_id
                    .as_ref()
                    .and_then(|pid| folder_id_map.get(pid))
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "-1".to_string());
                xml.push_str(&format!(
                    "  <property name=\"kdenlive:folder.{parent_fid}.{fid}\">{}</property>\n",
                    xml_escape(&bin.name)
                ));
            }
        }
    }
    xml.push_str(&format!(
        "  <property name=\"kdenlive:docproperties.audioChannels\">{doc_audio_channels}</property>\n"
    ));
    xml.push_str("  <property name=\"kdenlive:docproperties.kdenliveversion\">26.08.0</property>\n");
    xml.push_str("  <property name=\"kdenlive:docproperties.version\">1.1</property>\n");
    xml.push_str("  <property name=\"kdenlive:docproperties.patchversion\">1</property>\n");
    xml.push_str(&format!(
        "  <property name=\"kdenlive:docproperties.uuid\">{}</property>\n",
        xml_escape(&primary_uuid)
    ));
    xml.push_str(&format!(
        "  <property name=\"kdenlive:docproperties.opensequences\">{}</property>\n",
        xml_escape(&open_sequences_prop)
    ));
    xml.push_str(&format!(
        "  <property name=\"kdenlive:docproperties.activetimeline\">{}</property>\n",
        xml_escape(&active_uuid)
    ));
    xml.push_str(&format!(
        "  <property name=\"kdenlive:docproperties.guidesCategories\">{}</property>\n",
        xml_escape(DEFAULT_GUIDES_CATEGORIES_JSON)
    ));
    xml.push_str("  <property name=\"xml_retain\">1</property>\n");

    for seq in &ordered_seqs {
        let suuid = &seq_uuid_map[&seq.id];
        xml.push_str(&format!(
            "  <entry in=\"00:00:00.000\" out=\"00:00:00.000\" producer=\"{}\"/>\n",
            xml_escape(suuid)
        ));
    }
    for b in &bin_assets {
        let prof_dur = nle_core::convert_frames(b.duration_frames, b.fps, profile_fps).max(1);
        let out_clock = format_mlt_clock(prof_dur.saturating_sub(1), profile_fps);
        xml.push_str(&format!(
            "  <entry in=\"00:00:00.000\" out=\"{out_clock}\" producer=\"{}\"/>\n",
            b.chain_id
        ));
    }
    for (pid, dur) in &extra_bin_producers {
        let out_clock = format_mlt_clock((dur - 1).max(0), profile_fps);
        xml.push_str(&format!(
            "  <entry in=\"00:00:00.000\" out=\"{out_clock}\" producer=\"{pid}\"/>\n"
        ));
    }
    xml.push_str(" </playlist>\n");

    // ── Project Tractor ──────────────────────────────────────────────────────
    let proj_tractor_id = format!("tractor{next_tractor_idx}");
    let active_seq = ordered_seqs
        .iter()
        .copied()
        .find(|s| seq_uuid_map.get(&s.id).is_some_and(|u| u == &active_uuid))
        .unwrap_or(primary_seq);
    let active_out = format_mlt_clock(
        (active_seq.computed_duration_frames() - 1).max(0),
        active_seq.frame_rate,
    );
    xml.push_str(&format!(
        " <tractor id=\"{proj_tractor_id}\" in=\"00:00:00.000\" out=\"{active_out}\">\n\
         \x20 <property name=\"kdenlive:projectTractor\">1</property>\n\
         \x20 <track in=\"00:00:00.000\" out=\"{active_out}\" producer=\"{}\"/>\n\
         \x20</tractor>\n\
         </mlt>\n",
        xml_escape(&active_uuid)
    ));

    // Atomically write output file + any companion `.ass` subtitle files
    nle_core::atomic_write_bytes(output_path, xml.as_bytes())?;
    for (ass_path, ass_content) in companion_subtitle_files {
        nle_core::atomic_write_bytes(&ass_path, ass_content.as_bytes())?;
    }

    Ok(ConversionReport {
        output_path: output_path.to_string_lossy().into_owned(),
        source_format: project.source_format,
        target_format: NleFormat::Kdenlive,
        sequences_converted: ordered_seqs.len(),
        video_clips_converted: total_v_clips,
        audio_clips_converted: total_a_clips,
        media_assets_linked: bin_assets.len(),
        bins_created,
        markers_written: total_markers,
        grades_attached: total_grades,
        effect_markers_injected: 0,
        messages,
    })
}

// ── Producer / Chain Emitters ────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn emit_media_chain(
    xml: &mut String,
    chain_id: &str,
    kdenlive_id: usize,
    control_uuid: &str,
    path: &str,
    dur_frames: i64,
    fps: Rational,
    track_kind: TrackKind,
    clip_enabled: bool,
    audio_channel: u32,
    asset_audio_channels: u32,
    asset_kind: MediaKind,
    matched_asset: Option<&MediaAsset>,
    timeremap: Option<(&str, &str, &str, &str)>,
) {
    let out_clock = format_mlt_clock((dur_frames - 1).max(0), fps);
    let svc = if timeremap.is_some() {
        "avformat"
    } else {
        "avformat-novalidate"
    };
    xml.push_str(&format!(" <chain id=\"{chain_id}\" out=\"{out_clock}\">\n"));
    xml.push_str(&format!("  <property name=\"length\">{dur_frames}</property>\n"));
    xml.push_str("  <property name=\"eof\">pause</property>\n");
    xml.push_str(&format!(
        "  <property name=\"resource\">{}</property>\n",
        xml_escape(path)
    ));
    xml.push_str(&format!("  <property name=\"mlt_service\">{svc}</property>\n"));
    xml.push_str("  <property name=\"seekable\">1</property>\n");
    xml.push_str(&format!(
        "  <property name=\"kdenlive:id\">{kdenlive_id}</property>\n"
    ));
    xml.push_str(&format!(
        "  <property name=\"kdenlive:control_uuid\">{control_uuid}</property>\n"
    ));

    if track_kind == TrackKind::Audio {
        let astream = resolve_audio_stream_idx(audio_channel, matched_asset);
        let audio_index = if asset_kind == MediaKind::Audio {
            astream
        } else {
            astream + 1
        };
        if clip_enabled {
            xml.push_str(&format!(
                "  <property name=\"audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">0</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        } else {
            // Kdenlive native disabled audio clip (`meltBuilder.cpp:755-763`, `clipmodel.cpp:992-995`)
            xml.push_str("  <property name=\"audio_index\">-1</property>\n");
            xml.push_str(&format!(
                "  <property name=\"kdenlive:audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        }
    } else if clip_enabled {
        xml.push_str("  <property name=\"video_index\">0</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">0</property>\n");
    } else {
        // Kdenlive native disabled video clip (`meltBuilder.cpp:755-763`)
        xml.push_str("  <property name=\"video_index\">-1</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">1</property>\n");
    }

    if let Some(a) = matched_asset {
        if a.width > 0 && a.height > 0 {
            xml.push_str(&format!(
                "  <property name=\"meta.media.width\">{}</property>\n",
                a.width
            ));
            xml.push_str(&format!(
                "  <property name=\"meta.media.height\">{}</property>\n",
                a.height
            ));
        }
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_num\">{}</property>\n",
            a.frame_rate.num
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_den\">{}</property>\n",
            a.frame_rate.den
        ));
        emit_stream_meta_props(
            xml,
            a.media_kind,
            a.width,
            a.height,
            asset_audio_channels.max(a.audio_channels),
            if a.audio_sample_rate > 0 {
                a.audio_sample_rate
            } else {
                48_000
            },
            &a.audio_stream_channels,
        );
    }

    if let Some((link_id, time_map, img_mode, pitch_flag)) = timeremap {
        xml.push_str(&format!(
            "  <link id=\"{link_id}\">\n\
             \x20  <property name=\"mlt_service\">timeremap</property>\n\
             \x20  <property name=\"pitch\">{pitch_flag}</property>\n\
             \x20  <property name=\"image_mode\">{img_mode}</property>\n\
             \x20  <property name=\"time_map\">{}</property>\n\
             \x20 </link>\n",
            xml_escape(time_map)
        ));
    }
    xml.push_str(" </chain>\n");
}

#[allow(clippy::too_many_arguments)]
fn emit_timewarp_producer(
    xml: &mut String,
    prod_id: &str,
    kdenlive_id: usize,
    control_uuid: &str,
    path: &str,
    speed: f64,
    maintain_pitch: bool,
    warped_len: i64,
    fps: Rational,
    track_kind: TrackKind,
    clip_enabled: bool,
    audio_channel: u32,
    asset_kind: MediaKind,
    matched_asset: Option<&MediaAsset>,
) {
    let out_clock = format_mlt_clock((warped_len - 1).max(0), fps);
    let res = format!("{speed:.6}:{path}");
    xml.push_str(&format!(
        " <producer id=\"{prod_id}\" in=\"00:00:00.000\" out=\"{out_clock}\">\n"
    ));
    xml.push_str(&format!("  <property name=\"length\">{warped_len}</property>\n"));
    xml.push_str("  <property name=\"eof\">pause</property>\n");
    xml.push_str(&format!(
        "  <property name=\"resource\">{}</property>\n",
        xml_escape(&res)
    ));
    xml.push_str(&format!(
        "  <property name=\"warp_speed\">{speed:.6}</property>\n"
    ));
    xml.push_str(&format!(
        "  <property name=\"warp_resource\">{}</property>\n",
        xml_escape(path)
    ));
    xml.push_str("  <property name=\"mlt_service\">timewarp</property>\n");
    xml.push_str(&format!(
        "  <property name=\"warp_pitch\">{}</property>\n",
        if maintain_pitch { 1 } else { 0 }
    ));
    xml.push_str("  <property name=\"seekable\">1</property>\n");
    xml.push_str(&format!(
        "  <property name=\"kdenlive:id\">{kdenlive_id}</property>\n"
    ));
    xml.push_str(&format!(
        "  <property name=\"kdenlive:control_uuid\">{control_uuid}</property>\n"
    ));
    if track_kind == TrackKind::Audio {
        let astream = resolve_audio_stream_idx(audio_channel, matched_asset);
        let audio_index = if asset_kind == MediaKind::Audio {
            astream
        } else {
            astream + 1
        };
        if clip_enabled {
            xml.push_str(&format!(
                "  <property name=\"audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">0</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        } else {
            xml.push_str("  <property name=\"audio_index\">-1</property>\n");
            xml.push_str(&format!(
                "  <property name=\"kdenlive:audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        }
    } else if clip_enabled {
        xml.push_str("  <property name=\"video_index\">0</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">0</property>\n");
    } else {
        xml.push_str("  <property name=\"video_index\">-1</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">1</property>\n");
    }
    if let Some(a) = matched_asset {
        if a.width > 0 && a.height > 0 {
            xml.push_str(&format!(
                "  <property name=\"meta.media.width\">{}</property>\n",
                a.width
            ));
            xml.push_str(&format!(
                "  <property name=\"meta.media.height\">{}</property>\n",
                a.height
            ));
        }
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_num\">{}</property>\n",
            a.frame_rate.num
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_den\">{}</property>\n",
            a.frame_rate.den
        ));
        emit_stream_meta_props(
            xml,
            a.media_kind,
            a.width,
            a.height,
            a.audio_channels.max(audio_channel),
            if a.audio_sample_rate > 0 {
                a.audio_sample_rate
            } else {
                48_000
            },
            &a.audio_stream_channels,
        );
    }
    xml.push_str(" </producer>\n");
}

fn emit_color_producer(
    xml: &mut String,
    prod_id: &str,
    kdenlive_id: usize,
    clip_name: &str,
    color_hex: &str,
    dur_frames: i64,
    fps: Rational,
) {
    let out_clock = format_mlt_clock((dur_frames - 1).max(0), fps);
    let len_clock = format_mlt_clock(dur_frames, fps);
    xml.push_str(&format!(
        " <producer id=\"{prod_id}\" in=\"00:00:00.000\" out=\"{out_clock}\">\n\
         \x20 <property name=\"length\">{len_clock}</property>\n\
         \x20 <property name=\"eof\">pause</property>\n\
         \x20 <property name=\"resource\">{color_hex}</property>\n\
         \x20 <property name=\"mlt_service\">color</property>\n\
         \x20 <property name=\"kdenlive:clipname\">{}</property>\n\
         \x20 <property name=\"kdenlive:id\">{kdenlive_id}</property>\n\
         \x20 <property name=\"kdenlive:clip_type\">2</property>\n\
         \x20 <property name=\"kdenlive:folderid\">-1</property>\n\
         \x20</producer>\n",
        xml_escape(clip_name)
    ));
}

#[allow(clippy::too_many_arguments)]
fn emit_title_producer(
    xml: &mut String,
    prod_id: &str,
    kdenlive_id: usize,
    clip_name: &str,
    td: &TitleData,
    dur_frames: i64,
    seq_w: u32,
    seq_h: u32,
    fps: Rational,
) {
    let out_clock = format_mlt_clock((dur_frames - 1).max(0), fps);
    let w = seq_w.max(1);
    let h = seq_h.max(1);
    let font = td.style.font_family.as_deref().unwrap_or("Arial");
    let px = (td.style.font_size.unwrap_or(64.0) * (h as f64 / 1080.0))
        .round()
        .max(8.0) as u32;
    let [r, g, b] = td.style.color_rgb.unwrap_or([255, 255, 255]);
    let style_lower = td
        .style
        .font_style
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let weight = if style_lower.contains("bold") {
        700
    } else {
        400
    };
    let italic = if style_lower.contains("italic") { 1 } else { 0 };
    let align_qt = match td.style.alignment {
        TextAlignment::Left => 1,
        TextAlignment::Right => 2,
        TextAlignment::Center => 4,
    };
    let shadow_flag = if td.style.shadow_enabled { 1 } else { 0 };
    let bg_color = if td.style.background_enabled {
        let [br, bg, bb] = td.style.background_rgb.unwrap_or([0, 0, 0]);
        format!("{br},{bg},{bb},255")
    } else {
        "0,0,0,0".to_string()
    };

    let line_count = td.text.lines().count().max(1) as f64;
    let max_chars = td
        .text
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(10)
        .max(1) as f64;
    let box_w = (max_chars * (px as f64) * 0.6).min(w as f64 * 0.9);
    let box_h = (line_count * (px as f64) * 1.25).min(h as f64 * 0.9);
    let cx = td.style.position_x.unwrap_or(0.5) * (w as f64);
    let cy = td.style.position_y.unwrap_or(0.5) * (h as f64);
    let pos_x = (cx - box_w * 0.5).round() as i64;
    let pos_y = (cy - box_h * 0.5).round() as i64;

    let inner_xml = format!(
        "<kdenlivetitle LC_NUMERIC=\"C\" duration=\"{dur_frames}\" height=\"{h}\" out=\"{}\" width=\"{w}\">\n\
         \x20 <item type=\"QGraphicsTextItem\" z-index=\"0\">\n\
         \x20  <position x=\"{pos_x}\" y=\"{pos_y}\">\n\
         \x20   <transform>1,0,0,0,1,0,0,0,1</transform>\n\
         \x20  </position>\n\
         \x20  <content alignment=\"{align_qt}\" box-height=\"{box_h:.1}\" box-width=\"{box_w:.1}\" font=\"{}\" font-color=\"{r},{g},{b},255\" font-italic=\"{italic}\" font-outline=\"0\" font-outline-color=\"0,0,0,255\" font-pixel-size=\"{px}\" font-underline=\"0\" font-weight=\"{weight}\" letter-spacing=\"0\" shadow=\"{shadow_flag};#64000000;3;3;3\" tab-width=\"80\">{}</content>\n\
         \x20 </item>\n\
         \x20<startviewport rect=\"0,0,{w},{h}\"/>\n\
         \x20<endviewport rect=\"0,0,{w},{h}\"/>\n\
         \x20<background color=\"{bg_color}\"/>\n\
         </kdenlivetitle>",
        (dur_frames - 1).max(0),
        xml_escape(font),
        xml_escape(&td.text),
    );

    xml.push_str(&format!(
        " <producer id=\"{prod_id}\" in=\"00:00:00.000\" out=\"{out_clock}\">\n\
         \x20 <property name=\"length\">{dur_frames}</property>\n\
         \x20 <property name=\"eof\">pause</property>\n\
         \x20 <property name=\"resource\"/>\n\
         \x20 <property name=\"mlt_service\">kdenlivetitle</property>\n\
         \x20 <property name=\"kdenlive:clipname\">{}</property>\n\
         \x20 <property name=\"kdenlive:id\">{kdenlive_id}</property>\n\
         \x20 <property name=\"kdenlive:clip_type\">2</property>\n\
         \x20 <property name=\"kdenlive:folderid\">-1</property>\n\
         \x20 <property name=\"meta.media.width\">{w}</property>\n\
         \x20 <property name=\"meta.media.height\">{h}</property>\n\
         \x20 <property name=\"xmldata\">{}</property>\n\
         \x20</producer>\n",
        xml_escape(clip_name),
        xml_escape(&inner_xml),
    ));
}

/// Map a 1-based canonical `audio_channel` to a 0-based FFmpeg/MLT audio stream index (`astream`)
/// using `matched_asset.audio_stream_channels` when known so channels within a single stereo/multi-channel
/// stream don't point past the available FFmpeg streams.
fn resolve_audio_stream_idx(audio_channel: u32, matched_asset: Option<&MediaAsset>) -> u32 {
    let ch1 = audio_channel.max(1);
    if let Some(asset) = matched_asset {
        if !asset.audio_stream_channels.is_empty() {
            let mut offset = 0u32;
            for (s_idx, &ch_count) in asset.audio_stream_channels.iter().enumerate() {
                let width = ch_count.max(1);
                if ch1 <= offset.saturating_add(width) {
                    return s_idx as u32;
                }
                offset = offset.saturating_add(width);
            }
            return asset.audio_stream_channels.len().saturating_sub(1) as u32;
        }
        // Single stream asset (no explicit multi-stream breakdown): channel lies within stream 0
        if asset.audio_channels >= ch1 {
            return 0;
        }
    }
    audio_channel.saturating_sub(1)
}

fn emit_stream_meta_props(
    xml: &mut String,
    media_kind: MediaKind,
    width: u32,
    height: u32,
    audio_channels: u32,
    sample_rate: u32,
    audio_stream_channels: &[u32],
) {
    let has_v = matches!(media_kind, MediaKind::Video | MediaKind::Image)
        || (width > 0 && height > 0 && media_kind != MediaKind::Audio);
    let mut stream_idx = 0usize;
    let audio_streams: Vec<u32> = if !audio_stream_channels.is_empty() {
        audio_stream_channels.iter().map(|&c| c.max(1)).collect()
    } else if audio_channels > 0 {
        vec![audio_channels]
    } else {
        Vec::new()
    };
    let total_streams = (if has_v { 1 } else { 0 }) + audio_streams.len();
    if total_streams == 0 {
        return;
    }
    xml.push_str(&format!(
        "  <property name=\"meta.media.nb_streams\">{total_streams}</property>\n"
    ));
    if has_v {
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.stream.type\">video</property>\n"
        ));
        if width > 0 && height > 0 {
            xml.push_str(&format!(
                "  <property name=\"meta.media.{stream_idx}.codec.width\">{width}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"meta.media.{stream_idx}.codec.height\">{height}</property>\n"
            ));
        }
        stream_idx += 1;
    }
    for ch in audio_streams {
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.stream.type\">audio</property>\n"
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.codec.channels\">{ch}</property>\n"
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.codec.sample_rate\">{sample_rate}</property>\n"
        ));
        stream_idx += 1;
    }
}

// ── Clip Filter Emitters ─────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn emit_clip_filters(
    out: &mut String,
    clip: &Clip,
    kind: TrackKind,
    entry_in_f: i64,
    entry_out_f: i64,
    filter_origin_in_f: i64,
    dur_f: i64,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    include_grades: bool,
    next_filter_idx: &mut usize,
) -> usize {
    let fps_f = seq_fps.as_f64().max(1.0);
    let mut grades_emitted = 0usize;
    let logical_dur_f = (entry_out_f - filter_origin_in_f + 1).max(1);

    if kind == TrackKind::Audio {
        // Audio fade-in (anchored at logical clip start `filter_origin_in_f`)
        if clip.fade_in_frames > 0 {
            let f_dur = clip.fade_in_frames.min(logical_dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"window\">75</property>\n\
                 \x20   <property name=\"max_gain\">20dB</property>\n\
                 \x20   <property name=\"channel_mask\">-1</property>\n\
                 \x20   <property name=\"mlt_service\">volume</property>\n\
                 \x20   <property name=\"kdenlive_id\">fadein</property>\n\
                 \x20   <property name=\"gain\">0</property>\n\
                 \x20   <property name=\"end\">1</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(filter_origin_in_f, seq_fps),
                format_mlt_clock(
                    filter_origin_in_f.saturating_add(f_dur - 1).min(entry_out_f),
                    seq_fps
                ),
            ));
        }

        // Audio fade-out
        if clip.fade_out_frames > 0 {
            let f_dur = clip.fade_out_frames.min(dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let f_in = (entry_out_f - f_dur + 1).max(entry_in_f);
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"window\">75</property>\n\
                 \x20   <property name=\"max_gain\">20dB</property>\n\
                 \x20   <property name=\"channel_mask\">-1</property>\n\
                 \x20   <property name=\"mlt_service\">volume</property>\n\
                 \x20   <property name=\"kdenlive_id\">fadeout</property>\n\
                 \x20   <property name=\"gain\">1</property>\n\
                 \x20   <property name=\"end\">0</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(f_in, seq_fps),
                format_mlt_clock(entry_out_f, seq_fps),
            ));
        }

        // Audio volume (static or keyframed in dB)
        if !clip.volume_keyframes.is_empty()
            || (clip.volume_db.is_finite() && clip.volume_db.abs() > 1e-4)
        {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let level_str = if clip.volume_keyframes.len() > 1 {
                clip.volume_keyframes
                    .iter()
                    .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
                    .map(|k| {
                        let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
                        let abs_f = filter_origin_in_f.saturating_add(offset).max(0);
                        format!("{}={:.3}", format_mlt_clock(abs_f, seq_fps), k.value)
                    })
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                let db = if clip.volume_db.is_finite() {
                    clip.volume_db
                } else {
                    0.0
                };
                format!(
                    "{}={:.3}",
                    format_mlt_clock(filter_origin_in_f, seq_fps),
                    db
                )
            };
            if !level_str.is_empty() {
                out.push_str(&format!(
                    "   <filter id=\"{fid}\">\n\
                     \x20   <property name=\"window\">75</property>\n\
                     \x20   <property name=\"max_gain\">20dB</property>\n\
                     \x20   <property name=\"level\">{level_str}</property>\n\
                     \x20   <property name=\"channel_mask\">-1</property>\n\
                     \x20   <property name=\"mlt_service\">volume</property>\n\
                     \x20   <property name=\"kdenlive_id\">volume</property>\n\
                     \x20  </filter>\n"
                ));
            }
        }

        // Audio pan
        if !clip.pan_keyframes.is_empty() || (clip.pan.is_finite() && clip.pan.abs() > 1e-3) {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let start_str = if clip.pan_keyframes.len() > 1 {
                clip.pan_keyframes
                    .iter()
                    .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
                    .map(|k| {
                        let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
                        let abs_f = filter_origin_in_f.saturating_add(offset).max(0);
                        let v = (k.value / 200.0 + 0.5).clamp(0.0, 1.0);
                        format!("{}={v:.4}", format_mlt_clock(abs_f, seq_fps))
                    })
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                let pan = if clip.pan.is_finite() { clip.pan } else { 0.0 };
                let v = (pan / 200.0 + 0.5).clamp(0.0, 1.0);
                format!("{v:.4}")
            };
            if !start_str.is_empty() {
                out.push_str(&format!(
                    "   <filter id=\"{fid}\">\n\
                     \x20   <property name=\"channel\">-1</property>\n\
                     \x20   <property name=\"mlt_service\">panner</property>\n\
                     \x20   <property name=\"kdenlive_id\">panner</property>\n\
                     \x20   <property name=\"start\">{start_str}</property>\n\
                     \x20  </filter>\n"
                ));
            }
        }

        // Audio pitch shift (`rbpitch` — `data/effects/rbpitchscale.xml`)
        if clip.pitch_semitones.is_finite() && clip.pitch_semitones.abs() > 1e-3 {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let pitchscale = 2.0_f64
                .powf(clip.pitch_semitones.clamp(-24.0, 24.0) / 12.0)
                .clamp(0.1, 10.0);
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">rbpitch</property>\n\
                 \x20   <property name=\"kdenlive_id\">rbpitch</property>\n\
                 \x20   <property name=\"pitchscale\">{pitchscale:.5}</property>\n\
                 \x20   <property name=\"stretch\">0</property>\n\
                 \x20   <property name=\"latency\">0</property>\n\
                 \x20  </filter>\n"
            ));
        }
    } else {
        // Video fade-in (`fade_from_black`, anchored at logical clip start `filter_origin_in_f`)
        if clip.fade_in_frames > 0 {
            let f_dur = clip.fade_in_frames.min(logical_dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"start\">1</property>\n\
                 \x20   <property name=\"level\">1</property>\n\
                 \x20   <property name=\"mlt_service\">brightness</property>\n\
                 \x20   <property name=\"kdenlive_id\">fade_from_black</property>\n\
                 \x20   <property name=\"alpha\">00:00:00.000=0;{}=1</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(filter_origin_in_f, seq_fps),
                format_mlt_clock(
                    filter_origin_in_f.saturating_add(f_dur - 1).min(entry_out_f),
                    seq_fps
                ),
                format_mlt_clock((f_dur - 1).max(0), seq_fps),
            ));
        }

        // Video fade-out (`fade_to_black`)
        if clip.fade_out_frames > 0 {
            let f_dur = clip.fade_out_frames.min(dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let f_in = (entry_out_f - f_dur + 1).max(entry_in_f);
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"start\">1</property>\n\
                 \x20   <property name=\"level\">1</property>\n\
                 \x20   <property name=\"mlt_service\">brightness</property>\n\
                 \x20   <property name=\"kdenlive_id\">fade_to_black</property>\n\
                 \x20   <property name=\"alpha\">00:00:00.000=1;{}=0</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(f_in, seq_fps),
                format_mlt_clock(entry_out_f, seq_fps),
                format_mlt_clock((f_dur - 1).max(0), seq_fps),
            ));
        }

        // Video Transform / Opacity / Blend / Anchor (`qtblend`)
        let has_anchor = clip.motion.anchor_x.abs() > 1e-4
            || clip.motion.anchor_y.abs() > 1e-4
            || !clip.motion.anchor_keyframes.is_empty();
        let has_transform = (clip.motion.scale - 100.0).abs() > 1e-3
            || clip.motion.scale_y.is_some()
            || clip.motion.position_x.abs() > 1e-4
            || clip.motion.position_y.abs() > 1e-4
            || clip.motion.rotation.abs() > 1e-3
            || has_anchor
            || clip.motion.has_any_keyframes()
            || (clip.opacity - 100.0).abs() > 1e-3
            || !clip.opacity_keyframes.is_empty()
            || !clip.blend_mode.is_normal();

        if has_transform {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let rect_str = build_qtblend_rect(
                clip,
                filter_origin_in_f,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
                seq_fps,
            );
            let rot_str = build_qtblend_rotation(clip, filter_origin_in_f, seq_fps);
            let comp_code = blend_mode_to_qtblend_code(clip.blend_mode);
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">qtblend</property>\n\
                 \x20   <property name=\"kdenlive_id\">qtblend</property>\n\
                 \x20   <property name=\"rect\">{rect_str}</property>\n\
                 \x20   <property name=\"rotation\">{rot_str}</property>\n\
                 \x20   <property name=\"compositing\">{comp_code}</property>\n\
                 \x20   <property name=\"distort\">{}</property>\n\
                 \x20   <property name=\"rotate_center\">1</property>\n",
                if clip.motion.scale_y.is_some() || !clip.motion.scale_y_keyframes.is_empty() {
                    1
                } else {
                    0
                }
            ));
            if has_anchor {
                let anchor_str = build_qtblend_anchor(clip, filter_origin_in_f, seq_fps);
                out.push_str(&format!(
                    "    <property name=\"rotate_anchor\">{anchor_str}</property>\n"
                ));
            }
            out.push_str("   </filter>\n");
        }

        // Video Flip H / Flip V
        if clip.motion.flip_h {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">avfilter.hflip</property>\n\
                 \x20   <property name=\"kdenlive_id\">avfilter.hflip</property>\n\
                 \x20  </filter>\n"
            ));
        }
        if clip.motion.flip_v {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">avfilter.vflip</property>\n\
                 \x20   <property name=\"kdenlive_id\">avfilter.vflip</property>\n\
                 \x20  </filter>\n"
            ));
        }

        // Video Crop: animated -> `qtcrop`, static -> `crop`
        let has_crop_kfs = clip.motion.crop_left_keyframes.len() > 1
            || clip.motion.crop_right_keyframes.len() > 1
            || clip.motion.crop_top_keyframes.len() > 1
            || clip.motion.crop_bottom_keyframes.len() > 1;
        if has_crop_kfs {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let rect_str = build_qtcrop_rect(
                clip,
                filter_origin_in_f,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
                seq_fps,
            );
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">qtcrop</property>\n\
                 \x20   <property name=\"kdenlive_id\">qtcrop</property>\n\
                 \x20   <property name=\"rect\">{rect_str}</property>\n\
                 \x20   <property name=\"radius\">0</property>\n\
                 \x20   <property name=\"circle\">0</property>\n\
                 \x20   <property name=\"color\">0x00000000</property>\n\
                 \x20  </filter>\n"
            ));
        } else if clip.motion.crop_left.abs() > 1e-3
            || clip.motion.crop_right.abs() > 1e-3
            || clip.motion.crop_top.abs() > 1e-3
            || clip.motion.crop_bottom.abs() > 1e-3
        {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let sw = clip.source_width.max(seq_w).max(1) as f64;
            let sh = clip.source_height.max(seq_h).max(1) as f64;
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">crop</property>\n\
                 \x20   <property name=\"kdenlive_id\">crop</property>\n\
                 \x20   <property name=\"left\">{}</property>\n\
                 \x20   <property name=\"right\">{}</property>\n\
                 \x20   <property name=\"top\">{}</property>\n\
                 \x20   <property name=\"bottom\">{}</property>\n\
                 \x20  </filter>\n",
                (clip.motion.crop_left / 100.0 * sw).round() as i64,
                (clip.motion.crop_right / 100.0 * sw).round() as i64,
                (clip.motion.crop_top / 100.0 * sh).round() as i64,
                (clip.motion.crop_bottom / 100.0 * sh).round() as i64,
            ));
        }

        // Structured Color Grading (`LumetriData` -> native Kdenlive color filters + optional masks)
        if include_grades {
            for grade in &clip.lumetri_effects {
                if emit_lumetri_as_kdenlive_filters(
                    out,
                    grade,
                    filter_origin_in_f,
                    entry_out_f,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                    seq_fps,
                    next_filter_idx,
                ) {
                    grades_emitted += 1;
                }
            }
        }
    }

    // Native MLT / Kdenlive effects + cross-NLE mapped Blur/Mosaic & masked effect pipelines
    for eff in &clip.effects {
        if eff.is_intrinsic {
            continue;
        }
        let mn_lower = eff.match_name.to_ascii_lowercase();

        // Standalone rotoscoping or parameterless frei0r.alphaspot mask effect
        let is_standalone_mask_effect = (mn_lower == "rotoscoping"
            || (mn_lower == "frei0r.alphaspot" && eff.parameters.is_empty()))
            && !eff.masks.is_empty()
            && kind == TrackKind::Video;
        if is_standalone_mask_effect {
            let mut emitted_any = false;
            let safe_w = seq_w.max(1) as f64;
            let safe_h = seq_h.max(1) as f64;
            for mask in &eff.masks {
                if (!mask.enabled && eff.enabled) || mask.is_ai_mask() {
                    continue;
                }
                if let Some(spline_json) = build_rotoscoping_spline_json(
                    mask,
                    filter_origin_in_f,
                    entry_out_f,
                    safe_w,
                    safe_h,
                    seq_fps,
                ) {
                    let (norm_blend, norm_invert) = mask.normalized_blend_and_invert();
                    let alpha_op = mask_blend_to_roto_alpha_op(norm_blend, !emitted_any);
                    emitted_any = true;
                    let fid = format!("filter{next_filter_idx}");
                    *next_filter_idx += 1;
                    let feather_px = if mask.feather.is_finite() {
                        (mask.feather * safe_w).round().clamp(0.0, 500.0) as i64
                    } else {
                        0
                    };
                    let disable_prop = if !eff.enabled {
                        "    <property name=\"disable\">1</property>\n"
                    } else {
                        ""
                    };
                    out.push_str(&format!(
                        "   <filter id=\"{fid}\">\n\
                         \x20   <property name=\"mlt_service\">rotoscoping</property>\n\
                         \x20   <property name=\"kdenlive_id\">rotoscoping</property>\n\
                         {disable_prop}\
                         \x20   <property name=\"spline\">{}</property>\n\
                         \x20   <property name=\"mode\">alpha</property>\n\
                         \x20   <property name=\"alpha_operation\">{alpha_op}</property>\n\
                         \x20   <property name=\"invert\">{}</property>\n\
                         \x20   <property name=\"feather\">{feather_px}</property>\n\
                         \x20   <property name=\"feather_passes\">1</property>\n\
                         \x20  </filter>\n",
                        xml_escape(&spline_json),
                        if norm_invert { 1 } else { 0 },
                    ));
                }
            }
            continue;
        }

        let is_mlt_native = mn_lower.starts_with("avfilter.")
            || mn_lower.starts_with("frei0r.")
            || mn_lower.starts_with("ladspa.")
            || mn_lower == "lift_gamma_gain"
            || mn_lower == "vidstab";

        // Also support cross-NLE native censoring Blur / Mosaic effects (with or without masks)
        let mapped_cross_nle: Option<(&str, Vec<(&str, String)>)> = if is_mlt_native {
            None
        } else if kind == TrackKind::Video
            && (mn_lower.contains("blur")
                || mn_lower.contains("gblur")
                || eff.display_name.to_ascii_lowercase().contains("gaussian blur"))
        {
            let sigma = eff
                .parameters
                .iter()
                .find(|p| {
                    let n = p.name.to_ascii_lowercase();
                    n.contains("blur") || n.contains("radius") || n.contains("sigma") || n.contains("amount")
                })
                .and_then(|p| p.value.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .map(|v| (v.abs() * 0.5).clamp(1.0, 100.0))
                .unwrap_or(20.0);
            Some(("avfilter.gblur", vec![("av.sigma", format!("{sigma:.2}"))]))
        } else if kind == TrackKind::Video
            && (mn_lower.contains("mosaic")
                || mn_lower.contains("pixel")
                || eff.display_name.to_ascii_lowercase().contains("mosaic")
                || eff.display_name.to_ascii_lowercase().contains("pixellate"))
        {
            Some((
                "frei0r.pixeliz0r",
                vec![
                    ("BlockSizeX", "0.04".to_string()),
                    ("BlockSizeY", "0.04".to_string()),
                ],
            ))
        } else {
            None
        };

        if !is_mlt_native && mapped_cross_nle.is_none() {
            continue;
        }

        let has_vector_masks =
            kind == TrackKind::Video && eff.masks.iter().any(|m| m.enabled && !m.is_ai_mask());
        let masked = if has_vector_masks {
            emit_kdenlive_mask_start_chain(
                out,
                &eff.masks,
                filter_origin_in_f,
                entry_out_f,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
                seq_fps,
                next_filter_idx,
            )
        } else {
            false
        };

        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        out.push_str(&format!("   <filter id=\"{fid}\">\n"));
        if let Some((svc_name, params)) = mapped_cross_nle {
            out.push_str(&format!(
                "    <property name=\"mlt_service\">{svc_name}</property>\n"
            ));
            out.push_str(&format!(
                "    <property name=\"kdenlive_id\">{svc_name}</property>\n"
            ));
            if !eff.enabled {
                out.push_str("    <property name=\"disable\">1</property>\n");
            }
            for (k, v) in params {
                out.push_str(&format!(
                    "    <property name=\"{k}\">{}</property>\n",
                    xml_escape(&v)
                ));
            }
        } else {
            out.push_str(&format!(
                "    <property name=\"mlt_service\">{}</property>\n",
                xml_escape(&eff.match_name)
            ));
            out.push_str(&format!(
                "    <property name=\"kdenlive_id\">{}</property>\n",
                xml_escape(&eff.match_name)
            ));
            if !eff.enabled {
                out.push_str("    <property name=\"disable\">1</property>\n");
            }
            for p in &eff.parameters {
                out.push_str(&format!(
                    "    <property name=\"{}\">{}</property>\n",
                    xml_escape(&p.name),
                    xml_escape(&p.value)
                ));
            }
        }
        out.push_str("   </filter>\n");

        if masked {
            emit_kdenlive_mask_apply(out, next_filter_idx);
        }
    }

    grades_emitted
}

fn map_transition_to_kdenlive_service(tr: &Transition) -> (&'static str, &'static str) {
    let lower = format!(
        "{} {}",
        tr.name.to_ascii_lowercase(),
        tr.effect_id.to_ascii_lowercase()
    );
    if lower.contains("wipe") {
        ("composite", "wipe")
    } else if lower.contains("slide") || lower.contains("push") {
        ("affine", "slide")
    } else {
        ("luma", "dissolve")
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_same_track_mix_transition(
    xml: &mut String,
    tr: &Transition,
    kind: TrackKind,
    in_frame: i64,
    out_frame: i64,
    mix_cut: i64,
    reverse: bool,
    seq_fps: Rational,
    next_transition_idx: &mut usize,
) {
    let tid = format!("transition{next_transition_idx}");
    *next_transition_idx += 1;
    let in_clock = format_mlt_clock(in_frame, seq_fps);
    let out_clock = format_mlt_clock((out_frame - 1).max(in_frame), seq_fps);

    if kind == TrackKind::Audio {
        // Kdenlive audio same-track mix (`trackmodel.cpp:2160-2172`)
        xml.push_str(&format!(
            "  <transition id=\"{tid}\" in=\"{in_clock}\" out=\"{out_clock}\">\n\
             \x20  <property name=\"a_track\">0</property>\n\
             \x20  <property name=\"b_track\">1</property>\n\
             \x20  <property name=\"start\">-1</property>\n\
             \x20  <property name=\"accepts_blanks\">1</property>\n\
             \x20  <property name=\"mlt_service\">mix</property>\n\
             \x20  <property name=\"kdenlive_id\">mix</property>\n\
             \x20  <property name=\"kdenlive:mixcut\">{mix_cut}</property>\n"
        ));
        if reverse {
            xml.push_str("   <property name=\"reverse\">1</property>\n");
        }
        xml.push_str("  </transition>\n");
    } else {
        // Kdenlive video same-track mix (`trackmodel.cpp:2174-2200`):
        // Always wire a_track=0 and b_track=1 so MLT never receives `a_track > b_track`.
        let (svc, kid) = map_transition_to_kdenlive_service(tr);
        let mix_kid = if svc == "luma" { "luma" } else { kid };
        xml.push_str(&format!(
            "  <transition id=\"{tid}\" in=\"{in_clock}\" out=\"{out_clock}\">\n\
             \x20  <property name=\"a_track\">0</property>\n\
             \x20  <property name=\"b_track\">1</property>\n\
             \x20  <property name=\"mlt_service\">{svc}</property>\n\
             \x20  <property name=\"kdenlive_id\">{mix_kid}</property>\n\
             \x20  <property name=\"kdenlive:mixcut\">{mix_cut}</property>\n"
        ));
        match svc {
            "luma" => {
                if reverse {
                    xml.push_str("   <property name=\"reverse\">1</property>\n");
                }
            }
            "composite" => {
                let geometry = if reverse {
                    "0=0% 0% 100% 100% 100%;-1=0% 0% 100% 100% 0%"
                } else {
                    "0=0% 0% 100% 100% 0%;-1=0% 0% 100% 100% 100%"
                };
                xml.push_str(&format!(
                    "   <property name=\"aligned\">0</property>\n\
                     \x20  <property name=\"fill\">1</property>\n\
                     \x20  <property name=\"geometry\">{geometry}</property>\n"
                ));
            }
            "affine" => {
                let rect = if reverse {
                    "0=0% 0% 100% 100% 100%;-1=-100% 0% 100% 100% 100%"
                } else {
                    "0=-100% 0% 100% 100% 100%;-1=0% 0% 100% 100% 100%"
                };
                xml.push_str(&format!(
                    "   <property name=\"rect\">{rect}</property>\n"
                ));
            }
            _ => {}
        }
        xml.push_str("  </transition>\n");
    }
}

fn build_qtblend_anchor(clip: &Clip, entry_in_f: i64, seq_fps: Rational) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    let kf_parts: Vec<String> = clip
        .motion
        .anchor_keyframes
        .iter()
        .filter(|k| k.time_sec.is_finite() && k.x.is_finite() && k.y.is_finite())
        .map(|k| {
            let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
            let abs_f = entry_in_f.saturating_add(offset).max(0);
            let ax = k.x + 0.5;
            let ay = 0.5 + k.y;
            format!("{}={ax:.4} {ay:.4}", format_mlt_clock(abs_f, seq_fps))
        })
        .collect();
    if !kf_parts.is_empty() {
        kf_parts.join(";")
    } else {
        let ax = if clip.motion.anchor_x.is_finite() {
            clip.motion.anchor_x + 0.5
        } else {
            0.5
        };
        let ay = if clip.motion.anchor_y.is_finite() {
            0.5 + clip.motion.anchor_y
        } else {
            0.5
        };
        format!("{}={ax:.4} {ay:.4}", format_mlt_clock(entry_in_f, seq_fps))
    }
}

fn build_qtcrop_rect(
    clip: &Clip,
    entry_in_f: i64,
    seq_w: f64,
    seq_h: f64,
    seq_fps: Rational,
) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    let mut times: Vec<f64> = vec![0.0];
    for list in [
        &clip.motion.crop_left_keyframes,
        &clip.motion.crop_right_keyframes,
        &clip.motion.crop_top_keyframes,
        &clip.motion.crop_bottom_keyframes,
    ] {
        for k in list {
            if !times.iter().any(|t| (t - k.time_sec).abs() < 1e-4) {
                times.push(k.time_sec);
            }
        }
    }
    times.sort_by(|a, b| a.total_cmp(b));

    let eval_scalar = |kfs: &[nle_core::ScalarKeyframe], fallback: f64, t: f64| -> f64 {
        if kfs.is_empty() {
            return fallback;
        }
        if kfs.len() == 1 || t <= kfs[0].time_sec {
            return kfs[0].value;
        }
        let last = kfs[kfs.len() - 1];
        if t >= last.time_sec {
            return last.value;
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = w[1].time_sec - w[0].time_sec;
                let a = if dt.abs() > 1e-9 {
                    (t - w[0].time_sec) / dt
                } else {
                    0.0
                };
                return w[0].value + (w[1].value - w[0].value) * a;
            }
        }
        last.value
    };

    times
        .into_iter()
        .map(|t| {
            let cl = eval_scalar(&clip.motion.crop_left_keyframes, clip.motion.crop_left, t);
            let cr = eval_scalar(&clip.motion.crop_right_keyframes, clip.motion.crop_right, t);
            let ct = eval_scalar(&clip.motion.crop_top_keyframes, clip.motion.crop_top, t);
            let cb = eval_scalar(
                &clip.motion.crop_bottom_keyframes,
                clip.motion.crop_bottom,
                t,
            );
            let x = (cl / 100.0 * seq_w).round() as i64;
            let y = (ct / 100.0 * seq_h).round() as i64;
            let w = ((100.0 - cl - cr).max(0.0) / 100.0 * seq_w).round() as i64;
            let h = ((100.0 - ct - cb).max(0.0) / 100.0 * seq_h).round() as i64;
            let offset = (t * fps_f).round().clamp(-1e12, 1e12) as i64;
            let abs_f = entry_in_f.saturating_add(offset).max(0);
            format!("{}={x} {y} {w} {h}", format_mlt_clock(abs_f, seq_fps))
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn label_color_to_hex(color: &str) -> &'static str {
    match color.trim().to_ascii_lowercase().as_str() {
        "purple" | "violet" | "lavender" | "magenta" => "#9b59b6",
        "blue" | "cerulean" | "sky" | "cobalt" => "#3daee9",
        "cyan" | "teal" | "aqua" => "#1abc9c",
        "green" | "forest" | "lime" | "mint" => "#1cdc9a",
        "yellow" | "mango" | "gold" => "#c9ce3b",
        "orange" | "apricot" => "#fdbc4b",
        "red" | "rose" | "coral" | "crimson" => "#da4453",
        "pink" | "fuchsia" => "#f477b4",
        _ => "#3daee9",
    }
}

fn build_qtblend_rect(
    clip: &Clip,
    entry_in_f: i64,
    seq_w: f64,
    seq_h: f64,
    seq_fps: Rational,
) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    // Collect all unique keyframe timestamps
    let mut times: Vec<f64> = Vec::new();
    for k in &clip.motion.position_keyframes {
        times.push(k.time_sec);
    }
    for k in &clip.motion.scale_keyframes {
        times.push(k.time_sec);
    }
    for k in &clip.motion.scale_y_keyframes {
        times.push(k.time_sec);
    }
    for k in &clip.opacity_keyframes {
        times.push(k.time_sec);
    }
    if times.is_empty() {
        times.push(0.0);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let eval_scalar = |kfs: &[nle_core::ScalarKeyframe], t: f64, fallback: f64| -> f64 {
        if kfs.is_empty() {
            return fallback;
        }
        if t <= kfs[0].time_sec {
            return kfs[0].value;
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            return kfs[kfs.len() - 1].value;
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = (w[1].time_sec - w[0].time_sec).max(1e-9);
                let a = (t - w[0].time_sec) / dt;
                return w[0].value + (w[1].value - w[0].value) * a;
            }
        }
        fallback
    };

    let eval_point = |kfs: &[nle_core::PointKeyframe], t: f64, fx: f64, fy: f64| -> (f64, f64) {
        if kfs.is_empty() {
            return (fx, fy);
        }
        if t <= kfs[0].time_sec {
            return (kfs[0].x, kfs[0].y);
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            return (kfs[kfs.len() - 1].x, kfs[kfs.len() - 1].y);
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = (w[1].time_sec - w[0].time_sec).max(1e-9);
                let a = (t - w[0].time_sec) / dt;
                return (
                    w[0].x + (w[1].x - w[0].x) * a,
                    w[0].y + (w[1].y - w[0].y) * a,
                );
            }
        }
        (fx, fy)
    };

    times
        .into_iter()
        .map(|t| {
            let (px, py) = eval_point(
                &clip.motion.position_keyframes,
                t,
                clip.motion.position_x,
                clip.motion.position_y,
            );
            let sx = eval_scalar(&clip.motion.scale_keyframes, t, clip.motion.scale);
            let sy = if !clip.motion.scale_y_keyframes.is_empty() {
                eval_scalar(
                    &clip.motion.scale_y_keyframes,
                    t,
                    clip.motion.scale_y.unwrap_or(sx),
                )
            } else {
                clip.motion.scale_y.unwrap_or(sx)
            };
            let op = eval_scalar(&clip.opacity_keyframes, t, clip.opacity) / 100.0;

            let w = (sx / 100.0) * seq_w;
            let h = (sy / 100.0) * seq_h;
            let cx = (px + 0.5) * seq_w;
            let cy = (-py + 0.5) * seq_h;
            let x = cx - w * 0.5;
            let y = cy - h * 0.5;
            let offset = (t * fps_f).round().clamp(-1e12, 1e12) as i64;
            let abs_f = entry_in_f.saturating_add(offset).max(0);
            format!(
                "{}={x:.2} {y:.2} {w:.2} {h:.2} {:.6}",
                format_mlt_clock(abs_f, seq_fps),
                op.clamp(0.0, 1.0)
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn build_qtblend_rotation(clip: &Clip, entry_in_f: i64, seq_fps: Rational) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    if clip.motion.rotation_keyframes.len() > 1 {
        clip.motion
            .rotation_keyframes
            .iter()
            .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
            .map(|k| {
                let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
                let abs_f = entry_in_f.saturating_add(offset).max(0);
                format!("{}={:.4}", format_mlt_clock(abs_f, seq_fps), k.value)
            })
            .collect::<Vec<_>>()
            .join(";")
    } else {
        let rot = if clip.motion.rotation.is_finite() {
            clip.motion.rotation
        } else {
            0.0
        };
        format!("{}={rot:.4}", format_mlt_clock(entry_in_f, seq_fps))
    }
}

fn blend_mode_to_qtblend_code(bm: BlendMode) -> i64 {
    match bm {
        BlendMode::Normal => 0,
        BlendMode::LinearDodgeAdd => 12,
        BlendMode::Multiply => 13,
        BlendMode::Screen => 14,
        BlendMode::Overlay => 15,
        BlendMode::Darken => 16,
        BlendMode::Lighten => 17,
        BlendMode::ColorDodge => 18,
        BlendMode::ColorBurn => 19,
        BlendMode::HardLight => 20,
        BlendMode::SoftLight => 21,
        BlendMode::Difference => 22,
        BlendMode::Exclusion => 23,
        _ => 0,
    }
}

// ── Groups, Markers, Subtitles, Formatting Helpers ───────────────────────────

fn build_groups_json(link_groups: &BTreeMap<String, Vec<(usize, i64)>>) -> String {
    let mut arr = Vec::new();
    for members in link_groups.values() {
        if members.len() < 2 {
            continue;
        }
        let children: Vec<serde_json::Value> = members
            .iter()
            .map(|(t_idx, start_f)| {
                serde_json::json!({
                    "data": format!("{t_idx}:{start_f}:-1"),
                    "leaf": "clip",
                    "type": "Leaf"
                })
            })
            .collect();
        arr.push(serde_json::json!({
            "children": children,
            "type": "AVSplit"
        }));
    }
    serde_json::to_string_pretty(&arr).unwrap_or_else(|_| "[]".to_string())
}

fn marker_color_to_category_index(color: &str) -> i64 {
    match color.trim().to_ascii_lowercase().as_str() {
        "purple" | "lavender" | "magenta" | "violet" => 0,
        "blue" | "cerulean" | "sky" => 1,
        "cyan" | "teal" => 2,
        "green" | "mint" | "forest" => 3,
        "yellow" | "lemon" | "sand" => 4,
        "orange" | "mango" | "peach" => 6,
        "red" | "rose" | "fuchsia" | "pink" => 8,
        _ => 1,
    }
}

fn render_ass_subtitles(
    track: &SubtitleTrack,
    width: u32,
    height: u32,
    fps: Rational,
) -> String {
    let fps_f = fps.as_f64().max(1.0);
    let raw_font = track.style.font_family.as_deref().unwrap_or("Arial");
    let font_clean: String = raw_font
        .chars()
        .filter(|&c| c != ',' && c != '\r' && c != '\n')
        .collect();
    let font = if font_clean.trim().is_empty() {
        "Arial"
    } else {
        font_clean.trim()
    };
    let size = track.style.font_size.unwrap_or(60.0) * (height as f64 / 1080.0);
    let primary = rgb_to_ass_color(track.style.color_rgb.unwrap_or([255, 255, 255]));
    let back = rgb_to_ass_color(track.style.background_rgb.unwrap_or([0, 0, 0]));
    let style_lower = track
        .style
        .font_style
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let bold = if style_lower.contains("bold") { -1 } else { 0 };
    let italic = if style_lower.contains("italic") { -1 } else { 0 };
    let border_style = if track.style.background_enabled { 3 } else { 1 };
    let shadow = if track.style.shadow_enabled { 2.0 } else { 0.0 };
    let alignment = ass_alignment(&track.style);

    let mut out = format!(
        "[Script Info]\n\
         ; Script generated by Aagedal NLE Project Converter\n\
         LayoutResX: {width}\n\
         LayoutResY: {height}\n\
         PlayResX: {width}\n\
         PlayResY: {height}\n\
         ScaledBorderAndShadow: yes\n\
         ScriptType: v4.00+\n\
         WrapStyle: 0\n\
         YCbCr Matrix: None\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,{font},{size:.2},{primary},&H000000FF,&H00000000,{back},{bold},{italic},0,0,100.00,100.00,0.00,0.00,{border_style},1.00,{shadow:.2},{alignment},40,40,40,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );

    for cue in &track.cues {
        if !cue.enabled || cue.end_frame <= cue.start_frame {
            continue;
        }
        let st = format_ass_timestamp(cue.start_frame as f64 / fps_f);
        let en = format_ass_timestamp(cue.end_frame as f64 / fps_f);
        let text = cue.text.replace('\r', "").replace('\n', "\\N");
        out.push_str(&format!("Dialogue: 0,{st},{en},Default,,0,0,0,,{text}\n"));
    }
    out
}

fn rgb_to_ass_color([r, g, b]: [u8; 3]) -> String {
    format!("&H00{b:02X}{g:02X}{r:02X}")
}

fn ass_alignment(style: &TextStyle) -> u8 {
    let base = match style.position_y {
        Some(y) if y < 0.33 => 7,
        Some(y) if y < 0.66 => 4,
        _ => 1,
    };
    match style.alignment {
        TextAlignment::Left => base,
        TextAlignment::Center => base + 1,
        TextAlignment::Right => base + 2,
    }
}

fn format_ass_timestamp(secs: f64) -> String {
    let total_cs = (secs.max(0.0) * 100.0).round() as u64;
    let h = total_cs / 360_000;
    let m = (total_cs / 6_000) % 60;
    let s = (total_cs / 100) % 60;
    let cs = total_cs % 100;
    format!("{h:02}:{m:02}:{s:02}.{cs:02}")
}

pub(crate) fn format_mlt_clock(frames: i64, fps: Rational) -> String {
    let f = frames.max(0) as f64;
    let total_ms = (f * (fps.den as f64) * 1000.0 / (fps.num.max(1) as f64)).round() as u64;
    let h = total_ms / 3_600_000;
    let m = (total_ms / 60_000) % 60;
    let s = (total_ms / 1_000) % 60;
    let ms = total_ms % 1_000;
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

fn topo_order_sequences<'a>(seqs: &[&'a Sequence]) -> Vec<&'a Sequence> {
    let by_id: HashMap<&str, &'a Sequence> = seqs.iter().map(|s| (s.id.as_str(), *s)).collect();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut visiting: HashSet<&str> = HashSet::new();
    let mut out: Vec<&'a Sequence> = Vec::with_capacity(seqs.len());

    fn visit<'a>(
        sid: &'a str,
        by_id: &HashMap<&'a str, &'a Sequence>,
        visited: &mut HashSet<&'a str>,
        visiting: &mut HashSet<&'a str>,
        out: &mut Vec<&'a Sequence>,
    ) {
        if visited.contains(sid) || visiting.contains(sid) {
            return;
        }
        let Some(&seq) = by_id.get(sid) else {
            return;
        };
        visiting.insert(sid);
        for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &tr.clips {
                if clip.source_kind.is_nested_container()
                    && let Some((&dep_key, _)) = by_id.get_key_value(clip.media_id.as_str())
                {
                    visit(dep_key, by_id, visited, visiting, out);
                }
            }
        }
        visiting.remove(sid);
        visited.insert(sid);
        out.push(seq);
    }

    for &seq in seqs {
        visit(seq.id.as_str(), &by_id, &mut visited, &mut visiting, &mut out);
    }
    out
}

fn ratio_from_par(par: f64) -> (i64, i64) {
    if (par - 1.0).abs() < 1e-3 {
        (1, 1)
    } else if (par - 4.0 / 3.0).abs() < 1e-3 {
        (4, 3)
    } else if (par - 1.5).abs() < 1e-3 {
        (3, 2)
    } else if (par - 2.0).abs() < 1e-3 {
        (2, 1)
    } else {
        reduced_ratio((par * 1000.0).round() as i64, 1000)
    }
}

fn reduced_ratio(a: i64, b: i64) -> (i64, i64) {
    if a <= 0 || b <= 0 {
        return (1, 1);
    }
    let mut x = a.unsigned_abs();
    let mut y = b.unsigned_abs();
    while y != 0 {
        let t = y;
        y = x % y;
        x = t;
    }
    let g = x.max(1) as i64;
    (a / g, b / g)
}

const DEFAULT_GUIDES_CATEGORIES_JSON: &str = r##"[
    {"color": "#9b59b6", "comment": "Category 1", "index": 0},
    {"color": "#3daee9", "comment": "Category 2", "index": 1},
    {"color": "#1abc9c", "comment": "Category 3", "index": 2},
    {"color": "#1cdc9a", "comment": "Category 4", "index": 3},
    {"color": "#c9ce3b", "comment": "Category 5", "index": 4},
    {"color": "#fdbc4b", "comment": "Category 6", "index": 5},
    {"color": "#f39c1f", "comment": "Category 7", "index": 6},
    {"color": "#f47750", "comment": "Category 8", "index": 7},
    {"color": "#da4453", "comment": "Category 9", "index": 8}
]"##;
