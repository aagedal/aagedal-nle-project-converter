use super::markers::ProjectXmlState;
use super::{child_text, parse_resolve_xml_safe, prepare_resolve_xml_safe};
use crate::audio::{
    FairlightMixerData, decode_fairlight_mixer, decode_virtual_audio_tracks_map,
};
use crate::binary::{
    ProtoValue, decode_flag_prefixed_hex, decode_keyed_fields, decode_protobuf, decode_utf16be,
    decode_wrapper_bytes, decode_wrapper_hex, hex_decode,
};
use crate::state::{
    decode_sequence_setup_blob, resolve_color_to_premiere_label, resolve_folder_color_to_label,
};
use nle_core::{
    AlphaMode, ClipSourceKind, DataLevels, MediaAsset, MediaKind, ProjectBin, Rational,
    SequenceKind, frames_to_timecode,
};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub(super) struct SeqMeta {
    pub(super) name: String,
    pub(super) kind: SequenceKind,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps: Rational,
    pub(super) drop_frame: Option<bool>,
    pub(super) interlaced: bool,
    pub(super) start_tc_frame: i64,
    pub(super) mark_in: Option<i64>,
    pub(super) mark_out: Option<i64>,
    pub(super) fairlight: Option<FairlightMixerData>,
}

pub(super) struct MediaPoolData {
    pub(super) seq_meta_by_id: HashMap<String, SeqMeta>,
    pub(super) container_to_seq_id: HashMap<String, String>,
    /// Maps Sm2Timeline DbId (in project.xml TimelineHandleVec) -> Sm2Sequence DbId (Sequence.id).
    pub(super) timeline_handle_to_seq_id: HashMap<String, String>,
    /// Maps MediaPoolItem DbId -> (ClipSourceKind, inner Sm2Sequence DbId) for nested timelines,
    /// compound clips, and multicam clips.
    pub(super) mp_container_by_id: HashMap<String, (ClipSourceKind, String)>,
    pub(super) bins: Vec<ProjectBin>,
    pub(super) media_assets: BTreeMap<String, MediaAsset>,
}

pub(super) fn parse_media_pool_folders(
    members: &BTreeMap<String, String>,
    proj_state: &mut ProjectXmlState,
) -> MediaPoolData {
    let mut seq_meta_by_id: HashMap<String, SeqMeta> = HashMap::new();
    let mut container_to_seq_id: HashMap<String, String> = HashMap::new();
    let mut timeline_handle_to_seq_id: HashMap<String, String> = HashMap::new();
    let mut mp_container_by_id: HashMap<String, (ClipSourceKind, String)> = HashMap::new();
    let mut bins: Vec<ProjectBin> = Vec::new();
    let mut media_assets: BTreeMap<String, MediaAsset> = BTreeMap::new();

    for (member_name, xml) in members {
        if !member_name.starts_with("MediaPool/") || !member_name.ends_with("MpFolder.xml") {
            continue;
        }
        let Some(sanitized) = prepare_resolve_xml_safe(xml) else {
            continue;
        };
        let Some(doc) = parse_resolve_xml_safe(&sanitized) else {
            continue;
        };
        let root = doc.root_element();
        let bin_id = root.attribute("DbId").unwrap_or("").to_string();
        let bin_name = child_text(root, "Name").unwrap_or_default();
        let parent_id = child_text(root, "MpFolder").filter(|s| !s.is_empty());
        let (bin_label_name, bin_label_preset) = child_text(root, "ColorTag")
            .as_deref()
            .and_then(resolve_folder_color_to_label)
            .map(|(n, p)| (Some(n), Some(p)))
            .unwrap_or((None, None));

        let mut bin_media_paths = Vec::new();
        let mut bin_seq_ids = Vec::new();

        for node in root.descendants().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "Sm2MpTimelineClip" | "Sm2MpCompoundClip" | "Sm2MpMulticamClip" => {
                    let mp_db_id = node.attribute("DbId").unwrap_or("").to_string();
                    let (seq_kind, clip_source_kind, default_name) = match node.tag_name().name() {
                        "Sm2MpCompoundClip" => (
                            SequenceKind::CompoundClip,
                            ClipSourceKind::CompoundClip,
                            "Compound Clip",
                        ),
                        "Sm2MpMulticamClip" => (
                            SequenceKind::MulticamClip,
                            ClipSourceKind::MulticamClip,
                            "Multicam Clip",
                        ),
                        _ => (
                            SequenceKind::Timeline,
                            ClipSourceKind::NestedSequence,
                            "Timeline",
                        ),
                    };
                    let tl_name =
                        child_text(node, "Name").unwrap_or_else(|| default_name.to_string());
                    if let Some(seq_el) = node.descendants().find(|n| n.has_tag_name("Sm2Sequence"))
                    {
                        let seq_id = seq_el.attribute("DbId").unwrap_or("").to_string();
                        let (fps, df_from_fr) = child_text(seq_el, "FrameRate")
                            .and_then(|h| decode_resolve_fps_and_df(&h))
                            .unwrap_or((Rational::FPS_25, false));
                        let (width, height) = child_text(seq_el, "Resolution")
                            .and_then(|h| decode_resolve_resolution(&h))
                            .unwrap_or((1920, 1080));
                        let start_tc_frame = child_text(seq_el, "MediaExtents")
                            .and_then(|h| decode_resolve_media_extents(&h))
                            .map(|(start_sec, _)| (start_sec * fps.as_f64()).round() as i64)
                            .unwrap_or(0)
                            .max(0);
                        let mark_in = child_text(node, "MarkInVideo")
                            .or_else(|| child_text(node, "MarkInAudio"))
                            .and_then(|s| s.trim().parse::<i64>().ok())
                            .map(|v| v.saturating_sub(start_tc_frame).max(0));
                        let mark_out = child_text(node, "MarkOutVideo")
                            .or_else(|| child_text(node, "MarkOutAudio"))
                            .and_then(|s| s.trim().parse::<i64>().ok())
                            .map(|v| v.saturating_sub(start_tc_frame).saturating_add(1).max(0));
                        let seq_fields_bytes =
                            child_text(seq_el, "FieldsBlob").and_then(|h| hex_decode(&h).ok());
                        let fairlight = seq_fields_bytes.as_deref().and_then(decode_fairlight_mixer);
                        let mut df_from_setup: Option<bool> = None;
                        let mut interlaced = false;
                        if !seq_id.is_empty() {
                            if let Some(ref b) = seq_fields_bytes
                                && let Ok(fields) = decode_keyed_fields(b)
                            {
                                for (k, _, v) in fields {
                                    if k == "SeqRef"
                                        && let Ok(cid) = decode_utf16be(&v)
                                        && !cid.is_empty()
                                    {
                                        container_to_seq_id.insert(cid, seq_id.clone());
                                    } else if k == "SequenceSetup" {
                                        let (df_opt, is_int) = decode_sequence_setup_blob(&v);
                                        df_from_setup = df_opt;
                                        interlaced = is_int;
                                    }
                                }
                            }
                            let supports_df = fps.is_ntsc() && matches!(fps.timebase(), 30 | 60);
                            let drop_frame = if supports_df {
                                Some(df_from_fr || df_from_setup.unwrap_or(false))
                            } else {
                                None
                            };
                            if let Some(tl_id) = node
                                .descendants()
                                .find(|n| n.has_tag_name("Sm2Timeline"))
                                .and_then(|n| n.attribute("DbId"))
                                .filter(|s| !s.is_empty())
                            {
                                timeline_handle_to_seq_id
                                    .insert(tl_id.to_string(), seq_id.clone());
                            }
                            if !mp_db_id.is_empty() {
                                mp_container_by_id
                                    .insert(mp_db_id, (clip_source_kind, seq_id.clone()));
                            }
                            bin_seq_ids.push(seq_id.clone());
                            seq_meta_by_id.insert(
                                seq_id,
                                SeqMeta {
                                    name: tl_name,
                                    kind: seq_kind,
                                    width,
                                    height,
                                    fps,
                                    drop_frame,
                                    interlaced,
                                    start_tc_frame,
                                    mark_in,
                                    mark_out,
                                    fairlight,
                                },
                            );
                        }
                    }
                }
                "Sm2MpVideoClip" | "Sm2MpAudioClip" => {
                    let is_audio = node.has_tag_name("Sm2MpAudioClip");
                    let db_id = node.attribute("DbId").unwrap_or("").to_string();
                    let raw_name = child_text(node, "Name").unwrap_or_default();
                    let (custom_display_name, proxy_path) = child_text(node, "FieldsBlob")
                        .map(|h| decode_mp_clip_fields_blob(&h, is_audio))
                        .unwrap_or((None, None));
                    let name = custom_display_name
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(raw_name);
                    let full_path = node
                        .descendants()
                        .find(|n| n.has_tag_name("Clip"))
                        .and_then(|c| c.text())
                        .and_then(decode_bt_clip_path)
                        .unwrap_or_else(|| name.clone());
                    if !full_path.is_empty() {
                        bin_media_paths.push(full_path.clone());
                    }
                    let mut kind = if node.has_tag_name("Sm2MpAudioClip") {
                        MediaKind::Audio
                    } else {
                        MediaKind::Video
                    };
                    let has_audio_info = node.descendants().any(|n| n.has_tag_name("BtAudioInfo"));
                    let (mut width, mut height) = (0u32, 0u32);
                    let mut pixel_aspect_ratio: Option<f64> = None;
                    let mut asset_fps = Rational::FPS_25;
                    let mut duration_frames = 0i64;
                    let mut source_tc_frame = 0i64;
                    let mut video_codec: Option<String> = None;
                    let mut audio_codec: Option<String> = None;
                    let mut audio_channels = 2u32;
                    let mut audio_sample_rate = 48_000u32;
                    let mut alpha_mode = AlphaMode::Default;
                    let mut data_levels = DataLevels::Auto;
                    let mut rotation_deg: Option<u16> = None;
                    let mut is_interlaced = false;

                    if let Some(bvi) = node.descendants().find(|n| n.has_tag_name("BtVideoInfo")) {
                        if let Some(clip_hex) = child_text(bvi, "Clip") {
                            video_codec = decode_bt_clip_codec(&clip_hex);
                        }
                        if let Some(geo_hex) = child_text(bvi, "Geometry") {
                            let (dims, par, interlaced) = decode_bt_geometry(&geo_hex);
                            if let Some((w, h)) = dims {
                                width = w;
                                height = h;
                            }
                            pixel_aspect_ratio = par;
                            is_interlaced = interlaced;
                        }
                        if let Some(time_hex) = child_text(bvi, "Time") {
                            let (sf, nf, fr) = decode_bt_time(&time_hex);
                            if let Some(s) = sf {
                                source_tc_frame = s;
                            }
                            if let Some(n) = nf {
                                duration_frames = n;
                            }
                            if let Some(f) = fr {
                                asset_fps = f;
                            }
                        }
                        if let Some(rad_hex) = child_text(bvi, "Radiometry") {
                            let (am, dl, rot) = decode_bt_radiometry(&rad_hex);
                            alpha_mode = am;
                            data_levels = dl;
                            rotation_deg = rot;
                        }
                    }

                    let mut audio_stream_channels: Vec<u32> = Vec::new();
                    if let Some(bai) = node.descendants().find(|n| n.has_tag_name("BtAudioInfo")) {
                        if let Some(clip_hex) = child_text(bai, "Clip") {
                            audio_codec = decode_bt_clip_codec(&clip_hex);
                        }
                        if let Some(tracks_hex) = child_text(bai, "TracksBA") {
                            let (streams, ch, sr, t_codec, a_dur_samples, a_start_sec) =
                                decode_bt_audio_tracks(&tracks_hex);
                            audio_stream_channels = streams;
                            if let Some(c) = ch {
                                audio_channels = c;
                            }
                            if let Some(r) = sr {
                                audio_sample_rate = r;
                            }
                            if audio_codec.is_none() {
                                audio_codec = t_codec;
                            }
                            if duration_frames == 0
                                && let (Some(samples), Some(rate)) = (a_dur_samples, sr)
                                && samples > 0
                                && rate > 0
                                && asset_fps.as_f64() > 0.0
                            {
                                duration_frames = ((samples as f64 / rate as f64)
                                    * asset_fps.as_f64())
                                .round() as i64;
                            }
                            if source_tc_frame == 0
                                && let Some(st_sec) = a_start_sec
                                && st_sec.is_finite()
                                && st_sec > 0.0
                                && asset_fps.as_f64() > 0.0
                            {
                                source_tc_frame = (st_sec * asset_fps.as_f64()).round() as i64;
                            }
                        }
                    }

                    // Decode Clip Attributes -> Audio channel mapping (`VirtualAudioTracksBA`).
                    // When present, use the active mapped channel count instead of summing all raw
                    // container streams (e.g. an MKV with 8×5.1 AC3 tracks where only 1 5.1 stream is active).
                    let audio_track_mappings = child_text(node, "VirtualAudioTracksBA")
                        .map(|h| decode_virtual_audio_tracks_map(&h))
                        .unwrap_or_default();
                    if !audio_track_mappings.is_empty() {
                        let active_ch: u32 = audio_track_mappings
                            .iter()
                            .filter(|m| m.enabled)
                            .map(|m| m.channels)
                            .sum();
                        let total_mapped_ch: u32 =
                            audio_track_mappings.iter().map(|m| m.channels).sum();
                        let mapped_ch = if active_ch > 0 {
                            active_ch
                        } else {
                            total_mapped_ch
                        };
                        if mapped_ch > 0 {
                            audio_channels = mapped_ch;
                        }
                    }

                    // Distinguish single-frame still images from multi-frame EXR/DPX image sequences
                    // (`NumFrames > 1` is an image sequence, not a still frame). Also normalize
                    // Resolve's filename-derived `StartFrame` (e.g. `_TRA2069.tiff` -> 2069) back to 0.
                    if kind == MediaKind::Video
                        && !has_audio_info
                        && (duration_frames == 1
                            || (duration_frames <= 0 && is_still_image_path(&full_path)))
                    {
                        kind = MediaKind::Image;
                        audio_channels = 0;
                        source_tc_frame = 0;
                    }

                    let mut item_std_meta = BTreeMap::new();
                    let mut item_custom_meta = BTreeMap::new();
                    if let Some((sm, cm)) = proj_state.media_meta_by_info_id.get(&db_id) {
                        item_std_meta.extend(sm.clone());
                        item_custom_meta.extend(cm.clone());
                    }
                    for info_node in node
                        .descendants()
                        .filter(|n| n.has_tag_name("BtVideoInfo") || n.has_tag_name("BtAudioInfo"))
                    {
                        if let Some(info_id) = info_node.attribute("DbId")
                            && let Some((sm, cm)) = proj_state.media_meta_by_info_id.get(info_id)
                        {
                            item_std_meta.extend(sm.clone());
                            item_custom_meta.extend(cm.clone());
                        }
                    }

                    let asset_label_preset = proj_state
                        .clip_color_by_id
                        .get(&db_id)
                        .and_then(|&c| resolve_color_to_premiere_label(c));
                    let asset_label_name =
                        asset_label_preset.map(|idx| format!("BE.Prefs.LabelColors.{idx}"));

                    // Resolve stores interlaced source-clip Mark In/Out and Sm2MpItemLockableBlob
                    // marker coordinates at field rate (2x frame rate) when ScanType > 0 (50i/60i).
                    let field_scale: i64 = if is_interlaced { 2 } else { 1 };
                    let mut asset_markers = proj_state
                        .mp_markers_by_id
                        .remove(&db_id)
                        .unwrap_or_default();
                    if field_scale > 1 {
                        for m in &mut asset_markers {
                            m.frame /= field_scale;
                            m.duration_frames = (m.duration_frames / field_scale).max(1);
                        }
                    }
                    asset_markers.sort_by_key(|m| m.frame);

                    let asset_mark_in = child_text(node, "MarkInVideo")
                        .or_else(|| child_text(node, "MarkInAudio"))
                        .or_else(|| child_text(node, "MarkIn"))
                        .and_then(|s| s.trim().parse::<i64>().ok())
                        .filter(|&v| v >= 0)
                        .map(|v| v / field_scale);
                    let asset_mark_out = child_text(node, "MarkOutVideo")
                        .or_else(|| child_text(node, "MarkOutAudio"))
                        .or_else(|| child_text(node, "MarkOut"))
                        .and_then(|s| s.trim().parse::<i64>().ok())
                        .filter(|&v| v >= 0)
                        .map(|v| (v / field_scale).saturating_add(1));

                    if !db_id.is_empty() {
                        media_assets.insert(
                            db_id.clone(),
                            MediaAsset {
                                id: db_id,
                                name,
                                path: full_path,
                                proxy_path,
                                audio_track_mappings,
                                media_kind: kind,
                                width,
                                height,
                                frame_rate: asset_fps,
                                duration_frames,
                                source_tc_frame,
                                source_tc_string: frames_to_timecode(source_tc_frame, asset_fps),
                                audio_channels,
                                audio_sample_rate,
                                audio_stream_channels,
                                color_space: None,
                                video_codec,
                                audio_codec,
                                alpha_mode,
                                data_levels,
                                pixel_aspect_ratio,
                                rotation_deg,
                                label_name: asset_label_name,
                                label_preset_index: asset_label_preset,
                                mark_in: asset_mark_in,
                                mark_out: asset_mark_out,
                                markers: asset_markers,
                                metadata: item_std_meta,
                                custom_metadata: item_custom_meta,
                            },
                        );
                    }
                }
                _ => {}
            }
        }

        if member_name != "MediaPool/Master/MpFolder.xml"
            && !bin_id.is_empty()
            && !bin_name.is_empty()
        {
            bins.push(ProjectBin {
                id: bin_id,
                name: bin_name,
                parent_id,
                media_paths: bin_media_paths,
                sequence_ids: bin_seq_ids,
                label_name: bin_label_name,
                label_preset_index: bin_label_preset,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            });
        }
    }

    MediaPoolData {
        seq_meta_by_id,
        container_to_seq_id,
        timeline_handle_to_seq_id,
        mp_container_by_id,
        bins,
        media_assets,
    }
}

pub(super) fn decode_resolve_fps_and_df(hex: &str) -> Option<(Rational, bool)> {
    let bytes = hex_decode(hex).ok()?;
    if bytes.len() < 8 {
        return None;
    }
    let fps = f64::from_le_bytes(bytes[0..8].try_into().ok()?);
    let drop_frame = bytes.len() >= 16 && bytes[15] != 0;
    if fps.is_finite() && fps > 0.0 {
        Some((Rational::from_fps_approx(fps), drop_frame))
    } else {
        None
    }
}

pub(super) fn decode_resolve_fps(hex: &str) -> Option<Rational> {
    decode_resolve_fps_and_df(hex).map(|(fps, _)| fps)
}

pub(super) fn decode_resolve_resolution(hex: &str) -> Option<(u32, u32)> {
    let bytes = hex_decode(hex).ok()?;
    if bytes.len() < 16 {
        return None;
    }
    let w = u64::from_be_bytes(bytes[0..8].try_into().ok()?) as u32;
    let h = u64::from_be_bytes(bytes[8..16].try_into().ok()?) as u32;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

pub(super) fn decode_resolve_media_extents(hex: &str) -> Option<(f64, f64)> {
    let bytes = hex_decode(hex).ok()?;
    if bytes.len() < 16 {
        return None;
    }
    let start_sec = f64::from_le_bytes(bytes[0..8].try_into().ok()?);
    let dur_sec = f64::from_le_bytes(bytes[8..16].try_into().ok()?);
    if start_sec.is_finite() && dur_sec.is_finite() {
        Some((start_sec, dur_sec))
    } else {
        None
    }
}

pub(super) fn decode_bt_geometry(hex: &str) -> (Option<(u32, u32)>, Option<f64>, bool) {
    let Ok(raw) = hex_decode(hex) else {
        return (None, None, false);
    };
    let Ok(fields) = decode_keyed_fields(&raw) else {
        return (None, None, false);
    };
    let mut dims = None;
    let mut par = None;
    let mut interlaced = false;
    for (k, _, v) in fields {
        if k == "Resolution" && v.len() >= 16 {
            let w = u64::from_be_bytes(v[0..8].try_into().unwrap()) as u32;
            let h = u64::from_be_bytes(v[8..16].try_into().unwrap()) as u32;
            if w > 0 && h > 0 {
                dims = Some((w, h));
            }
        } else if k == "PixelAspectRatio" && v.len() >= 8 {
            let val = f64::from_be_bytes(v[0..8].try_into().unwrap());
            if val.is_finite() && (0.25..=4.0).contains(&val) && (val - 1.0).abs() > 1e-3 {
                par = Some(val);
            }
        } else if k == "ScanType" && v.len() >= 4 {
            let scan = i32::from_be_bytes(v[0..4].try_into().unwrap());
            if scan > 0 {
                interlaced = true;
            }
        }
    }
    (dims, par, interlaced)
}

pub(super) fn decode_bt_time(hex: &str) -> (Option<i64>, Option<i64>, Option<Rational>) {
    let mut start_frame = None;
    let mut timecode_str: Option<String> = None;
    let mut num_frames = None;
    let mut fps = None;
    let Ok(raw) = hex_decode(hex) else {
        return (None, None, None);
    };
    let Ok(fields) = decode_keyed_fields(&raw) else {
        return (None, None, None);
    };
    for (k, _, v) in fields {
        match k.as_str() {
            "StartFrame" if v.len() >= 4 => {
                start_frame = Some(i32::from_be_bytes(v[0..4].try_into().unwrap()) as i64);
            }
            "Timecode" if !v.is_empty() => {
                if let Ok(tc) = decode_utf16be(&v) {
                    let trimmed = tc.trim();
                    if !trimmed.is_empty() {
                        timecode_str = Some(trimmed.to_string());
                    }
                }
            }
            "NumFrames" if v.len() >= 4 => {
                num_frames = Some(i32::from_be_bytes(v[0..4].try_into().unwrap()) as i64);
            }
            "FrameRate" if v.len() >= 8 => {
                let f = f64::from_le_bytes(v[0..8].try_into().unwrap());
                if f.is_finite() && f > 0.0 {
                    fps = Some(Rational::from_fps_approx(f));
                }
            }
            _ => {}
        }
    }
    if let Some(tc) = timecode_str {
        let tc_fps = fps.unwrap_or(Rational::FPS_25);
        if let Some(tc_frame) = nle_core::timecode_to_frames(&tc, tc_fps)
            && (tc_frame > 0 || start_frame.is_none())
        {
            start_frame = Some(tc_frame);
        }
    }
    (start_frame, num_frames, fps)
}

pub(super) fn decode_bt_clip_codec(hex: &str) -> Option<String> {
    let raw = decode_wrapper_hex(hex).ok()?;
    let fields = decode_protobuf(&raw).ok()?;
    for f in fields {
        if f.number == 5
            && let ProtoValue::Bytes(b) = f.value
        {
            let s = String::from_utf8_lossy(&b).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

/// Decode Resolve 21.2 `BtVideoInfo/Radiometry` protobuf (`0x80` raw or `0x81` zstd) for:
/// - `f6` (`Alpha mode`): `1` = Premultiplied, `3` = Straight, `0` = None, omitted = Default/None
/// - `f13` (`Data Level`): `1` = Video, `2` = Full, `0` / omitted = Auto
/// - `f19` / `f27` (`Display rotation`): clockwise degrees × 2 (`0` = 0°, `180` = 90°, `360` = 180°, `540` = 270°)
pub(super) fn decode_bt_radiometry(hex: &str) -> (AlphaMode, DataLevels, Option<u16>) {
    let Ok(raw) = decode_flag_prefixed_hex(hex) else {
        return (AlphaMode::Default, DataLevels::Auto, None);
    };
    let Ok(fields) = decode_protobuf(&raw) else {
        return (AlphaMode::Default, DataLevels::Auto, None);
    };
    let mut alpha_mode = AlphaMode::Default;
    let mut data_levels = DataLevels::Auto;
    let mut rot_f19: Option<u64> = None;
    let mut rot_f27: Option<u64> = None;
    for f in fields {
        if let ProtoValue::Varint(v) = f.value {
            match f.number {
                6 => {
                    alpha_mode = match v {
                        0 => AlphaMode::None,
                        1 => AlphaMode::Premultiplied,
                        3 => AlphaMode::Straight,
                        _ => AlphaMode::Default,
                    };
                }
                13 => {
                    data_levels = match v {
                        1 => DataLevels::Video,
                        2 => DataLevels::Full,
                        _ => DataLevels::Auto,
                    };
                }
                19 => rot_f19 = Some(v),
                27 => rot_f27 = Some(v),
                _ => {}
            }
        }
    }
    let rotation_deg = rot_f19
        .or(rot_f27)
        .map(|v| nle_core::normalize_rotation_deg((v / 2) as i32));
    (alpha_mode, data_levels, rotation_deg)
}

type BtAudioTracksDecoded = (
    Vec<u32>,
    Option<u32>,
    Option<u32>,
    Option<String>,
    Option<i64>,
    Option<f64>,
);

pub(super) fn decode_bt_audio_tracks(hex: &str) -> BtAudioTracksDecoded {
    let Ok(raw) = hex_decode(hex) else {
        return (Vec::new(), None, None, None, None, None);
    };
    let Ok(phys) = decode_keyed_fields(&raw) else {
        return (Vec::new(), None, None, None, None, None);
    };
    let mut indexed_streams: Vec<(u32, u32)> = Vec::new();
    let mut total_channels: u32 = 0;
    let mut sample_rate = None;
    let mut codec_name = None;
    let mut duration_samples = None;
    let mut start_time_sec = None;
    for (track_key, _, track_raw) in phys {
        if let Ok(tfields) = decode_keyed_fields(&track_raw) {
            let mut idx_track = track_key.trim().parse::<u32>().unwrap_or(u32::MAX);
            let mut stream_ch: u32 = 0;
            for (k, kind, v) in tfields {
                match k.as_str() {
                    "IdxTrack" if v.len() >= 4 => {
                        idx_track = u32::from_be_bytes(v[0..4].try_into().unwrap());
                    }
                    "NumChannels" if v.len() >= 4 => {
                        let c = u32::from_be_bytes(v[0..4].try_into().unwrap());
                        if c > 0 {
                            stream_ch = c;
                            total_channels = total_channels.saturating_add(c);
                        }
                    }
                    "SampleRate" if v.len() >= 4 => {
                        let r = u32::from_be_bytes(v[0..4].try_into().unwrap());
                        if r > 0 && sample_rate.is_none() {
                            sample_rate = Some(r);
                        }
                    }
                    "Duration" if kind == 4 && v.len() >= 8 => {
                        let d = i64::from_be_bytes(v[0..8].try_into().unwrap());
                        if d > 0 && duration_samples.is_none() {
                            duration_samples = Some(d);
                        }
                    }
                    "StartTime" if kind == 6 && v.len() >= 8 => {
                        let st = f64::from_be_bytes(v[0..8].try_into().unwrap());
                        if st.is_finite() && st >= 0.0 && start_time_sec.is_none() {
                            start_time_sec = Some(st);
                        }
                    }
                    "CodecName" if kind == 10 => {
                        if codec_name.is_none()
                            && let Ok(s) = decode_utf16be(&v)
                        {
                            let s = s.trim().to_string();
                            if !s.is_empty() {
                                codec_name = Some(s);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if stream_ch > 0 {
                indexed_streams.push((idx_track, stream_ch));
            }
        }
    }
    indexed_streams.sort_by_key(|(idx, _)| *idx);
    let stream_channels: Vec<u32> = indexed_streams.into_iter().map(|(_, c)| c).collect();
    let channels = (total_channels > 0).then_some(total_channels);
    (
        stream_channels,
        channels,
        sample_rate,
        codec_name,
        duration_samples,
        start_time_sec,
    )
}

fn decode_bt_clip_path_bytes(raw: &[u8]) -> Option<String> {
    let fields = decode_protobuf(raw).ok()?;
    let mut dir = String::new();
    let mut file = String::new();
    for f in fields {
        if let ProtoValue::Bytes(b) = f.value {
            match f.number {
                1 => dir = String::from_utf8_lossy(&b).into_owned(),
                2 => file = String::from_utf8_lossy(&b).into_owned(),
                _ => {}
            }
        }
    }
    if file.is_empty() {
        None
    } else if dir.is_empty() {
        Some(file)
    } else {
        Some(format!("{}/{}", dir.trim_end_matches(['/', '\\']), file))
    }
}

pub(super) fn decode_bt_clip_path(hex: &str) -> Option<String> {
    let raw = decode_wrapper_hex(hex).ok()?;
    decode_bt_clip_path_bytes(&raw)
}

/// Decode MediaPool `Sm2MpVideoClip/FieldsBlob` / `Sm2MpAudioClip/FieldsBlob` (wrapper protobuf) for:
/// - Custom Media Pool display clip name (`f1.f1.f1.f2` on `Sm2MpVideoClip`, `f1.f1.f2` on `Sm2MpAudioClip`, UTF-8)
/// - Linked proxy file path (`f2` keyed-dict `"VIDEO_INFO"` -> keyed-dict `"Clip"` wrapper protobuf)
pub(super) fn decode_mp_clip_fields_blob(hex: &str, is_audio: bool) -> (Option<String>, Option<String>) {
    let Ok(raw) = decode_wrapper_hex(hex) else {
        return (None, None);
    };
    let Ok(outer) = decode_protobuf(&raw) else {
        return (None, None);
    };
    let mut display_name: Option<String> = None;
    let mut proxy_path: Option<String> = None;

    for f in outer {
        match (f.number, f.value) {
            (1, ProtoValue::Bytes(f1_bytes)) => {
                if let Ok(f1_fields) = decode_protobuf(&f1_bytes) {
                    for sf in f1_fields {
                        if sf.number == 1
                            && let ProtoValue::Bytes(f11_bytes) = sf.value
                            && let Ok(f11_fields) = decode_protobuf(&f11_bytes)
                        {
                            if is_audio {
                                for leaf in f11_fields {
                                    if leaf.number == 2
                                        && let ProtoValue::Bytes(name_bytes) = leaf.value
                                        && let Ok(s) = std::str::from_utf8(&name_bytes)
                                    {
                                        let trimmed = s.trim();
                                        if !trimmed.is_empty() {
                                            display_name = Some(trimmed.to_string());
                                        }
                                    }
                                }
                            } else {
                                for ssf in f11_fields {
                                    if ssf.number == 1
                                        && let ProtoValue::Bytes(f111_bytes) = ssf.value
                                        && let Ok(f111_fields) = decode_protobuf(&f111_bytes)
                                    {
                                        for leaf in f111_fields {
                                            if leaf.number == 2
                                                && let ProtoValue::Bytes(name_bytes) = leaf.value
                                                && let Ok(s) = std::str::from_utf8(&name_bytes)
                                            {
                                                let trimmed = s.trim();
                                                if !trimmed.is_empty() {
                                                    display_name = Some(trimmed.to_string());
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            (2, ProtoValue::Bytes(f2_bytes)) => {
                if let Ok(outer_kd) = decode_keyed_fields(&f2_bytes)
                    && let Some((_, _, vi_bytes)) =
                        outer_kd.into_iter().find(|(k, _, _)| k == "VIDEO_INFO")
                    && let Ok(vi_kd) = decode_keyed_fields(&vi_bytes)
                    && let Some((_, _, clip_bytes)) =
                        vi_kd.into_iter().find(|(k, _, _)| k == "Clip")
                    && let Ok(clip_proto) = decode_wrapper_bytes(&clip_bytes)
                    && let Some(p) = decode_bt_clip_path_bytes(&clip_proto)
                {
                    proxy_path = Some(p);
                }
            }
            _ => {}
        }
    }

    (display_name, proxy_path)
}


pub(super) fn is_still_image_path(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "tif"
            | "tiff"
            | "psd"
            | "webp"
            | "bmp"
            | "gif"
            | "heic"
            | "heif"
            | "avif"
            | "svg"
            | "arw"
            | "cr2"
            | "cr3"
            | "nef"
            | "dng"
            | "exr"
            | "dpx"
            | "tga"
    )
}

