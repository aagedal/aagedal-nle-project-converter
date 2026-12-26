mod filters;
mod producers;
mod sequence;
mod subtitles;

use crate::fcpxml::time::xml_escape;
use filters::label_color_to_hex;
use nle_core::{
    ClipSourceKind, ConversionMessage, ConversionOptions, ConversionReport, Marker, MediaAsset,
    MediaKind, NleError, NleFormat, NleResult, Project, ProjectWriter, Rational, Sequence,
    SequenceKind, TrackKind, flatten_nested_and_multicam_clips,
};
use producers::emit_stream_meta_props;
use sequence::{KdenliveEmitContext, emit_sequences};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use subtitles::{
    DEFAULT_GUIDES_CATEGORIES_JSON, format_mlt_clock, marker_color_to_category_index,
    ratio_from_par, reduced_ratio, topo_order_sequences,
};
use uuid::Uuid;

pub(super) struct BinAssetEntry {
    pub(super) chain_id: String,
    pub(super) kdenlive_id: usize,
    pub(super) control_uuid: String,
    pub(super) path: String,
    pub(super) proxy_path: Option<String>,
    pub(super) name: String,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps: Rational,
    pub(super) duration_frames: i64,
    pub(super) audio_channels: u32,
    pub(super) audio_stream_channels: Vec<u32>,
    pub(super) audio_sample_rate: u32,
    pub(super) media_kind: MediaKind,
    pub(super) folder_id: String,
    pub(super) source_tc: String,
    pub(super) description: Option<String>,
    pub(super) rotation_deg: Option<u16>,
    pub(super) tag_color: Option<String>,
    pub(super) markers: Vec<Marker>,
}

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


    emit_sequences(KdenliveEmitContext {
        messages: &mut messages,
        output_path,
        options,
        ordered_seqs: &ordered_seqs,
        seq_uuid_map: &seq_uuid_map,
        seq_kid_map: &seq_kid_map,
        next_kid: &mut next_kid,
        asset_by_id: &asset_by_id,
        asset_by_path: &asset_by_path,
        bin_assets: &bin_assets,
        bin_asset_idx_by_path: &bin_asset_idx_by_path,
        bin_asset_idx_by_id: &bin_asset_idx_by_id,
        next_chain_idx: &mut next_chain_idx,
        next_producer_idx: &mut next_producer_idx,
        next_playlist_idx: &mut next_playlist_idx,
        next_tractor_idx: &mut next_tractor_idx,
        next_filter_idx: &mut next_filter_idx,
        next_transition_idx: &mut next_transition_idx,
        next_link_idx: &mut next_link_idx,
        xml: &mut xml,
        total_v_clips: &mut total_v_clips,
        total_a_clips: &mut total_a_clips,
        total_markers: &mut total_markers,
        total_grades: &mut total_grades,
        extra_bin_producers: &mut extra_bin_producers,
        companion_subtitle_files: &mut companion_subtitle_files,
    });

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

