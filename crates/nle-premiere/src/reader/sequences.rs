use super::audio::{PremiereAudioLayoutIndex, parse_audio_track_mixer_state};
use super::clips::parse_clip;
use super::media::parse_frame_rect;
use super::{extract_color_config, resolve_node};
use base64::Engine as _;
use crate::lumetri::{child_text, find_descendant, nested_text};
use crate::text::{
    DecodedPremiereText, decode_premiere_formatted_text, decode_premiere_formatted_text_b64,
    decode_premiere_formatted_text_with_box,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AudioBus, Marker, MarkerScope, MarkerType, MediaAsset, Rational,
    Sequence, SubtitleCue, SubtitleTrack, TextStyle, Track, TrackKind, Transition,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap};

/// Extract `(width, height, frame_rate)` from a referenced Premiere `<Sequence>` node so
/// nested sequences and multicam clips inherit their true source resolution and frame rate
/// rather than the parent sequence's dimensions/FPS.
pub(super) fn extract_sequence_geometry_and_fps(
    seq_node: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
) -> (u32, u32, Option<Rational>) {
    let mut w = 0u32;
    let mut h = 0u32;
    let mut fps: Option<Rational> = None;
    if let Some(props) = seq_node
        .children()
        .find(|n| n.has_tag_name("Node"))
        .and_then(|n| n.children().find(|p| p.has_tag_name("Properties")))
    {
        if let Some(pw) =
            child_text(props, "MZ.Sequence.PreviewFrameSizeWidth").and_then(|s| s.parse().ok())
        {
            w = pw;
        }
        if let Some(ph) =
            child_text(props, "MZ.Sequence.PreviewFrameSizeHeight").and_then(|s| s.parse().ok())
        {
            h = ph;
        }
    }
    if let Some(tg_sec) = seq_node.children().find(|n| n.has_tag_name("TrackGroups")) {
        for tg_pair in tg_sec.children().filter(|n| n.has_tag_name("TrackGroup")) {
            let Some(second) = tg_pair.children().find(|n| n.has_tag_name("Second")) else {
                continue;
            };
            let Some(tg) = resolve_node(second, by_id, by_uid) else {
                continue;
            };
            if tg.has_tag_name("VideoTrackGroup") {
                if let Some((rw, rh)) = parse_frame_rect(child_text(tg, "FrameRect").as_deref()) {
                    w = rw;
                    h = rh;
                }
                if let Some(fr_ticks) = find_descendant(tg, "FrameRate")
                    .and_then(|n| n.text())
                    .and_then(|t| t.trim().parse::<i64>().ok())
                    .filter(|&v| v > 0)
                {
                    fps = Some(Rational::from_adobe_frame_ticks(fr_ticks));
                }
                break;
            }
        }
    }
    (w, h, fps)
}

pub(super) fn parse_sequence(
    seq_node: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    link_map: &HashMap<String, String>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
    audio_layout_index: &PremiereAudioLayoutIndex,
    media_map: &mut BTreeMap<String, MediaAsset>,
) -> Sequence {
    let id = seq_node
        .attribute("ObjectUID")
        .map(|s| s.to_string())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let name = child_text(seq_node, "Name").unwrap_or_else(|| "Untitled Sequence".to_string());

    let mut width = 1920u32;
    let mut height = 1080u32;
    if let Some(props) = find_descendant(seq_node, "Properties") {
        for p in props.children().filter(|n| n.is_element()) {
            let tag = p.tag_name().name();
            if tag.contains("PreviewFrameSizeWidth") {
                if let Some(w) = p
                    .text()
                    .and_then(|t| t.trim().parse::<u32>().ok())
                    .filter(|&v| v > 0)
                {
                    width = w;
                }
            } else if tag.contains("PreviewFrameSizeHeight")
                && let Some(h) = p
                    .text()
                    .and_then(|t| t.trim().parse::<u32>().ok())
                    .filter(|&v| v > 0)
            {
                height = h;
            }
        }
    }

    let mut frame_rate = Rational::FPS_25;
    let mut video_tg: Option<Node<'_, '_>> = None;
    let mut audio_tg: Option<Node<'_, '_>> = None;
    let mut data_tg: Option<Node<'_, '_>> = None;

    if let Some(tg_sec) = seq_node.children().find(|n| n.has_tag_name("TrackGroups")) {
        for tg_pair in tg_sec.children().filter(|n| n.has_tag_name("TrackGroup")) {
            let Some(second) = tg_pair.children().find(|n| n.has_tag_name("Second")) else {
                continue;
            };
            let Some(tg) = resolve_node(second, by_id, by_uid) else {
                continue;
            };
            if tg.has_tag_name("VideoTrackGroup") {
                video_tg = Some(tg);
                if let Some((rw, rh)) = parse_frame_rect(child_text(tg, "FrameRect").as_deref()) {
                    width = rw;
                    height = rh;
                }
                if let Some(fr_ticks) = find_descendant(tg, "FrameRate")
                    .and_then(|n| n.text())
                    .and_then(|t| t.trim().parse::<i64>().ok())
                {
                    frame_rate = Rational::from_adobe_frame_ticks(fr_ticks);
                }
            } else if tg.has_tag_name("AudioTrackGroup") {
                audio_tg = Some(tg);
            } else if tg.has_tag_name("DataTrackGroup") {
                data_tg = Some(tg);
            }
        }
    }

    let mark_in = nested_text(seq_node, &["Node", "Properties", "MZ.InPoint"])
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&t| t >= 0)
        .map(|t| frame_rate.adobe_ticks_to_frames(t));
    let mark_out = nested_text(seq_node, &["Node", "Properties", "MZ.OutPoint"])
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&t| t >= 0)
        .map(|t| frame_rate.adobe_ticks_to_frames(t));

    let markers = parse_marker_owner(
        seq_node.children().find(|n| n.has_tag_name("MarkerOwner")),
        by_id,
        frame_rate,
        MarkerScope::Sequence,
    );

    let mut video_tracks = Vec::new();
    let mut audio_tracks = Vec::new();
    let mut max_end = 0i64;

    if let Some(vtg) = video_tg
        && let Some(tracks_el) = find_descendant(vtg, "Tracks")
    {
        for (idx, track_ref) in tracks_el
            .children()
            .filter(|n| n.has_tag_name("Track"))
            .enumerate()
        {
            let Some(track_el) = resolve_node(track_ref, by_id, by_uid) else {
                continue;
            };
            let track = parse_track(
                track_el,
                idx + 1,
                TrackKind::Video,
                width,
                height,
                frame_rate,
                by_id,
                by_uid,
                link_map,
                arb_hash_index,
                audio_layout_index,
                media_map,
            );
            for c in &track.clips {
                max_end = max_end.max(c.end_frame);
            }
            video_tracks.push(track);
        }
    }

    let mut audio_buses = Vec::new();
    let mut track_uid_to_bus_id: HashMap<String, String> = HashMap::new();
    let mut assign_num_to_bus_id: HashMap<String, String> = HashMap::new();

    if let Some(atg) = audio_tg {
        // Parse MasterTrack and SubMixTracks (AudioMixTrack) + their AudioTrackInlet source routing
        let mut mix_obj_to_bus_id: HashMap<String, String> = HashMap::new();
        let mut mix_nodes: Vec<(bool, Node<'_, '_>)> = Vec::new();

        if let Some(mt) = atg
            .children()
            .find(|n| n.has_tag_name("MasterTrack"))
            .and_then(|r| resolve_node(r, by_id, by_uid))
        {
            mix_nodes.push((true, mt));
        }
        if let Some(sub_container) = atg.children().find(|n| n.has_tag_name("SubMixTracks")) {
            for sm_ref in sub_container
                .children()
                .filter(|n| n.has_tag_name("SubMixTrack"))
            {
                if let Some(sm) = resolve_node(sm_ref, by_id, by_uid) {
                    mix_nodes.push((false, sm));
                }
            }
        }

        // First pass: register every mix track's bus ID, Track.ID (for Assign), and ObjectID (for Inlet)
        let mut main_bus_id: Option<String> = None;
        for (idx, (is_main, mnode)) in mix_nodes.iter().enumerate() {
            let track_inner = mnode.children().find(|n| n.has_tag_name("Track"));
            let track_num_id = track_inner
                .and_then(|t| child_text(t, "ID"))
                .unwrap_or_else(|| (idx + 1).to_string());
            let bus_id = format!("bus-{idx}");
            if *is_main {
                main_bus_id = Some(bus_id.clone());
            }
            if let Some(oid) = mnode.attribute("ObjectID") {
                mix_obj_to_bus_id.insert(oid.to_string(), bus_id.clone());
            }
            if let Some(uid) = mnode.attribute("ObjectUID") {
                mix_obj_to_bus_id.insert(uid.to_string(), bus_id.clone());
            }
            assign_num_to_bus_id.insert(track_num_id, bus_id);
        }

        // Map Inlet sources -> target bus_id (covers both AudioClipTrack ObjectURef and child SubMixTrack ObjectRef)
        let mut submix_parent_from_inlet: HashMap<String, String> = HashMap::new();
        for (idx, (_, mnode)) in mix_nodes.iter().enumerate() {
            let target_bus_id = format!("bus-{idx}");
            if let Some(inlet) = mnode
                .children()
                .find(|n| n.has_tag_name("Inlet"))
                .and_then(|r| resolve_node(r, by_id, by_uid))
                && let Some(sources) = inlet.children().find(|n| n.has_tag_name("Sources"))
            {
                for src in sources.children().filter(|n| n.has_tag_name("Source")) {
                    if let Some(uref) = src.attribute("ObjectURef") {
                        track_uid_to_bus_id.insert(uref.to_string(), target_bus_id.clone());
                    }
                    if let Some(oref) = src.attribute("ObjectRef") {
                        if let Some(child_bus_id) = mix_obj_to_bus_id.get(oref) {
                            submix_parent_from_inlet
                                .insert(child_bus_id.clone(), target_bus_id.clone());
                        } else {
                            track_uid_to_bus_id.insert(oref.to_string(), target_bus_id.clone());
                        }
                    }
                }
            }
        }

        // Build AudioBus list (only emit when there are submixes or a named main bus)
        let has_submixes = mix_nodes.iter().any(|(is_main, _)| !*is_main);
        let default_adaptive_ch = child_text(atg, "NumAdaptiveChannels")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&c| c > 0)
            .unwrap_or(2);
        let mut parsed_buses = Vec::with_capacity(mix_nodes.len());
        let mut main_has_custom_name = false;
        for (idx, (is_main, mnode)) in mix_nodes.iter().enumerate() {
            let bus_id = format!("bus-{idx}");
            let track_inner = mnode.children().find(|n| n.has_tag_name("Track"));
            let raw_name = track_inner
                .and_then(|t| nested_text(t, &["Node", "Properties", "MZ.TrackName"]))
                .filter(|s| !s.trim().is_empty());
            if *is_main && raw_name.is_some() {
                main_has_custom_name = true;
            }
            let name = raw_name.unwrap_or_else(|| {
                if *is_main {
                    "Master".to_string()
                } else {
                    format!("Submix {idx}")
                }
            });
            let audio_track = mnode.children().find(|n| n.has_tag_name("AudioTrack"));
            let channels = match audio_track
                .and_then(|at| child_text(at, "ChannelType"))
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                Some(0) => 1,
                Some(1) | None => 2,
                Some(2) => 6,
                Some(3) => default_adaptive_ch,
                Some(_) => 2,
            };
            let parent_bus_id = if *is_main {
                None
            } else {
                audio_track
                    .and_then(|at| child_text(at, "Assign"))
                    .and_then(|a| assign_num_to_bus_id.get(a.trim()).cloned())
                    .or_else(|| submix_parent_from_inlet.get(&bus_id).cloned())
                    .or_else(|| main_bus_id.clone())
                    .filter(|p| p != &bus_id)
            };
            parsed_buses.push(AudioBus {
                id: bus_id,
                name,
                channels,
                is_main: *is_main,
                parent_bus_id,
            });
        }
        if has_submixes || main_has_custom_name {
            audio_buses = parsed_buses;
        }

        if let Some(tracks_el) = find_descendant(atg, "Tracks") {
            for (idx, track_ref) in tracks_el
                .children()
                .filter(|n| n.has_tag_name("Track"))
                .enumerate()
            {
                let Some(track_el) = resolve_node(track_ref, by_id, by_uid) else {
                    continue;
                };
                let mut track = parse_track(
                    track_el,
                    idx + 1,
                    TrackKind::Audio,
                    width,
                    height,
                    frame_rate,
                    by_id,
                    by_uid,
                    link_map,
                    arb_hash_index,
                    audio_layout_index,
                    media_map,
                );
                let audio_track = track_el.children().find(|n| n.has_tag_name("AudioTrack"));
                let explicit_channel_type = audio_track
                    .and_then(|at| child_text(at, "ChannelType"))
                    .and_then(|s| s.trim().parse::<u32>().ok());
                track.audio_channels = match explicit_channel_type {
                    Some(0) => 1,
                    Some(1) | None => 2, // Premiere Standard tracks (ChannelType omitted) are Stereo
                    Some(2) => 6,
                    Some(3) => default_adaptive_ch,
                    Some(_) => 2,
                };
                let (fader_muted, fader_vol_db, fader_pan) =
                    parse_audio_track_mixer_state(audio_track, by_id, by_uid);
                if !track.muted && fader_muted {
                    track.muted = true;
                    track.enabled = false;
                }
                track.volume_db = fader_vol_db;
                track.pan = fader_pan;
                if !audio_buses.is_empty() {
                    let assign_bus = audio_track
                        .and_then(|at| child_text(at, "Assign"))
                        .and_then(|a| assign_num_to_bus_id.get(a.trim()).cloned());
                    let inlet_bus = track_el
                        .attribute("ObjectUID")
                        .and_then(|u| track_uid_to_bus_id.get(u).cloned())
                        .or_else(|| {
                            track_el
                                .attribute("ObjectID")
                                .and_then(|o| track_uid_to_bus_id.get(o).cloned())
                        });
                    track.output_bus_id = assign_bus.or(inlet_bus).or_else(|| main_bus_id.clone());
                }
                for c in &track.clips {
                    max_end = max_end.max(c.end_frame);
                }
                audio_tracks.push(track);
            }
        }
    }

    let mut subtitle_tracks = Vec::new();
    if let Some(dtg) = data_tg
        && let Some(tracks_el) = find_descendant(dtg, "Tracks")
    {
        for (idx, track_ref) in tracks_el
            .children()
            .filter(|n| n.has_tag_name("Track"))
            .enumerate()
        {
            let Some(track_el) = resolve_node(track_ref, by_id, by_uid) else {
                continue;
            };
            if track_el.tag_name().name() != "CaptionDataClipTrack" {
                continue;
            }
            let sub_track =
                parse_caption_track(track_el, idx + 1, frame_rate, by_id, by_uid, arb_hash_index);
            for cue in &sub_track.cues {
                max_end = max_end.max(cue.end_frame);
            }
            subtitle_tracks.push(sub_track);
        }
    }

    let start_tc_frame = nested_text(seq_node, &["Node", "Properties", "MZ.ZeroPoint"])
        .or_else(|| child_text(seq_node, "ZeroPoint"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&t| t > 0)
        .map(|t| frame_rate.adobe_ticks_to_frames(t))
        .unwrap_or(0);

    let mut metadata = BTreeMap::new();
    let seq_color = video_tg
        .map(extract_color_config)
        .and_then(|c| c.working_space.or(c.output_space))
        .or_else(|| {
            let c = extract_color_config(seq_node);
            c.working_space.or(c.output_space)
        });
    if let Some(cs) = seq_color {
        metadata.insert(nle_core::META_SEQ_COLOR_SPACE.to_string(), cs);
    }
    let is_interlaced = video_tg
        .and_then(|tg| {
            child_text(tg, "FieldType")
                .or_else(|| child_text(tg, "VideoFieldType"))
        })
        .or_else(|| {
            child_text(seq_node, "FieldType")
                .or_else(|| child_text(seq_node, "VideoFieldType"))
        })
        .is_some_and(|raw| {
            let v = raw.trim().to_ascii_lowercase();
            matches!(v.as_str(), "1" | "2" | "upper" | "lower")
        });

    // Premiere Pro `MZ.Sequence.VideoTimeDisplayFormat`:
    // 102 = 29.97 DF, 103 = 29.97 NDF, 106 = 59.94 DF, 107 = 59.94 NDF
    let drop_frame = nested_text(
        seq_node,
        &["Node", "Properties", "MZ.Sequence.VideoTimeDisplayFormat"],
    )
    .and_then(|s| s.trim().parse::<u32>().ok())
    .and_then(|fmt| match fmt {
        102 | 106 => Some(true),
        103 | 107 => Some(false),
        _ => None,
    });

    // Sequence audio sample rate from `AudioTrackGroup/TrackGroup/FrameRate`
    // (ticks per sample: 5292000 = 48 kHz, 2646000 = 96 kHz, 5760000 = 44.1 kHz).
    let seq_audio_sample_rate = audio_tg
        .and_then(|tg| find_descendant(tg, "FrameRate"))
        .and_then(|n| n.text())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&ticks| ticks > 0 && ticks < 1_000_000_000)
        .map(|ticks| {
            (ADOBE_TICKS_PER_SECOND as f64 / ticks as f64)
                .round()
                .clamp(8_000.0, 384_000.0) as u32
        });

    let mut seq = Sequence {
        id,
        name,
        kind: nle_core::SequenceKind::Timeline,
        width,
        height,
        frame_rate,
        duration_frames: max_end,
        start_tc_frame,
        mark_in,
        mark_out,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses,
        markers,
        metadata,
    };
    if is_interlaced {
        seq.set_interlaced(true);
    }
    seq.set_drop_frame(drop_frame);
    seq.set_audio_sample_rate(seq_audio_sample_rate);
    seq
}

pub(super) fn decode_formatted_text_node(
    node: Node<'_, '_>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> Option<(String, TextStyle)> {
    if let Some(text) = node.text()
        && let Some(decoded) = decode_premiere_formatted_text_b64(text)
    {
        return Some(decoded);
    }
    if let Some(hash) = node.attribute("BinaryHash").map(str::trim)
        && let Some(bytes) = arb_hash_index.get(hash)
    {
        return decode_premiere_formatted_text(bytes);
    }
    None
}

pub(super) fn decode_formatted_text_node_with_box(
    node: Node<'_, '_>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> Option<DecodedPremiereText> {
    if let Some(text) = node.text() {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if !compact.is_empty()
            && let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(&compact)
            && let Some(decoded) = decode_premiere_formatted_text_with_box(&raw)
        {
            return Some(decoded);
        }
    }
    if let Some(hash) = node.attribute("BinaryHash").map(str::trim)
        && let Some(bytes) = arb_hash_index.get(hash)
    {
        return decode_premiere_formatted_text_with_box(bytes);
    }
    None
}

pub(super) fn parse_caption_track(
    track_el: Node<'_, '_>,
    index: usize,
    seq_fps: Rational,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> SubtitleTrack {
    let ct = find_descendant(track_el, "ClipTrack");
    let track_node = ct.and_then(|c| c.children().find(|n| n.has_tag_name("Track")));
    let name = track_node
        .and_then(|t| nested_text(t, &["Node", "Properties", "MZ.TrackName"]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Subtitle {index}"));
    let locked = track_node
        .and_then(|t| child_text(t, "IsLocked"))
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let muted = track_node
        .and_then(|t| child_text(t, "IsMuted"))
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let language = child_text(track_el, "LanguageCodeISO").filter(|s| !s.is_empty());

    let mut track_style = track_el
        .children()
        .find(|n| n.has_tag_name("CaptionDataTemplateStyle"))
        .and_then(|n| decode_formatted_text_node(n, arb_hash_index))
        .map(|(_, st)| st)
        .unwrap_or_default();

    let mut cues = Vec::new();
    if let Some(clip_items) = ct.and_then(|c| c.children().find(|n| n.has_tag_name("ClipItems")))
        && let Some(track_items) = clip_items
            .children()
            .find(|n| n.has_tag_name("TrackItems"))
    {
        for ti_ref in track_items
            .children()
            .filter(|n| n.has_tag_name("TrackItem"))
        {
            let Some(item_el) = resolve_node(ti_ref, by_id, by_uid) else {
                continue;
            };
            let Some(ti_inner) = find_descendant(item_el, "TrackItem") else {
                continue;
            };
            let start_ticks = child_text(ti_inner, "Start")
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(0);
            let end_ticks = child_text(ti_inner, "End")
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(start_ticks);
            let start_frame = seq_fps.adobe_ticks_to_frames(start_ticks);
            let end_frame = seq_fps.adobe_ticks_to_frames(end_ticks);
            if end_frame <= start_frame {
                continue;
            }
            let enabled = child_text(ti_inner, "Disabled")
                .map(|v| !v.eq_ignore_ascii_case("true"))
                .unwrap_or(true);

            let mut parts: Vec<String> = Vec::new();
            let mut cue_style: Option<TextStyle> = None;
            if let Some(bvec) = item_el.children().find(|n| n.has_tag_name("BlockVector")) {
                for bref in bvec
                    .children()
                    .filter(|n| n.has_tag_name("BlockVectorItem"))
                {
                    let Some(blk) = resolve_node(bref, by_id, by_uid) else {
                        continue;
                    };
                    if let Some(ftd) = blk.children().find(|n| n.has_tag_name("FormattedTextData"))
                        && let Some((txt, st)) = decode_formatted_text_node(ftd, arb_hash_index)
                    {
                        if !txt.is_empty() {
                            parts.push(txt);
                        }
                        if cue_style.is_none() {
                            cue_style = Some(st);
                        }
                    }
                }
            }
            let text = parts.join("\n");
            if text.trim().is_empty() {
                continue;
            }
            if track_style.is_empty()
                && let Some(ref st) = cue_style
            {
                track_style = st.clone();
            }
            let style_override = cue_style.filter(|st| *st != track_style && !st.is_empty());
            cues.push(SubtitleCue {
                id: item_el
                    .attribute("ObjectID")
                    .map(|s| format!("cap-{s}"))
                    .unwrap_or_else(|| format!("cap-{index}-{}", cues.len() + 1)),
                start_frame,
                end_frame,
                text,
                enabled,
                style_override,
            });
        }
    }
    cues.sort_by_key(|c| c.start_frame);

    SubtitleTrack {
        index,
        name,
        language,
        enabled: !muted,
        locked,
        style: track_style,
        cues,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_track(
    track_el: Node<'_, '_>,
    index: usize,
    kind: TrackKind,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    link_map: &HashMap<String, String>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
    audio_layout_index: &PremiereAudioLayoutIndex,
    media_map: &mut BTreeMap<String, MediaAsset>,
) -> Track {
    let ct = track_el.children().find(|n| n.has_tag_name("ClipTrack"));
    let track_node = ct.and_then(|c| c.children().find(|n| n.has_tag_name("Track")));

    let muted = track_node
        .and_then(|t| child_text(t, "IsMuted"))
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let locked = track_node
        .and_then(|t| child_text(t, "IsLocked"))
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let solo = track_node
        .and_then(|t| child_text(t, "Solo"))
        .map(|v| !matches!(v.trim(), "" | "0" | "false" | "FALSE"))
        .unwrap_or(false);
    let name = track_node
        .and_then(|t| nested_text(t, &["Node", "Properties", "MZ.TrackName"]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if kind == TrackKind::Video {
                format!("V{index}")
            } else {
                format!("A{index}")
            }
        });

    let track_markers = parse_marker_owner(
        track_el.children().find(|n| n.has_tag_name("MarkerOwner")),
        by_id,
        seq_fps,
        MarkerScope::Track,
    );

    let mut clips = Vec::new();
    let mut transitions = Vec::new();
    if let Some(clip_track) = ct {
        // Premiere stores clips in <ClipItems><TrackItems> and transitions in <TransitionItems><TrackItems>.
        for items_sec in clip_track
            .descendants()
            .filter(|n| n.has_tag_name("TrackItems"))
        {
            for ti_ref in items_sec.children().filter(|n| n.has_tag_name("TrackItem")) {
                let Some(ti_el) = resolve_node(ti_ref, by_id, by_uid) else {
                    continue;
                };
                if let Some(tti) = ti_el
                    .children()
                    .find(|n| n.has_tag_name("TransitionTrackItem"))
                {
                    if let Some(tr) = parse_transition(ti_el, tti, seq_fps, by_id, by_uid) {
                        transitions.push(tr);
                    }
                    continue;
                }
                let Some(cti) = ti_el.children().find(|n| n.has_tag_name("ClipTrackItem")) else {
                    continue;
                };
                let ti_obj_id = ti_el.attribute("ObjectID").unwrap_or("");
                let clip = parse_clip(
                    cti,
                    ti_obj_id,
                    kind,
                    seq_w,
                    seq_h,
                    seq_fps,
                    by_id,
                    by_uid,
                    link_map,
                    arb_hash_index,
                    audio_layout_index,
                    media_map,
                );
                clips.push(clip);
            }
        }
    }

    Track {
        index,
        kind,
        name,
        enabled: !muted,
        locked,
        muted,
        solo,
        audio_channels: if kind == TrackKind::Audio { 2 } else { 0 },
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        clips,
        transitions,
        markers: track_markers,
    }
}

pub(super) fn parse_transition(
    ti_el: Node<'_, '_>,
    tti: Node<'_, '_>,
    seq_fps: Rational,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
) -> Option<Transition> {
    let ti_inner = tti.children().find(|n| n.has_tag_name("TrackItem"));
    // Premiere omits <Start> when the transition begins at tick 0.
    let start_ticks = ti_inner
        .and_then(|n| child_text(n, "Start"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let end_ticks = ti_inner
        .and_then(|n| child_text(n, "End"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(start_ticks);
    let start_frame = seq_fps.adobe_ticks_to_frames(start_ticks);
    let end_frame = seq_fps.adobe_ticks_to_frames(end_ticks);
    if end_frame <= start_frame {
        return None;
    }

    let match_name = child_text(tti, "MatchName").unwrap_or_default();
    let display_name = child_text(tti, "DisplayName")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if match_name.is_empty() {
                "Transition".to_string()
            } else {
                match_name.clone()
            }
        });
    let has_out = child_text(tti, "HasOutgoingClip")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(true);
    let has_in = child_text(tti, "HasIncomingClip")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(true);
    let align_ticks = child_text(tti, "Alignment")
        .and_then(|s| s.trim().parse::<i64>().ok());
    let dur_ticks = end_ticks.saturating_sub(start_ticks).max(1);
    let alignment = match (has_out, has_in) {
        (false, true) => "start".to_string(),
        (true, false) => "end".to_string(),
        _ => match align_ticks {
            Some(a) if a <= dur_ticks / 10 => "start".to_string(),
            Some(a) if a >= dur_ticks - dur_ticks / 10 => "end".to_string(),
            _ => "center".to_string(),
        },
    };

    let mut parameters = BTreeMap::new();
    // Direct attributes on VideoTransitionTrackItem / AudioTransitionTrackItem
    for (tag, key, default_val) in [
        ("FadeShapeValue", "fade_shape", Some("0")),
        ("FadeShapeType", "fade_shape_type", Some("0")),
        ("StartPercent", "start_percent", Some("0")),
        ("EndPercent", "end_percent", Some("1")),
        ("BorderWidth", "border_width", Some("0")),
        ("BorderColor", "border_color", None),
        ("Direction", "direction", None),
        ("Reverse", "reverse", Some("false")),
    ] {
        if let Some(val) = child_text(ti_el, tag) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && default_val.is_none_or(|d| !trimmed.eq_ignore_ascii_case(d)) {
                parameters.insert(key.to_string(), trimmed.to_string());
            }
        }
    }
    // Plugin/filter parameters on VideoFilterComponent (e.g., Film Impact transitions, Wipe, Push)
    if let Some(vfc_ref) = ti_el
        .children()
        .find(|n| n.has_tag_name("VideoFilterComponent"))
        && let Some(vfc) = resolve_node(vfc_ref, by_id, by_uid)
        && let Some(params_node) = vfc
            .children()
            .find(|n| n.has_tag_name("Component"))
            .and_then(|c| c.children().find(|n| n.has_tag_name("Params")))
    {
        for pref in params_node.children().filter(|n| n.has_tag_name("Param")) {
            let Some(pnode) = resolve_node(pref, by_id, by_uid) else {
                continue;
            };
            let pname = child_text(pnode, "Name").unwrap_or_default();
            let pname = pname.trim();
            if pname.is_empty()
                || pname.starts_with('_')
                || matches!(
                    pname,
                    "Error occurred"
                        | "Transition Timing"
                        | "Controls"
                        | "Visual Curve Editor"
                        | "Curve Graph"
                        | "Stroke"
                )
            {
                continue;
            }
            let Some(sk) = child_text(pnode, "StartKeyframe") else {
                continue;
            };
            let Some(raw_val) = sk.split(',').nth(1).map(str::trim) else {
                continue;
            };
            if raw_val.is_empty() {
                continue;
            }
            let val = raw_val.trim_end_matches('.');
            let is_default = matches!(
                (pname, val),
                ("Start", "0") | ("End", "100") | ("Seed", "0") | ("Reverse Direction", "false")
            );
            if !is_default {
                parameters.insert(pname.to_string(), val.to_string());
            }
        }
    }

    let lower_tr = format!("{display_name} {match_name}").to_ascii_lowercase();
    if !parameters.contains_key("dip_color") {
        if lower_tr.contains("dip to white") || lower_tr.contains("impact_dip_to_white") {
            parameters.insert("dip_color".to_string(), "#ffffff".to_string());
        } else if lower_tr.contains("dip to black") || lower_tr.contains("impact_dip_to_black") {
            parameters.insert("dip_color".to_string(), "#000000".to_string());
        }
    }

    Some(Transition {
        name: display_name,
        effect_id: if match_name.is_empty() {
            "Transition".to_string()
        } else {
            match_name
        },
        start_frame,
        end_frame,
        alignment,
        parameters,
    })
}

pub(super) fn parse_marker_owner(
    owner: Option<Node<'_, '_>>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    fps: Rational,
    scope: MarkerScope,
) -> Vec<Marker> {
    let Some(owner) = owner else {
        return Vec::new();
    };
    let Some(markers_obj) = owner
        .children()
        .find(|n| n.has_tag_name("Markers"))
        .and_then(|r| r.attribute("ObjectRef"))
        .and_then(|oid| by_id.get(oid).copied())
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for second in markers_obj
        .descendants()
        .filter(|n| n.has_tag_name("Second"))
    {
        let Some(oid) = second.attribute("ObjectRef") else {
            continue;
        };
        let Some(marker_node) = by_id.get(oid).copied() else {
            continue;
        };
        let Some(payload) = child_text(marker_node, "DVAMarker") else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&payload) else {
            continue;
        };
        let details = json.get("DVAMarker").unwrap_or(&json);
        let start_ticks = details
            .pointer("/mStartTime/ticks")
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .unwrap_or(0);
        let dur_ticks = details
            .pointer("/mDuration/ticks")
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .unwrap_or(0);
        let name = details
            .get("mName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let comment = details
            .get("mComments")
            .or_else(|| details.get("mComment"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let marker_type = details
            .get("mType")
            .and_then(|v| v.as_str())
            .map(MarkerType::from_premiere_type)
            .unwrap_or_default();

        let mut extra = BTreeMap::new();
        if let Some(loc) = details
            .get("mLocation")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            extra.insert("location".to_string(), loc.to_string());
        }
        if let Some(target) = details
            .get("mTarget")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            extra.insert("target".to_string(), target.to_string());
        }
        if let Some(cpt) = details
            .get("mCuePointType")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            extra.insert("cue_point_type".to_string(), cpt.to_string());
        }
        if let Some(cue_list) = details.get("mCuePointList").and_then(|v| v.as_array()) {
            for item in cue_list {
                let Some(k) = item.get("mKey").and_then(|v| v.as_str()) else {
                    continue;
                };
                if k.starts_with("keywordExtDVAv1_") {
                    continue;
                }
                let val = item
                    .get("mValue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                extra.insert(format!("cue:{k}"), val);
            }
        }

        // Premiere Pro omits color from mCuePointList for default Green markers.
        let color = extract_premiere_marker_color(details).unwrap_or_else(|| "Green".to_string());

        out.push(Marker {
            frame: fps.adobe_ticks_to_frames(start_ticks),
            duration_frames: fps.adobe_ticks_to_frames(dur_ticks).max(1),
            name,
            comment,
            color,
            scope,
            marker_type,
            keywords: Vec::new(),
            extra,
        });
    }
    out
}

pub(super) fn extract_premiere_marker_color(details: &serde_json::Value) -> Option<String> {
    let cue_list = details.get("mCuePointList")?.as_array()?;
    for item in cue_list {
        let Some(raw_val) = item.get("mValue").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw_val)
            && let Some(argb) = parsed
                .get("color")
                .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|n| n as u32 as u64)))
        {
            // Premiere Pro 2026 stores DVAMarker color as 0xFF_BB_GG_RR (ABGR);
            // also recognize legacy ARGB values for compatibility.
            let color_name = match argb as u32 {
                4285640049 => "Green",
                4281740498 | 4291314231 => "Red",
                4289825711 => "Purple",
                4280578025 | 4293496637 => "Orange",
                4281049552 | 4293774903 => "Yellow",
                4294967295 => "White",
                4294741314 | 4282552534 => "Blue",
                4292277273 | 4283018442 => "Cyan",
                4293418162 => "Pink",
                other => {
                    // Classify unknown ABGR color (0xFF_BB_GG_RR) by dominant RGB channel
                    let b = ((other >> 16) & 0xFF) as i32;
                    let g = ((other >> 8) & 0xFF) as i32;
                    let r = (other & 0xFF) as i32;
                    if r > 220 && g > 220 && b > 220 {
                        "White"
                    } else if r > g + 40 && r > b + 40 {
                        if g > 90 { "Orange" } else { "Red" }
                    } else if g > r + 30 && g > b + 30 {
                        "Green"
                    } else if r > 180 && g > 140 && b < 120 {
                        "Yellow"
                    } else if g > 160 && b > 160 && r < 120 {
                        "Cyan"
                    } else if r > 140 && b > 140 && g < 155 {
                        "Purple"
                    } else {
                        "Blue"
                    }
                }
            };
            return Some(color_name.to_string());
        }
    }
    None
}
