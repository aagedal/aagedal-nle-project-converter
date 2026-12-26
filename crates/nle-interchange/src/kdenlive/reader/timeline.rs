use super::filters::{
    apply_clip_filters, map_mlt_transition, parse_filters_on_node, parse_mlt_scalar_keyframes,
    parse_mlt_time_map,
};
use super::keyframes::{apply_kdenlive_groups, parse_markers_json, shift_clip_keyframes_left};
use super::producers::{ProducerInfo, register_media_asset};
use super::profile::{
    MltProfile, collect_props, get_prop, has_prop_prefix, parse_mlt_time_to_frames,
};
use super::subtitles::load_sequence_subtitles;
use nle_core::{
    Clip, ClipSourceKind, Marker, MarkerScope, MediaAsset, MediaKind, RetimeInterpolation,
    Sequence, SequenceKind, SpeedKeyframe, Track, TrackKind, Transition, slice_speed_curve,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

pub(super) fn identify_sequence_tractors(
    tractors: &HashMap<String, Node<'_, '_>>,
    tractor_order: &[String],
    producers: &HashMap<String, ProducerInfo>,
    main_bin_entry_ids: &[String],
    active_timeline_uuid: Option<&str>,
) -> Vec<String> {
    let mut seq_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let is_project_tractor = |node: Node<'_, '_>| {
        get_prop(node, "kdenlive:projectTractor")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    };

    let is_modern_sequence_tractor = |node: Node<'_, '_>| {
        if is_project_tractor(node) {
            return false;
        }
        get_prop(node, "kdenlive:producer_type").as_deref() == Some("17")
            || get_prop(node, "kdenlive:uuid").is_some()
            || has_prop_prefix(node, "kdenlive:sequenceproperties.")
    };

    // 1. Sequence tractors listed in main_bin (preserves user sequence ordering)
    for entry_id in main_bin_entry_ids {
        if let Some(&tnode) = tractors.get(entry_id)
            && is_modern_sequence_tractor(tnode)
            && seen.insert(entry_id.clone())
        {
            seq_ids.push(entry_id.clone());
        }
    }

    // 2. Any other modern sequence tractors not listed in main_bin
    for tid in tractor_order {
        let tnode = tractors[tid];
        if is_modern_sequence_tractor(tnode) && seen.insert(tid.clone()) {
            seq_ids.push(tid.clone());
        }
    }

    // 3. Move active timeline to front if present
    if let Some(active) = active_timeline_uuid
        && let Some(pos) = seq_ids.iter().position(|id| {
            id == active || get_prop(tractors[id], "kdenlive:uuid").as_deref() == Some(active)
        })
        && pos > 0
    {
        let item = seq_ids.remove(pos);
        seq_ids.insert(0, item);
    }

    // 4. Legacy Kdenlive (< 23.04) fallback: find `maintractor` or a tractor whose <track>s
    // reference `black_track` or other track tractors.
    if seq_ids.is_empty() {
        if tractors.contains_key("maintractor") {
            seq_ids.push("maintractor".to_string());
        } else {
            for tid in tractor_order {
                let tnode = tractors[tid];
                if is_project_tractor(tnode) {
                    continue;
                }
                let track_producers: Vec<&str> = tnode
                    .children()
                    .filter(|n| n.is_element() && n.has_tag_name("track"))
                    .filter_map(|n| n.attribute("producer"))
                    .collect();
                let refs_black = track_producers
                    .iter()
                    .any(|p| producers.get(*p).is_some_and(|pi| pi.is_black_track));
                let refs_tractor = track_producers.iter().any(|p| tractors.contains_key(*p));
                if refs_black || refs_tractor {
                    seq_ids.push(tid.clone());
                    break;
                }
            }
        }
    }

    seq_ids
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_sequence_tractor(
    seq_node: Node<'_, '_>,
    seq_id: &str,
    seq_name: &str,
    profile: &MltProfile,
    doc_audio_channels: u32,
    producers: &HashMap<String, ProducerInfo>,
    playlists: &HashMap<String, Node<'_, '_>>,
    tractors: &HashMap<String, Node<'_, '_>>,
    seq_tractor_id_set: &HashSet<String>,
    seq_id_by_tractor: &HashMap<String, String>,
    seq_name_by_tractor: &HashMap<String, String>,
    guide_colors: &HashMap<i64, String>,
    doc_guides_json: Option<&str>,
    bin_markers_by_kdenlive_id: &HashMap<String, Vec<Marker>>,
    bin_tags_by_kdenlive_id: &HashMap<String, String>,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
    mlt_root_dir: Option<&Path>,
    project_file_path: Option<&Path>,
    next_clip_uid: &mut usize,
) -> Sequence {
    let seq_fps = profile.frame_rate;

    // Sequence zone (mark in/out)
    let zone_in = get_prop(seq_node, "kdenlive:sequenceproperties.zonein")
        .and_then(|s| s.parse::<i64>().ok());
    let zone_out = get_prop(seq_node, "kdenlive:sequenceproperties.zoneout")
        .and_then(|s| s.parse::<i64>().ok());
    let (mark_in, mark_out) = match (zone_in, zone_out) {
        (Some(zi), Some(zo)) if zo > zi && zi >= 0 => (Some(zi), Some(zo)),
        _ => (None, None),
    };

    // Sequence duration hint
    let duration_frames = get_prop(seq_node, "kdenlive:maxduration")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&d| d > 0)
        .or_else(|| {
            seq_node
                .attribute("out")
                .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
                .map(|o| o.saturating_add(1).max(0))
        })
        .unwrap_or(0);

    // Collect tracks on the sequence tractor.
    // Sequence <track> children start at index 0 (typically `producer0` / black_track).
    // Kdenlive group indices exclude black_track (0-based across actual audio+video tracks).
    struct ParsedSeqTrack {
        seq_track_idx: usize,
        group_track_idx: usize,
        kind: TrackKind,
        track: Track,
    }

    let mut raw_tracks: Vec<ParsedSeqTrack> = Vec::new();
    let mut group_idx_counter = 0usize;
    let mut clip_pre_trim_start: HashMap<String, i64> = HashMap::new();

    for (seq_track_idx, tr_el) in seq_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("track"))
        .enumerate()
    {
        let Some(prod_id) = tr_el.attribute("producer") else {
            continue;
        };
        if producers.get(prod_id).is_some_and(|p| p.is_black_track) {
            continue;
        }
        let seq_hide = tr_el.attribute("hide").unwrap_or("");

        // Track can be either a track <tractor> (standard Kdenlive) or a direct <playlist> (older MLT)
        let (kind, track) = if let Some(&track_tractor) = tractors.get(prod_id) {
            let is_audio = is_audio_track_tractor(track_tractor);
            let kind = if is_audio {
                TrackKind::Audio
            } else {
                TrackKind::Video
            };
            let track = parse_track_tractor(
                track_tractor,
                kind,
                seq_hide,
                profile,
                doc_audio_channels,
                producers,
                playlists,
                seq_tractor_id_set,
                seq_id_by_tractor,
                seq_name_by_tractor,
                bin_markers_by_kdenlive_id,
                bin_tags_by_kdenlive_id,
                media_assets,
                asset_id_by_kdenlive_id,
                asset_id_by_path,
                &mut clip_pre_trim_start,
                next_clip_uid,
            );
            (kind, track)
        } else if let Some(&pl_node) = playlists.get(prod_id) {
            let is_audio = get_prop(pl_node, "kdenlive:audio_track").as_deref() == Some("1")
                || seq_hide == "video";
            let kind = if is_audio {
                TrackKind::Audio
            } else {
                TrackKind::Video
            };
            let clips = parse_playlist_clips(
                pl_node,
                kind,
                profile,
                producers,
                seq_tractor_id_set,
                seq_id_by_tractor,
                seq_name_by_tractor,
                bin_markers_by_kdenlive_id,
                bin_tags_by_kdenlive_id,
                media_assets,
                asset_id_by_kdenlive_id,
                asset_id_by_path,
                next_clip_uid,
            );
            let audio_channels = if kind == TrackKind::Audio {
                infer_track_audio_channels(&clips, producers, doc_audio_channels)
            } else {
                0
            };
            let track = Track {
                index: 0,
                kind,
                name: String::new(),
                enabled: kind == TrackKind::Audio || !(seq_hide == "video" || seq_hide == "both"),
                locked: false,
                muted: kind == TrackKind::Audio && (seq_hide == "audio" || seq_hide == "both"),
                solo: false,
                audio_channels,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            };
            (kind, track)
        } else {
            continue;
        };

        raw_tracks.push(ParsedSeqTrack {
            seq_track_idx,
            group_track_idx: group_idx_counter,
            kind,
            track,
        });
        group_idx_counter += 1;
    }

    // Separate video and audio tracks.
    // Video tracks in Kdenlive are bottom-to-top (V1 first, V2 second...).
    // Audio tracks in Kdenlive are bottom-to-top in XML (A_N first, ..., A1 closest to V1),
    // so we REVERSE audio tracks so audio_tracks[0] == A1!
    let mut video_items: Vec<ParsedSeqTrack> = Vec::new();
    let mut audio_items: Vec<ParsedSeqTrack> = Vec::new();
    for item in raw_tracks {
        match item.kind {
            TrackKind::Video => video_items.push(item),
            TrackKind::Audio => audio_items.push(item),
        }
    }
    audio_items.reverse();

    let mut seq_track_to_loc: HashMap<usize, (TrackKind, usize)> = HashMap::new();
    let mut group_track_to_loc: HashMap<usize, (TrackKind, usize)> = HashMap::new();

    let mut video_tracks: Vec<Track> = Vec::with_capacity(video_items.len());
    for (idx, mut item) in video_items.into_iter().enumerate() {
        item.track.index = idx + 1;
        if item.track.name.is_empty() {
            item.track.name = format!("V{}", idx + 1);
        }
        seq_track_to_loc.insert(item.seq_track_idx, (TrackKind::Video, idx));
        group_track_to_loc.insert(item.group_track_idx, (TrackKind::Video, idx));
        video_tracks.push(item.track);
    }

    let mut audio_tracks: Vec<Track> = Vec::with_capacity(audio_items.len());
    for (idx, mut item) in audio_items.into_iter().enumerate() {
        item.track.index = idx + 1;
        if item.track.name.is_empty() {
            item.track.name = format!("A{}", idx + 1);
        }
        seq_track_to_loc.insert(item.seq_track_idx, (TrackKind::Audio, idx));
        group_track_to_loc.insert(item.group_track_idx, (TrackKind::Audio, idx));
        audio_tracks.push(item.track);
    }

    // ── Sequence-level transitions (skip internal_added="237" compositing/mix) ─
    for tr_node in seq_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("transition"))
    {
        let tprops = collect_props(tr_node);
        if tprops.contains_key("internal_added") {
            continue;
        }
        let Some(in_f) = tr_node
            .attribute("in")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let Some(out_f) = tr_node
            .attribute("out")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let start_frame = in_f.max(0);
        let end_frame = out_f.saturating_add(1).max(start_frame);
        if end_frame <= start_frame {
            continue;
        }

        let b_track = tprops
            .get("b_track")
            .and_then(|s| s.parse::<usize>().ok());
        let a_track = tprops
            .get("a_track")
            .and_then(|s| s.parse::<usize>().ok());
        let target_loc = b_track
            .and_then(|idx| seq_track_to_loc.get(&idx).copied())
            .or_else(|| a_track.and_then(|idx| seq_track_to_loc.get(&idx).copied()));

        let Some((tkind, tvec_idx)) = target_loc else {
            continue;
        };

        let mlt_svc = tprops.get("mlt_service").map(String::as_str).unwrap_or("");
        let kdenlive_id = tprops.get("kdenlive_id").map(String::as_str).unwrap_or("");
        let resource = tprops.get("resource").map(String::as_str).unwrap_or("");
        let transition = map_mlt_transition(
            mlt_svc,
            kdenlive_id,
            resource,
            tkind,
            start_frame,
            end_frame,
        );
        match tkind {
            TrackKind::Video => {
                if let Some(tr) = video_tracks.get_mut(tvec_idx) {
                    tr.transitions.push(transition);
                }
            }
            TrackKind::Audio => {
                if let Some(tr) = audio_tracks.get_mut(tvec_idx) {
                    tr.transitions.push(transition);
                }
            }
        }
    }

    // ── Linked Clip Groups (`kdenlive:sequenceproperties.groups`) ────────────
    if let Some(groups_raw) = get_prop(seq_node, "kdenlive:sequenceproperties.groups") {
        apply_kdenlive_groups(
            &groups_raw,
            &group_track_to_loc,
            &clip_pre_trim_start,
            &mut video_tracks,
            &mut audio_tracks,
        );
    }

    // ── Sequence Guides / Markers ────────────────────────────────────────────
    let mut markers = Vec::new();
    let guides_raw = get_prop(seq_node, "kdenlive:sequenceproperties.guides")
        .or_else(|| doc_guides_json.map(str::to_string));
    if let Some(raw) = guides_raw {
        markers.extend(parse_markers_json(&raw, guide_colors, MarkerScope::Sequence));
    }

    // ── Subtitle Tracks (.ass / .srt sidecar) ────────────────────────────────
    let subtitle_tracks = load_sequence_subtitles(
        seq_node,
        seq_fps,
        mlt_root_dir,
        project_file_path,
    );

    let mut seq = Sequence {
        id: seq_id.to_string(),
        name: seq_name.to_string(),
        kind: SequenceKind::Timeline,
        width: profile.width,
        height: profile.height,
        frame_rate: seq_fps,
        duration_frames,
        start_tc_frame: 0,
        mark_in,
        mark_out,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses: Vec::new(),
        markers,
        metadata: BTreeMap::new(),
    };
    if let Some(par) = profile.pixel_aspect_ratio {
        seq.metadata
            .insert("pixel_aspect_ratio".into(), format!("{par:.6}"));
    }
    if profile.interlaced {
        seq.metadata.insert("interlaced".into(), "true".into());
    }
    if seq.duration_frames == 0 {
        seq.duration_frames = seq.computed_duration_frames();
    }
    seq
}

pub(super) fn is_audio_track_tractor(track_tractor: Node<'_, '_>) -> bool {
    if get_prop(track_tractor, "kdenlive:audio_track").as_deref() == Some("1") {
        return true;
    }
    let mut has_hide_video = false;
    let mut has_hide_audio = false;
    for tr in track_tractor
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("track"))
    {
        match tr.attribute("hide") {
            Some("video") => has_hide_video = true,
            Some("audio") => has_hide_audio = true,
            _ => {}
        }
    }
    has_hide_video && !has_hide_audio
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_track_tractor(
    track_tractor: Node<'_, '_>,
    kind: TrackKind,
    seq_hide: &str,
    profile: &MltProfile,
    doc_audio_channels: u32,
    producers: &HashMap<String, ProducerInfo>,
    playlists: &HashMap<String, Node<'_, '_>>,
    seq_tractor_id_set: &HashSet<String>,
    seq_id_by_tractor: &HashMap<String, String>,
    seq_name_by_tractor: &HashMap<String, String>,
    bin_markers_by_kdenlive_id: &HashMap<String, Vec<Marker>>,
    bin_tags_by_kdenlive_id: &HashMap<String, String>,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
    clip_pre_trim_start: &mut HashMap<String, i64>,
    next_clip_uid: &mut usize,
) -> Track {
    let seq_fps = profile.frame_rate;
    let name = get_prop(track_tractor, "kdenlive:track_name").unwrap_or_default();
    let locked = get_prop(track_tractor, "kdenlive:locked_track").as_deref() == Some("1");
    let enabled = kind == TrackKind::Audio || !(seq_hide == "video" || seq_hide == "both");
    let muted = kind == TrackKind::Audio && (seq_hide == "audio" || seq_hide == "both");

    // Read all playlists referenced by this track tractor (usually 2: playlist A & B for same-track mixes)
    let mut playlist_clip_lists: Vec<Vec<Clip>> = Vec::new();
    for tr_el in track_tractor
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("track"))
    {
        let Some(pl_id) = tr_el.attribute("producer") else {
            continue;
        };
        if let Some(&pl_node) = playlists.get(pl_id) {
            let clips = parse_playlist_clips(
                pl_node,
                kind,
                profile,
                producers,
                seq_tractor_id_set,
                seq_id_by_tractor,
                seq_name_by_tractor,
                bin_markers_by_kdenlive_id,
                bin_tags_by_kdenlive_id,
                media_assets,
                asset_id_by_kdenlive_id,
                asset_id_by_path,
                next_clip_uid,
            );
            playlist_clip_lists.push(clips);
        }
    }

    // Flatten playlists first so we can check actual overlap spans when normalizing mix boundaries
    // (Kdenlive `TrackModel::loadMix` uses `t->set_in_and_out(clipIn, clipOut)` where `out_f` is
    // the exclusive end of clip 1, so `mixDuration = out_f - in_f`).
    let mut clips: Vec<Clip> = playlist_clip_lists.into_iter().flatten().collect();
    clips.sort_by_key(|c| (c.start_frame, c.end_frame));

    // Same-track mix transitions inside the track tractor (between playlist 0 and playlist 1)
    let mut transitions: Vec<Transition> = Vec::new();
    let mut mix_cuts: Vec<(i64, i64, i64)> = Vec::new(); // (start, end, cut_frame)
    for tr_node in track_tractor
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("transition"))
    {
        let tprops = collect_props(tr_node);
        if tprops.contains_key("internal_added") {
            continue;
        }
        let Some(in_f) = tr_node
            .attribute("in")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let Some(out_f) = tr_node
            .attribute("out")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let start_frame = in_f.max(0);
        // Align with Kdenlive `TrackModel::loadMix`: if an overlapping clip ends right at `out_f`,
        // `out_f` is already exclusive; otherwise use standard MLT inclusive `out_f + 1`.
        let has_exact_exclusive_clip_end = clips
            .iter()
            .any(|c| c.start_frame <= start_frame && c.end_frame == out_f);
        let end_frame = if has_exact_exclusive_clip_end && out_f > start_frame {
            out_f
        } else {
            out_f.saturating_add(1).max(start_frame)
        };
        if end_frame <= start_frame {
            continue;
        }
        let cut_offset = tprops
            .get("kdenlive:mixcut")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(end_frame.saturating_sub(start_frame) / 2);
        let cut_frame = start_frame
            .saturating_add(cut_offset)
            .clamp(start_frame, end_frame);
        mix_cuts.push((start_frame, end_frame, cut_frame));

        let mlt_svc = tprops.get("mlt_service").map(String::as_str).unwrap_or("");
        let kdenlive_id = tprops.get("kdenlive_id").map(String::as_str).unwrap_or("");
        let resource = tprops.get("resource").map(String::as_str).unwrap_or("");
        transitions.push(map_mlt_transition(
            mlt_svc,
            kdenlive_id,
            resource,
            kind,
            start_frame,
            end_frame,
        ));
    }

    // Record each clip's pre-trim playlist entry start frame so A/V link groups referencing
    // mix-extended playlist entries still match after logical cut trimming.
    for clip in &clips {
        clip_pre_trim_start.insert(clip.id.clone(), clip.start_frame);
    }

    // Merge playlist A and playlist B clips cleanly without overlap at mix boundaries
    let seq_fps_f = seq_fps.as_f64().max(1.0);
    if clips.len() > 1 {
        for i in 0..(clips.len() - 1) {
            if clips[i].end_frame > clips[i + 1].start_frame {
                let overlap_start = clips[i + 1].start_frame;
                let overlap_end = clips[i].end_frame;
                let cut = mix_cuts
                    .iter()
                    .find(|&&(ms, me, _)| ms <= overlap_end && me >= overlap_start)
                    .map(|&(_, _, c)| c)
                    .unwrap_or((overlap_start + overlap_end) / 2);

                let trim_left = clips[i].end_frame.saturating_sub(cut).max(0);
                if trim_left > 0 && cut > clips[i].start_frame {
                    let is_freeze = clips[i].speed_percent.is_finite()
                        && clips[i].speed_percent.abs() < 1e-3;
                    clips[i].end_frame = cut;
                    if !is_freeze {
                        let src_fps_f = clips[i].source_fps.as_f64().max(1.0);
                        let spd = if clips[i].speed_percent.is_finite() {
                            clips[i].speed_percent.abs() / 100.0
                        } else {
                            1.0
                        };
                        let trim_left_src =
                            ((trim_left as f64) * (src_fps_f / seq_fps_f) * spd).round() as i64;
                        if clips[i].reversed {
                            clips[i].source_in_frame = clips[i]
                                .source_in_frame
                                .saturating_add(trim_left_src)
                                .min(clips[i].source_out_frame.saturating_sub(1));
                        } else {
                            clips[i].source_out_frame = clips[i]
                                .source_out_frame
                                .saturating_sub(trim_left_src)
                                .max(clips[i].source_in_frame.saturating_add(1));
                        }
                    }
                }
                let trim_right = cut.saturating_sub(clips[i + 1].start_frame).max(0);
                if trim_right > 0 && cut < clips[i + 1].end_frame {
                    let is_freeze = clips[i + 1].speed_percent.is_finite()
                        && clips[i + 1].speed_percent.abs() < 1e-3;
                    clips[i + 1].start_frame = cut;
                    let marker_trim_src = if is_freeze {
                        0
                    } else {
                        let src_fps_f = clips[i + 1].source_fps.as_f64().max(1.0);
                        let spd = if clips[i + 1].speed_percent.is_finite() {
                            clips[i + 1].speed_percent.abs() / 100.0
                        } else {
                            1.0
                        };
                        let trim_right_src =
                            ((trim_right as f64) * (src_fps_f / seq_fps_f) * spd).round() as i64;
                        if clips[i + 1].reversed {
                            clips[i + 1].source_out_frame = clips[i + 1]
                                .source_out_frame
                                .saturating_sub(trim_right_src)
                                .max(clips[i + 1].source_in_frame.saturating_add(1));
                            0
                        } else {
                            let max_in = clips[i + 1]
                                .source_out_frame
                                .saturating_sub(1)
                                .max(clips[i + 1].source_in_frame);
                            clips[i + 1].source_in_frame = clips[i + 1]
                                .source_in_frame
                                .saturating_add(trim_right_src)
                                .min(max_in);
                            trim_right_src
                        }
                    };
                    shift_clip_keyframes_left(
                        &mut clips[i + 1],
                        trim_right as f64 / seq_fps_f,
                        marker_trim_src,
                    );
                }
            }
        }
    }

    let audio_channels = if kind == TrackKind::Audio {
        infer_track_audio_channels(&clips, producers, doc_audio_channels)
    } else {
        0
    };

    let mut volume_db = 0.0_f64;
    let mut pan = 0.0_f64;
    if kind == TrackKind::Audio {
        for flt in parse_filters_on_node(track_tractor) {
            if flt.disabled {
                continue;
            }
            let svc = flt.mlt_service.to_ascii_lowercase();
            if svc == "volume"
                && let Some(level_raw) = flt.props.get("level")
            {
                let kfs = parse_mlt_scalar_keyframes(level_raw, 0.0, seq_fps);
                if let Some(first) = kfs.first()
                    && first.value.is_finite()
                {
                    volume_db = first.value.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
                }
            } else if (svc == "panner" || svc == "stereo_panner")
                && let Some(start_raw) = flt.props.get("start")
            {
                let kfs = parse_mlt_scalar_keyframes(start_raw, 0.0, seq_fps);
                if let Some(first) = kfs.first()
                    && first.value.is_finite()
                {
                    pan = ((first.value - 0.5) * 200.0).clamp(-100.0, 100.0);
                }
            }
        }
    }

    Track {
        index: 0,
        kind,
        name,
        enabled,
        locked,
        muted,
        solo: false,
        audio_channels,
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db,
        pan,
        clips,
        transitions,
        markers: Vec::new(),
    }
}

pub(super) fn infer_track_audio_channels(
    clips: &[Clip],
    producers: &HashMap<String, ProducerInfo>,
    doc_audio_channels: u32,
) -> u32 {
    let mut mono_seen = false;
    let mut max_ch = 0u32;
    for clip in clips {
        if let Some(pinfo) = producers.values().find(|p| {
            !clip.media_path.is_empty()
                && p.resolved_path == clip.media_path
                && p.selected_audio_channel == clip.audio_channel
        }) && pinfo.selected_stream_channels > 0
        {
            if pinfo.selected_stream_channels == 1 {
                mono_seen = true;
            }
            max_ch = max_ch.max(pinfo.selected_stream_channels);
        }
    }
    if max_ch > 0 {
        max_ch
    } else if mono_seen {
        1
    } else {
        doc_audio_channels.max(1)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_playlist_clips(
    pl_node: Node<'_, '_>,
    kind: TrackKind,
    profile: &MltProfile,
    producers: &HashMap<String, ProducerInfo>,
    seq_tractor_id_set: &HashSet<String>,
    seq_id_by_tractor: &HashMap<String, String>,
    seq_name_by_tractor: &HashMap<String, String>,
    bin_markers_by_kdenlive_id: &HashMap<String, Vec<Marker>>,
    bin_tags_by_kdenlive_id: &HashMap<String, String>,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
    next_clip_uid: &mut usize,
) -> Vec<Clip> {
    let seq_fps = profile.frame_rate;
    let seq_fps_f = seq_fps.as_f64().max(1.0);
    let mut clips = Vec::new();
    let mut cursor_frame = 0i64;

    for child in pl_node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "blank" => {
                if let Some(len_str) = child.attribute("length")
                    && let Some(len_f) = parse_mlt_time_to_frames(len_str, seq_fps)
                {
                    cursor_frame = cursor_frame.saturating_add(len_f.max(0));
                }
            }
            "entry" => {
                let Some(prod_id) = child.attribute("producer") else {
                    continue;
                };
                let pinfo_opt = producers.get(prod_id);

                let in_f = child
                    .attribute("in")
                    .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
                    .unwrap_or(0)
                    .max(0);
                let out_f = child
                    .attribute("out")
                    .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
                    .or_else(|| pinfo_opt.and_then(|p| p.out_frames))
                    .unwrap_or(in_f);
                let dur_f = out_f.saturating_sub(in_f).saturating_add(1).max(0);
                if dur_f == 0 {
                    continue;
                }

                let start_frame = cursor_frame;
                let end_frame = start_frame.saturating_add(dur_f);
                cursor_frame = end_frame;

                let entry_props = collect_props(child);
                let mut enabled = entry_props
                    .get("kdenlive:disabled")
                    .map(|v| v != "1" && !v.eq_ignore_ascii_case("true"))
                    .unwrap_or(true);
                if enabled
                    && let Some(pinfo) = pinfo_opt
                {
                    // Kdenlive native disabled clip detection (`meltBuilder.cpp:755-763`):
                    // video clip disabled when `set.test_image=1` or `video_index=-1`;
                    // audio clip disabled when `set.test_audio=1` or `audio_index=-1`.
                    let is_avformat = pinfo.mlt_service.to_ascii_lowercase().contains("avformat");
                    match kind {
                        TrackKind::Video => {
                            if pinfo.set_test_image
                                || (is_avformat && pinfo.video_index == Some(-1))
                            {
                                enabled = false;
                            }
                        }
                        TrackKind::Audio => {
                            if pinfo.set_test_audio
                                || (is_avformat && pinfo.audio_index == Some(-1))
                            {
                                enabled = false;
                            }
                        }
                    }
                }

                let clip_id = format!("kdenlive-clip-{}", *next_clip_uid);
                *next_clip_uid += 1;

                // Check nested sequence tractor reference
                if seq_tractor_id_set.contains(prod_id) {
                    let target_seq_id = seq_id_by_tractor
                        .get(prod_id)
                        .cloned()
                        .unwrap_or_else(|| prod_id.to_string());
                    let target_seq_name = seq_name_by_tractor
                        .get(prod_id)
                        .cloned()
                        .unwrap_or_else(|| prod_id.to_string());
                    let mut clip = Clip {
                        id: clip_id,
                        name: target_seq_name,
                        media_id: target_seq_id,
                        media_path: String::new(),
                        media_kind: if kind == TrackKind::Audio {
                            MediaKind::Audio
                        } else {
                            MediaKind::Video
                        },
                        source_kind: ClipSourceKind::NestedSequence,
                        start_frame,
                        end_frame,
                        source_in_frame: in_f,
                        source_out_frame: out_f.saturating_add(1),
                        source_fps: seq_fps,
                        source_width: profile.width,
                        source_height: profile.height,
                        enabled,
                        audio_channel: if kind == TrackKind::Audio { 1 } else { 0 },
                        ..Default::default()
                    };
                    let entry_filters = parse_filters_on_node(child);
                    apply_clip_filters(
                        &mut clip,
                        &entry_filters,
                        in_f,
                        dur_f,
                        seq_fps,
                        profile.width,
                        profile.height,
                        kind,
                    );
                    clips.push(clip);
                    continue;
                }

                let Some(pinfo) = pinfo_opt else {
                    continue;
                };
                if pinfo.is_black_track {
                    continue;
                }

                // Determine source_kind, media_id, media_path, title_data, solid_color
                let (source_kind, media_id, media_path, title_data, solid_color) =
                    if pinfo.is_title() {
                        (
                            ClipSourceKind::Title,
                            String::new(),
                            String::new(),
                            pinfo.title_data.clone(),
                            None,
                        )
                    } else if pinfo.is_color_clip() {
                        (
                            ClipSourceKind::SolidColor,
                            String::new(),
                            String::new(),
                            None,
                            Some(pinfo.solid_color.unwrap_or_default()),
                        )
                    } else if pinfo.is_real_media() {
                        let aid = register_media_asset(
                            pinfo,
                            profile.frame_rate,
                            media_assets,
                            asset_id_by_kdenlive_id,
                            asset_id_by_path,
                        );
                        (
                            ClipSourceKind::Media,
                            aid,
                            pinfo.resolved_path.clone(),
                            None,
                            None,
                        )
                    } else {
                        continue;
                    };

                let source_fps = pinfo.frame_rate;
                let src_fps_f = source_fps.as_f64().max(1.0);
                let fps_ratio = src_fps_f / seq_fps_f;

                let mut source_in_frame = ((in_f as f64) * fps_ratio).round() as i64;
                let mut source_out_frame =
                    ((out_f.saturating_add(1) as f64) * fps_ratio).round() as i64;
                let mut speed_percent = 100.0_f64;
                let mut reversed = false;
                let mut speed_keyframes: Vec<SpeedKeyframe> = Vec::new();
                let mut retime_interpolation = RetimeInterpolation::Default;
                let mut maintain_audio_pitch = pinfo.warp_pitch;

                // Constant speed (`timewarp`)
                if let Some(spd) = pinfo.warp_speed {
                    speed_percent = spd.abs() * 100.0;
                    reversed = spd < 0.0;
                    let abs_spd = spd.abs();
                    if abs_spd > 1e-6 {
                        if spd > 0.0 {
                            source_in_frame = ((in_f as f64) * abs_spd * fps_ratio).round() as i64;
                            source_out_frame = ((out_f.saturating_add(1) as f64)
                                * abs_spd
                                * fps_ratio)
                                .round() as i64;
                        } else {
                            // Reverse timewarp: map from end of source media if length known
                            let total_src = ((pinfo.length_frames as f64) * abs_spd * fps_ratio)
                                .round() as i64;
                            let span = ((dur_f as f64) * abs_spd * fps_ratio).round() as i64;
                            let offset_from_end =
                                ((in_f as f64) * abs_spd * fps_ratio).round() as i64;
                            source_out_frame = total_src.saturating_sub(offset_from_end).max(span);
                            source_in_frame = source_out_frame.saturating_sub(span).max(0);
                        }
                    } else {
                        // Freeze frame (speed == 0)
                        source_out_frame = source_in_frame;
                    }
                }

                // Variable speed ramp (`<link>` `timeremap`)
                if let Some(tr_link) = &pinfo.timeremap {
                    let knots = parse_mlt_time_map(&tr_link.time_map_raw, seq_fps);
                    let in_sec = in_f as f64 / seq_fps_f;
                    let dur_sec = dur_f as f64 / seq_fps_f;
                    if let Some(sliced) = slice_speed_curve(&knots, in_sec, dur_sec) {
                        speed_percent = sliced.speed_percent;
                        reversed = sliced.reversed;
                        speed_keyframes = sliced.speed_keyframes;
                        source_in_frame = (sliced.source_min_sec * src_fps_f).round() as i64;
                        source_out_frame = (sliced.source_max_sec * src_fps_f).round() as i64;
                    }
                    retime_interpolation = tr_link.image_mode;
                    if tr_link.pitch.is_some() {
                        maintain_audio_pitch = tr_link.pitch;
                    }
                }

                // Attach bin clip markers that fall inside this clip's source range
                let mut clip_markers = Vec::new();
                if let Some(kid) = entry_props
                    .get("kdenlive:id")
                    .or(pinfo.kdenlive_id.as_ref())
                    && let Some(bms) = bin_markers_by_kdenlive_id.get(kid)
                {
                    let src_lo = source_in_frame.min(source_out_frame);
                    let src_hi = source_in_frame.max(source_out_frame);
                    for bm in bms {
                        if bm.frame >= src_lo && bm.frame <= src_hi {
                            let mut m = bm.clone();
                            m.frame = bm.frame.saturating_sub(src_lo);
                            clip_markers.push(m);
                        }
                    }
                }

                let media_kind = if kind == TrackKind::Audio {
                    MediaKind::Audio
                } else {
                    pinfo.media_kind()
                };

                let label_name = pinfo.tag_color.clone().or_else(|| {
                    entry_props
                        .get("kdenlive:id")
                        .or(pinfo.kdenlive_id.as_ref())
                        .and_then(|kid| bin_tags_by_kdenlive_id.get(kid).cloned())
                });

                let mut clip = Clip {
                    id: clip_id,
                    name: pinfo.display_name(),
                    media_id,
                    media_path,
                    media_kind,
                    source_kind,
                    start_frame,
                    end_frame,
                    source_in_frame,
                    source_out_frame,
                    source_fps,
                    source_width: if pinfo.width > 0 {
                        pinfo.width
                    } else {
                        profile.width
                    },
                    source_height: if pinfo.height > 0 {
                        pinfo.height
                    } else {
                        profile.height
                    },
                    speed_percent,
                    reversed,
                    speed_keyframes,
                    retime_interpolation,
                    maintain_audio_pitch,
                    enabled,
                    audio_channel: if kind == TrackKind::Audio {
                        pinfo.selected_audio_channel.max(1)
                    } else {
                        0
                    },
                    audio_source_channels: Vec::new(),
                    label_name,
                    markers: clip_markers,
                    title_data,
                    solid_color,
                    ..Default::default()
                };

                // Apply producer-level and entry-level filters
                let mut all_filters = pinfo.filters.clone();
                all_filters.extend(parse_filters_on_node(child));
                apply_clip_filters(
                    &mut clip,
                    &all_filters,
                    in_f,
                    dur_f,
                    seq_fps,
                    profile.width,
                    profile.height,
                    kind,
                );

                clips.push(clip);
            }
            _ => {}
        }
    }

    clips
}

