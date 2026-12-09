use crate::audio::{
    FairlightMixerData, decode_fairlight_mixer, decode_virtual_audio_track,
    decode_virtual_audio_track_channels, decode_virtual_audio_tracks_map,
};
use crate::binary::{
    ProtoValue, decode_flag_prefixed_hex, decode_keyed_fields, decode_protobuf, decode_utf16be,
    decode_wrapper_bytes, decode_wrapper_hex, hex_decode,
};
use crate::grade::{
    decode_drx_body_top, has_resolve_stabilization_from_top,
    parse_resolve_grade_nodes_with_context_from_top,
};
use crate::state::{
    decode_lockable_blob, decode_media_metadata_blob, decode_mp_item_lockable_blob,
    decode_sequence_setup_blob, resolve_color_to_premiere_label, resolve_folder_color_to_label,
};
use crate::timemap::decode_media_timemap_full;
use crate::titles::{
    decode_edit_page_ofx_param, decode_fusion_text_plus_composition,
    decode_fusion_title_template_name, decode_rich_title_blob, decode_solid_color_qcolor,
    decode_subtitle_fields_text,
};
use crate::windows::parse_resolve_ofx_and_windows_from_top;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AlphaMode, BlendMode, Clip, ClipSourceKind, CustomMetadataType,
    DataLevels, EffectCategory, EffectInstance, EffectParameter, KeyframeInterpolation, Marker,
    MarkerScope, MediaAsset, MediaKind, MotionTransform, NleError, NleFormat, NleResult,
    PointKeyframe, Project, ProjectBin, ProjectReader, Rational, RetimeInterpolation,
    ScalarKeyframe, Sequence, SequenceKind, SolidColorData, SubtitleCue, SubtitleTrack, TextStyle,
    TitleData, TitleKind, Track, TrackKind, Transition, frames_to_timecode, slice_speed_curve,
};
use roxmltree::{Document, Node, ParsingOptions};

const SAFE_XML_OPTIONS: ParsingOptions = ParsingOptions {
    allow_dtd: false,
    nodes_limit: 4_000_000,
};

fn prepare_resolve_xml_safe(raw: &str) -> Option<String> {
    let sanitized = sanitize_resolve_xml(raw);
    nle_core::strip_safe_xml_doctype(&sanitized)
        .ok()
        .map(std::borrow::Cow::into_owned)
}

fn parse_resolve_xml_safe(xml: &str) -> Option<Document<'_>> {
    Document::parse_with_options(xml, SAFE_XML_OPTIONS).ok()
}
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use zip::ZipArchive;

pub struct ResolveReader;

impl ProjectReader for ResolveReader {
    fn format(&self) -> NleFormat {
        NleFormat::DaVinciResolve
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_drp_file(path)
    }
}

/// Read a DaVinci Resolve `.drp` ZIP project archive directly into our canonical `Project` IR.
/// Enables inspecting Resolve projects and exporting Resolve → FCPXML / OTIO / FCP7 XML / `.prproj`.
pub fn read_drp_file(path: &Path) -> NleResult<Project> {
    const MAX_DRP_ENTRIES: usize = 100_000;
    const MAX_DRP_ENTRY_BYTES: usize = 128 * 1024 * 1024;
    const MAX_DRP_TOTAL_BYTES: usize = 512 * 1024 * 1024;

    let file = BufReader::new(File::open(path)?);
    let mut archive = ZipArchive::new(file).map_err(|e| NleError::Archive(e.to_string()))?;
    if archive.len() > MAX_DRP_ENTRIES {
        return Err(NleError::Archive(format!(
            ".drp archive contains too many entries ({})",
            archive.len()
        )));
    }

    let mut members: BTreeMap<String, String> = BTreeMap::new();
    let mut total_bytes = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| NleError::Archive(e.to_string()))?;
        let name = entry.name();
        let needed = name == "project.xml"
            || (name.starts_with("MediaPool/") && name.ends_with("MpFolder.xml"))
            || (name.starts_with("SeqContainer/") && name.ends_with(".xml"));
        if !needed {
            continue;
        }
        let name_owned = name.to_string();
        let remaining = MAX_DRP_TOTAL_BYTES.saturating_sub(total_bytes);
        let entry_limit = remaining.min(MAX_DRP_ENTRY_BYTES);
        let text = nle_core::read_to_string_bounded(&mut entry, entry_limit, &name_owned)?;
        total_bytes = total_bytes.saturating_add(text.len());
        members.insert(name_owned, text);
    }

    if members.is_empty() {
        return Err(NleError::InvalidFormat(format!(
            "'{}' is not a valid DaVinci Resolve project archive (missing project.xml)",
            path.display()
        )));
    }

    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Resolve Project")
        .to_string();

    let project_name = members
        .get("project.xml")
        .and_then(|xml| extract_simple_tag(xml, "ProjectName"))
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name);

    // Decode sequence markers, per-clip markers/colors, and MediaPool clip metadata from project.xml LockableBlobs.
    type MediaMetadataPair = (BTreeMap<String, String>, BTreeMap<String, String>);
    let mut seq_markers_by_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut clip_markers_by_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut mp_markers_by_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut clip_color_by_id: HashMap<String, u32> = HashMap::new();
    let mut media_meta_by_info_id: HashMap<String, MediaMetadataPair> = HashMap::new();
    let mut timeline_handles: Vec<String> = Vec::new();
    let mut current_timeline_index: Option<i64> = None;
    if let Some(proj_xml) = members.get("project.xml")
        && let Some(sanitized) = prepare_resolve_xml_safe(proj_xml)
        && let Some(doc) = parse_resolve_xml_safe(&sanitized)
    {
        let root_el = doc.root_element();
        if let Some(th_vec) = root_el
            .children()
            .find(|n| n.has_tag_name("TimelineHandleVec"))
        {
            for el in th_vec.children().filter(|n| n.has_tag_name("Element")) {
                if let Some(id) = el.text().map(str::trim).filter(|s| !s.is_empty()) {
                    timeline_handles.push(id.to_string());
                }
            }
        }
        current_timeline_index = child_text(root_el, "CurrentTimelineIndex")
            .and_then(|s| s.trim().parse::<i64>().ok());
        for node in root_el.descendants().filter(|n| n.is_element()) {
                match node.tag_name().name() {
                    "Sm2SequenceLockableBlob" => {
                        if let (Some(owner), Some(hex)) = (
                            child_text(node, "BlobOwner"),
                            child_text(node, "FieldsBlob"),
                        ) {
                            let (markers, _) = decode_lockable_blob(&hex, MarkerScope::Sequence);
                            if !markers.is_empty() {
                                seq_markers_by_id.entry(owner).or_default().extend(markers);
                            }
                        }
                    }
                    "Sm2TiItemLockableBlob" => {
                        if let (Some(owner), Some(hex)) = (
                            child_text(node, "BlobOwner"),
                            child_text(node, "FieldsBlob"),
                        ) {
                            let (markers, color) = decode_lockable_blob(&hex, MarkerScope::Clip);
                            if !markers.is_empty() {
                                clip_markers_by_id
                                    .entry(owner.clone())
                                    .or_default()
                                    .extend(markers);
                            }
                            if let Some(c) = color {
                                clip_color_by_id.insert(owner, c);
                            }
                        }
                    }
                    "BtMetadataLockableBlob" => {
                        if let (Some(owner), Some(hex)) = (
                            child_text(node, "BlobOwner"),
                            child_text(node, "FieldsBlob"),
                        ) {
                            let (std_m, custom_m) = decode_media_metadata_blob(&hex);
                            if !std_m.is_empty() || !custom_m.is_empty() {
                                let entry = media_meta_by_info_id.entry(owner).or_default();
                                entry.0.extend(std_m);
                                entry.1.extend(custom_m);
                            }
                        }
                    }
                    "Sm2MpItemLockableBlob" => {
                        if let (Some(owner), Some(hex)) = (
                            child_text(node, "BlobOwner"),
                            child_text(node, "FieldsBlob"),
                        ) {
                            let (std_m, custom_m, color, markers) =
                                decode_mp_item_lockable_blob(&hex);
                            if !std_m.is_empty() || !custom_m.is_empty() {
                                let entry = media_meta_by_info_id.entry(owner.clone()).or_default();
                                entry.0.extend(std_m);
                                entry.1.extend(custom_m);
                            }
                            if !markers.is_empty() {
                                mp_markers_by_id
                                    .entry(owner.clone())
                                    .or_default()
                                    .extend(markers);
                            }
                            if let Some(c) = color {
                                clip_color_by_id.entry(owner).or_insert(c);
                            }
                        }
                    }
                    _ => {}
                }
            }
    }

    struct SeqMeta {
        name: String,
        kind: SequenceKind,
        width: u32,
        height: u32,
        fps: Rational,
        drop_frame: Option<bool>,
        interlaced: bool,
        start_tc_frame: i64,
        mark_in: Option<i64>,
        mark_out: Option<i64>,
        fairlight: Option<FairlightMixerData>,
    }

    let mut seq_meta_by_id: HashMap<String, SeqMeta> = HashMap::new();
    let mut container_to_seq_id: HashMap<String, String> = HashMap::new();
    // Maps Sm2Timeline DbId (in project.xml TimelineHandleVec) -> Sm2Sequence DbId (Sequence.id).
    let mut timeline_handle_to_seq_id: HashMap<String, String> = HashMap::new();
    // Maps MediaPoolItem DbId -> (ClipSourceKind, inner Sm2Sequence DbId) for nested timelines,
    // compound clips, and multicam clips.
    let mut mp_container_by_id: HashMap<String, (ClipSourceKind, String)> = HashMap::new();
    let mut bins: Vec<ProjectBin> = Vec::new();
    let mut media_assets: BTreeMap<String, MediaAsset> = BTreeMap::new();

    for (member_name, xml) in &members {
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
                    if let Some((sm, cm)) = media_meta_by_info_id.get(&db_id) {
                        item_std_meta.extend(sm.clone());
                        item_custom_meta.extend(cm.clone());
                    }
                    for info_node in node
                        .descendants()
                        .filter(|n| n.has_tag_name("BtVideoInfo") || n.has_tag_name("BtAudioInfo"))
                    {
                        if let Some(info_id) = info_node.attribute("DbId")
                            && let Some((sm, cm)) = media_meta_by_info_id.get(info_id)
                        {
                            item_std_meta.extend(sm.clone());
                            item_custom_meta.extend(cm.clone());
                        }
                    }

                    let asset_label_preset = clip_color_by_id
                        .get(&db_id)
                        .and_then(|&c| resolve_color_to_premiere_label(c));
                    let asset_label_name =
                        asset_label_preset.map(|idx| format!("BE.Prefs.LabelColors.{idx}"));

                    // Resolve stores interlaced source-clip Mark In/Out and Sm2MpItemLockableBlob
                    // marker coordinates at field rate (2x frame rate) when ScanType > 0 (50i/60i).
                    let field_scale: i64 = if is_interlaced { 2 } else { 1 };
                    let mut asset_markers = mp_markers_by_id.remove(&db_id).unwrap_or_default();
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

    let seq_dims_by_id: HashMap<String, (u32, u32)> = seq_meta_by_id
        .iter()
        .map(|(id, m)| (id.clone(), (m.width, m.height)))
        .collect();

    let mut sequences = Vec::new();
    // Reversed nested/compound/multicam clips need the referenced inner sequence's duration
    // (which may appear later in `SeqContainer/*.xml`) to invert Resolve's from-end `<In>`.
    // Tuple: (seq_idx, is_video, track_idx, clip_idx, scaled_in_frames, source_dur_frames)
    let mut pending_nested_reversals: Vec<(usize, bool, usize, usize, i64, i64)> = Vec::new();
    for (member_name, xml) in &members {
        if !member_name.starts_with("SeqContainer/") {
            continue;
        }
        let Some(sanitized) = prepare_resolve_xml_safe(xml) else {
            continue;
        };
        let Some(doc) = parse_resolve_xml_safe(&sanitized) else {
            continue;
        };
        let root = doc.root_element();
        let seq_id = root
            .descendants()
            .find(|n| n.has_tag_name("Sequence"))
            .and_then(|n| n.text())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                let container_id = root.attribute("DbId").unwrap_or("seq");
                container_to_seq_id
                    .get(container_id)
                    .cloned()
                    .unwrap_or_else(|| container_id.to_string())
            });
        let meta = seq_meta_by_id.get(&seq_id);
        let seq_name = meta
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("Timeline {}", sequences.len() + 1));
        let seq_kind = meta.map(|m| m.kind).unwrap_or(SequenceKind::Timeline);
        let width = meta.map(|m| m.width).unwrap_or(1920);
        let height = meta.map(|m| m.height).unwrap_or(1080);
        let fps = meta.map(|m| m.fps).unwrap_or(Rational::FPS_25);
        let start_tc_frame = meta.map(|m| m.start_tc_frame).unwrap_or(0);

        let seq_idx = sequences.len();
        let video_tracks = parse_resolve_tracks(
            root,
            "VideoTrackVec",
            TrackKind::Video,
            width,
            height,
            fps,
            start_tc_frame,
            &mp_container_by_id,
            &seq_dims_by_id,
            &clip_markers_by_id,
            &clip_color_by_id,
            &mut media_assets,
            seq_idx,
            &mut pending_nested_reversals,
        );
        let mut audio_tracks = parse_resolve_tracks(
            root,
            "AudioTrackVec",
            TrackKind::Audio,
            width,
            height,
            fps,
            start_tc_frame,
            &mp_container_by_id,
            &seq_dims_by_id,
            &clip_markers_by_id,
            &clip_color_by_id,
            &mut media_assets,
            seq_idx,
            &mut pending_nested_reversals,
        );

        let mut audio_buses = Vec::new();
        if let Some(fl) = meta.and_then(|m| m.fairlight.as_ref()) {
            audio_buses = fl.buses.clone();
            for (idx, tr) in audio_tracks.iter_mut().enumerate() {
                if let Some(&ch) = fl.track_channels.get(&idx) {
                    // Preserve explicit Adaptive multi-channel `<SubType>` widths (e.g. 4ch/10ch/12ch/16ch)
                    // when Fairlight reports fallback Stereo (2) because Fairlight FlexBus doesn't distinguish them.
                    let keep_adaptive_subtype =
                        tr.audio_channels > 2 && tr.audio_channels != 6 && tr.audio_channels != 8 && ch == 2;
                    if !keep_adaptive_subtype {
                        tr.audio_channels = ch;
                    }
                }
                if let Some(bus_id) = fl.track_bus_ids.get(&idx) {
                    tr.output_bus_id = Some(bus_id.clone());
                }
                if let Some(extras) = fl.track_extra_bus_ids.get(&idx) {
                    tr.extra_output_bus_ids = extras.clone();
                }
                if let Some(sends) = fl.track_send_bus_ids.get(&idx) {
                    tr.send_bus_ids = sends.clone();
                }
            }
        }

        let subtitle_tracks = parse_resolve_subtitle_tracks(root, start_tc_frame);

        let dur = video_tracks
            .iter()
            .chain(audio_tracks.iter())
            .flat_map(|t| t.clips.iter())
            .map(|c| c.end_frame)
            .chain(
                subtitle_tracks
                    .iter()
                    .flat_map(|t| t.cues.iter())
                    .map(|c| c.end_frame),
            )
            .max()
            .unwrap_or(0);

        let markers = seq_markers_by_id.remove(&seq_id).unwrap_or_default();

        let mut seq = Sequence {
            id: seq_id,
            name: seq_name,
            kind: seq_kind,
            width,
            height,
            frame_rate: fps,
            duration_frames: dur,
            start_tc_frame,
            mark_in: meta.and_then(|m| m.mark_in),
            mark_out: meta.and_then(|m| m.mark_out),
            video_tracks,
            audio_tracks,
            subtitle_tracks,
            audio_buses,
            markers,
            metadata: BTreeMap::new(),
        };
        if let Some(m) = meta {
            seq.set_drop_frame(m.drop_frame);
            seq.set_interlaced(m.interlaced);
        }
        sequences.push(seq);
    }

    if !pending_nested_reversals.is_empty() {
        let seq_dur_by_id: HashMap<String, i64> = sequences
            .iter()
            .map(|s| (s.id.clone(), s.duration_frames))
            .collect();
        for (seq_idx, is_video, track_idx, clip_idx, scaled_in, s_dur) in pending_nested_reversals {
            if let Some(seq) = sequences.get_mut(seq_idx) {
                let tracks = if is_video {
                    &mut seq.video_tracks
                } else {
                    &mut seq.audio_tracks
                };
                if let Some(clip) = tracks
                    .get_mut(track_idx)
                    .and_then(|t| t.clips.get_mut(clip_idx))
                    && let Some(&inner_dur) = seq_dur_by_id.get(&clip.media_id)
                    && inner_dur > 0
                {
                    let s_out = inner_dur.saturating_sub(scaled_in).max(s_dur);
                    let s_in = s_out.saturating_sub(s_dur).max(0);
                    clip.source_in_frame = s_in;
                    clip.source_out_frame = s_out;
                }
            }
        }
    }

    let mut custom_metadata_schema = BTreeMap::new();
    let mut custom_values_by_key: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for asset in media_assets.values() {
        for (key, val) in &asset.custom_metadata {
            custom_metadata_schema
                .entry(key.clone())
                .or_insert_with(|| key.replace(['.', '_'], " "));
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                custom_values_by_key
                    .entry(key.clone())
                    .or_default()
                    .push(trimmed);
            }
        }
    }
    let mut custom_metadata_types = BTreeMap::new();
    for (key, vals) in custom_values_by_key {
        if vals.is_empty() {
            continue;
        }
        if vals
            .iter()
            .all(|v| v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false"))
        {
            custom_metadata_types.insert(key, CustomMetadataType::Boolean);
        } else if vals.iter().all(|v| v.parse::<i64>().is_ok()) {
            custom_metadata_types.insert(key, CustomMetadataType::Integer);
        } else if vals
            .iter()
            .all(|v| v.parse::<f64>().is_ok_and(|f| f.is_finite()))
            && vals.iter().any(|v| v.contains('.'))
        {
            custom_metadata_types.insert(key, CustomMetadataType::Real);
        }
    }

    let color_config = members
        .get("project.xml")
        .map(|xml| crate::state::read_project_color_config(xml))
        .unwrap_or_default();

    let mut project = Project {
        name: project_name,
        source_format: NleFormat::DaVinciResolve,
        source_path: Some(path.to_string_lossy().into_owned()),
        color_config,
        scale_to_frame_size: true,
        bins,
        media_assets: media_assets.into_values().collect(),
        sequences,
        metadata: BTreeMap::new(),
        custom_metadata_schema,
        custom_metadata_types,
    };
    if let Some(idx) = current_timeline_index
        && idx >= 0
        && let Some(handle_id) = timeline_handles.get(idx as usize)
        && let Some(active_seq_id) = timeline_handle_to_seq_id.get(handle_id)
        && project.sequences.iter().any(|s| &s.id == active_seq_id)
    {
        project.set_active_sequence_id(Some(active_seq_id));
        project.set_open_sequence_ids(std::slice::from_ref(active_seq_id));
    }
    Ok(project)
}

#[allow(clippy::too_many_arguments)]
fn parse_resolve_tracks(
    root: Node<'_, '_>,
    vec_tag: &str,
    kind: TrackKind,
    width: u32,
    height: u32,
    seq_fps: Rational,
    start_tc_frame: i64,
    mp_container_by_id: &HashMap<String, (ClipSourceKind, String)>,
    seq_dims_by_id: &HashMap<String, (u32, u32)>,
    clip_markers_by_id: &HashMap<String, Vec<Marker>>,
    clip_color_by_id: &HashMap<String, u32>,
    media_assets: &mut BTreeMap<String, MediaAsset>,
    seq_idx: usize,
    pending_nested_reversals: &mut Vec<(usize, bool, usize, usize, i64, i64)>,
) -> Vec<Track> {
    let Some(vec_el) = root.children().find(|n| n.has_tag_name(vec_tag)) else {
        return Vec::new();
    };
    let mut tracks = Vec::new();
    for (idx, elem) in vec_el
        .children()
        .filter(|n| n.has_tag_name("Element"))
        .enumerate()
    {
        let Some(track_el) = elem.children().find(|n| n.has_tag_name("Sm2TiTrack")) else {
            continue;
        };
        let flags: u32 = child_text(track_el, "Flags")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let locked = (flags & 1) != 0;
        let disabled = (flags & 2) != 0;
        let name = child_text(track_el, "UserDefinedName")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if kind == TrackKind::Video {
                    format!("V{}", idx + 1)
                } else {
                    format!("A{}", idx + 1)
                }
            });

        let clip_tag = if kind == TrackKind::Video {
            "Sm2TiVideoClip"
        } else {
            "Sm2TiAudioClip"
        };
        let mut clips = Vec::new();
        let mut transitions = Vec::new();
        if let Some(items_el) = track_el.children().find(|n| n.has_tag_name("Items")) {
            for item_el in items_el.children().filter(|n| n.has_tag_name("Element")) {
                if let Some(tnode) = item_el
                    .children()
                    .find(|n| n.has_tag_name("Sm2TiTransition"))
                {
                    let raw_start = child_text(tnode, "Start")
                        .and_then(|s| s.trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    let dur = child_text(tnode, "Duration")
                        .and_then(|s| s.trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    if dur > 0 {
                        let start = raw_start.saturating_sub(start_tc_frame).max(0);
                        let ptype = child_text(tnode, "PrettyType")
                            .filter(|s| !s.is_empty())
                            .or_else(|| child_text(tnode, "Name").filter(|s| !s.is_empty()))
                            .unwrap_or_else(|| "Transition".to_string());
                        let tr_params = child_text(tnode, "EffectFiltersBA")
                            .as_deref()
                            .map(decode_resolve_transition_params)
                            .unwrap_or_default();
                        let (name, effect_id) = if ptype.eq_ignore_ascii_case("Fusion Transition") {
                            let template_id = child_text(tnode, "FieldsBlob")
                                .as_deref()
                                .and_then(decode_transition_template_id);
                            let raw_name = child_text(tnode, "Name")
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Transition"));
                            let resolved_name = raw_name
                                .or_else(|| {
                                    template_id
                                        .as_deref()
                                        .and_then(|t| t.rsplit('/').next())
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                })
                                .unwrap_or_else(|| ptype.clone());
                            let resolved_id =
                                template_id.unwrap_or_else(|| resolved_name.clone());
                            (resolved_name, resolved_id)
                        } else if ptype.eq_ignore_ascii_case("Push")
                            || ptype.eq_ignore_ascii_case("Slide")
                        {
                            let mut label = ptype.clone();
                            if tr_params.get("direction").map(String::as_str) == Some("right") {
                                label.push_str(" Right");
                            }
                            if let Some(mb) = tr_params
                                .get("motion_blur")
                                .and_then(|s| s.parse::<f64>().ok())
                                && mb > 0.0
                            {
                                let pct = (mb * 100.0).round() as u32;
                                if pct >= 100 {
                                    label.push_str(" (Motion Blur)");
                                } else {
                                    label.push_str(&format!(" (Motion Blur {pct}%)"));
                                }
                            }
                            (label.clone(), label)
                        } else {
                            (ptype.clone(), ptype)
                        };
                        let align_code = child_text(tnode, "AlignmentType")
                            .and_then(|s| s.trim().parse::<u32>().ok())
                            .unwrap_or(2);
                        let alignment = match align_code {
                            1 => "start".to_string(),
                            3 => "end".to_string(),
                            _ => "center".to_string(),
                        };
                        transitions.push(Transition {
                            name,
                            effect_id,
                            start_frame: start,
                            end_frame: start.saturating_add(dur),
                            alignment,
                            parameters: tr_params,
                        });
                    }
                    continue;
                }

                // Generators on video tracks: Basic Title (`Rich`), Solid Color, and test-pattern generators
                if kind == TrackKind::Video
                    && let Some(gnode) = item_el
                        .children()
                        .find(|n| n.has_tag_name("Sm2TiGenerator"))
                {
                    let pretty = child_text(gnode, "PrettyType").unwrap_or_default();
                    let raw_start = child_text(gnode, "Start")
                        .and_then(|s| parse_resolve_in_frames_f64(&s))
                        .map(|v| v.round() as i64)
                        .unwrap_or(0);
                    let dur = child_text(gnode, "Duration")
                        .and_then(|s| parse_resolve_in_frames_f64(&s))
                        .map(|v| v.round() as i64)
                        .unwrap_or(0);
                    if dur > 0 {
                        let start = raw_start.saturating_sub(start_tc_frame).max(0);
                        let g_db_id = gnode.attribute("DbId").unwrap_or("").to_string();
                        let g_name = child_text(gnode, "Name")
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| {
                                if pretty.is_empty() {
                                    "Title".to_string()
                                } else {
                                    pretty.clone()
                                }
                            });
                        let fx = child_text(gnode, "EffectFiltersBA")
                            .map(|h| decode_effect_filters(&h, 0, dur, seq_fps))
                            .unwrap_or_default();
                        let g_flags: u32 = child_text(gnode, "Flags")
                            .and_then(|s| s.trim().parse().ok())
                            .unwrap_or(0);
                        let label_preset_index = clip_color_by_id
                            .get(&g_db_id)
                            .and_then(|&c| resolve_color_to_premiere_label(c));
                        let label_name = label_preset_index
                            .map(|idx| format!("BE.Prefs.LabelColors.{idx}"));
                        let clip_markers = clip_markers_by_id
                            .get(&g_db_id)
                            .cloned()
                            .unwrap_or_default();

                        let pretty_lower = pretty.to_ascii_lowercase();
                        let is_solid_or_pattern = pretty_lower == "solid color"
                            || fx.solid_color.is_some()
                            || pretty_lower.contains("color bar")
                            || pretty_lower.contains("grey scale")
                            || pretty_lower.contains("gray scale")
                            || pretty_lower.contains("window")
                            || pretty_lower.contains("four color");

                        if let Some(title_data) = fx.rich_title.or_else(|| {
                            if pretty.eq_ignore_ascii_case("Rich")
                                || pretty.eq_ignore_ascii_case("Text")
                                || pretty_lower.contains("title")
                            {
                                Some(TitleData {
                                    text: g_name.clone(),
                                    kind: TitleKind::Basic,
                                    style: TextStyle::default(),
                                })
                            } else {
                                None
                            }
                        }) {
                            let display_name = title_data
                                .text
                                .lines()
                                .next()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .unwrap_or(g_name);
                            clips.push(Clip {
                                id: g_db_id,
                                name: display_name,
                                media_id: String::new(),
                                media_path: String::new(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::Title,
                                start_frame: start,
                                end_frame: start.saturating_add(dur),
                                source_in_frame: 0,
                                source_out_frame: dur,
                                source_fps: seq_fps,
                                source_width: width,
                                source_height: height,
                                enabled: (g_flags & 2) == 0,
                                label_name,
                                label_preset_index,
                                motion: fx.motion,
                                opacity: fx.opacity,
                                opacity_keyframes: fx.opacity_keyframes,
                                blend_mode: fx.blend_mode,
                                fade_in_frames: fx.video_fade_in_frames,
                                fade_out_frames: fx.video_fade_out_frames,
                                effects: fx.edit_ofx_effects,
                                markers: clip_markers,
                                title_data: Some(title_data),
                                ..Default::default()
                            });
                        } else if is_solid_or_pattern {
                            clips.push(Clip {
                                id: g_db_id,
                                name: g_name,
                                media_id: String::new(),
                                media_path: String::new(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::SolidColor,
                                solid_color: Some(fx.solid_color.unwrap_or_default()),
                                start_frame: start,
                                end_frame: start.saturating_add(dur),
                                source_in_frame: 0,
                                source_out_frame: dur,
                                source_fps: seq_fps,
                                source_width: width,
                                source_height: height,
                                enabled: (g_flags & 2) == 0,
                                label_name,
                                label_preset_index,
                                motion: fx.motion,
                                opacity: fx.opacity,
                                opacity_keyframes: fx.opacity_keyframes,
                                blend_mode: fx.blend_mode,
                                fade_in_frames: fx.video_fade_in_frames,
                                fade_out_frames: fx.video_fade_out_frames,
                                effects: fx.edit_ofx_effects,
                                markers: clip_markers,
                                ..Default::default()
                            });
                        }
                    }
                    continue;
                }

                let Some(cnode) = item_el.children().find(|n| n.has_tag_name(clip_tag)) else {
                    continue;
                };
                // Resolve writes sub-frame audio edits as `integer|<f64le hex>` on <Start>,
                // <Duration>, and <In>. Parse all three with fractional precision so sub-frame
                // audio clips are never dropped and exact tick boundaries survive to Premiere.
                let raw_start_f64 = child_text(cnode, "Start")
                    .and_then(|s| parse_resolve_in_frames_f64(&s))
                    .unwrap_or(0.0);
                let dur_f64 = child_text(cnode, "Duration")
                    .and_then(|s| parse_resolve_in_frames_f64(&s))
                    .unwrap_or(0.0);
                if dur_f64 <= 0.0 {
                    continue;
                }
                let start_f64 = (raw_start_f64 - start_tc_frame as f64).max(0.0);
                let end_f64 = start_f64 + dur_f64;
                let start = start_f64.round() as i64;
                let end = (end_f64.round() as i64).max(start.saturating_add(1));
                let dur = (end - start).max(1);
                let ticks_per_seq_frame = if seq_fps.num > 0 && seq_fps.den > 0 {
                    (ADOBE_TICKS_PER_SECOND as f64) * (seq_fps.den as f64) / (seq_fps.num as f64)
                } else {
                    ADOBE_TICKS_PER_SECOND as f64 / 25.0
                };
                let has_subframe_timeline = kind == TrackKind::Audio
                    && ((start_f64 - start as f64).abs() > 1e-4
                        || (end_f64 - end as f64).abs() > 1e-4
                        || (dur_f64 - dur as f64).abs() > 1e-4);
                let clip_start_ticks = has_subframe_timeline
                    .then(|| (start_f64 * ticks_per_seq_frame).round() as i64);
                let clip_end_ticks = has_subframe_timeline.then(|| {
                    ((end_f64 * ticks_per_seq_frame).round() as i64)
                        .max(clip_start_ticks.unwrap_or(0).saturating_add(1))
                });
                let in_raw = child_text(cnode, "In");
                let in_frame_f64 = in_raw
                    .as_deref()
                    .and_then(parse_resolve_in_frames_f64)
                    .unwrap_or(0.0);
                let in_frame = in_frame_f64.floor() as i64;
                let clip_fps = child_text(cnode, "MediaFrameRate")
                    .and_then(|h| decode_resolve_fps(&h))
                    .unwrap_or(seq_fps);
                let media_path = child_text(cnode, "MediaFilePath").unwrap_or_default();
                let media_id = child_text(cnode, "MediaRef").unwrap_or_else(|| media_path.clone());
                let mut cname = child_text(cnode, "Name").unwrap_or_else(|| "Clip".into());
                let vat_hex = child_text(cnode, "VirtualAudioTrackBA");
                let audio_source_channels = if kind == TrackKind::Audio {
                    vat_hex
                        .as_deref()
                        .map(decode_virtual_audio_track_channels)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let audio_channel = vat_hex
                    .as_deref()
                    .and_then(decode_virtual_audio_track)
                    .map(|(_, ch)| ch)
                    .or_else(|| {
                        child_text(cnode, "MediaTrackIdx")
                            .and_then(|s| s.trim().parse::<u32>().ok())
                            .filter(|&c| c > 0)
                    })
                    .unwrap_or(1);

                let clip_db_id = cnode.attribute("DbId").unwrap_or("").to_string();
                let pretty_type = child_text(cnode, "PrettyType").unwrap_or_default();
                let mut title_data: Option<TitleData> = None;
                let (source_kind, resolved_media_id) =
                    if kind == TrackKind::Video && pretty_type.eq_ignore_ascii_case("Adjustment Clip")
                    {
                        (ClipSourceKind::AdjustmentLayer, String::new())
                    } else if kind == TrackKind::Video
                        && pretty_type.eq_ignore_ascii_case("Fusion Title")
                    {
                        let comp_ba = cnode
                            .descendants()
                            .find(|n| n.has_tag_name("CompositionBA"))
                            .and_then(|n| n.text())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        title_data = comp_ba
                            .and_then(decode_fusion_text_plus_composition)
                            .or_else(|| {
                                let (tpl_name, tpl_path) = child_text(cnode, "FieldsBlob")
                                    .as_deref()
                                    .and_then(decode_fusion_title_template_name)
                                    .unwrap_or_else(|| (cname.clone(), None));
                                if cname.eq_ignore_ascii_case("Fusion Title")
                                    && !tpl_name.is_empty()
                                {
                                    cname = tpl_name.clone();
                                }
                                Some(TitleData {
                                    text: tpl_name,
                                    kind: TitleKind::FusionTextPlus,
                                    style: TextStyle {
                                        template_name: tpl_path,
                                        ..Default::default()
                                    },
                                })
                            });
                        (ClipSourceKind::Title, String::new())
                    } else {
                        match mp_container_by_id.get(&media_id) {
                            Some((sk, inner_seq_id)) => (*sk, inner_seq_id.clone()),
                            None => (ClipSourceKind::Media, media_id.clone()),
                        }
                    };

                let (mut speed_percent, mut reversed, mut freeze_hold_sec, mut speed_keyframes) =
                    child_text(cnode, "MediaTimemapBA")
                        .and_then(|h| decode_media_timemap_full(&h))
                        .unwrap_or((100.0, false, None, Vec::new()));
                let asset_is_image = match media_assets.get(&resolved_media_id) {
                    Some(a) => a.media_kind == MediaKind::Image,
                    None => is_still_image_path(&media_path),
                };
                let is_still_clip = kind == TrackKind::Video
                    && source_kind == ClipSourceKind::Media
                    && (asset_is_image
                        || (in_frame == 86_400
                            && freeze_hold_sec.is_some_and(|h| h.abs() < 1e-6)
                            && speed_keyframes.is_empty()));
                if is_still_clip {
                    speed_percent = 100.0;
                    reversed = false;
                    freeze_hold_sec = None;
                    speed_keyframes.clear();
                    if let Some(a) = media_assets.get_mut(&resolved_media_id) {
                        a.media_kind = MediaKind::Image;
                    }
                }
                let mut sliced_source_range: Option<(f64, f64)> = None;
                if speed_keyframes.len() > 2 && dur > 0 {
                    let clip_in_sec = in_frame_f64.max(0.0) / seq_fps.as_f64().max(1.0);
                    let clip_dur_sec = (dur as f64) / seq_fps.as_f64().max(1.0);
                    if let Some(sliced) =
                        slice_speed_curve(&speed_keyframes, clip_in_sec, clip_dur_sec)
                    {
                        speed_keyframes = sliced.speed_keyframes;
                        speed_percent = sliced.speed_percent;
                        reversed = sliced.reversed;
                        if sliced.freeze_hold_sec.is_some() {
                            freeze_hold_sec = sliced.freeze_hold_sec;
                        }
                        sliced_source_range = Some((sliced.source_min_sec, sliced.source_max_sec));
                    }
                }
                let (
                    effective_in_frame,
                    effective_out_frame,
                    effective_in_ticks,
                    effective_out_ticks,
                ) = if is_still_clip {
                    (0, dur.max(1), None, None)
                } else if let Some(hold_sec) = freeze_hold_sec {
                    let h = (hold_sec * clip_fps.as_f64()).round() as i64;
                    let h_ticks = (hold_sec.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
                    (h, h.saturating_add(dur.max(1)), Some(h_ticks), None)
                } else if let Some((s_min, s_max)) = sliced_source_range {
                    let s_in = (s_min.max(0.0) * clip_fps.as_f64()).round() as i64;
                    let s_out = ((s_max.max(s_min) * clip_fps.as_f64()).round() as i64)
                        .max(s_in.saturating_add(1));
                    let s_in_t = (s_min.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
                    let s_out_t = ((s_max.max(s_min) * ADOBE_TICKS_PER_SECOND as f64).round()
                        as i64)
                        .max(s_in_t.saturating_add(1));
                    (s_in, s_out, Some(s_in_t), Some(s_out_t))
                } else if let Some(first_kf) = speed_keyframes.first() {
                    let s_in = (first_kf.source_sec.max(0.0) * clip_fps.as_f64()).round() as i64;
                    let s_max = speed_keyframes
                        .iter()
                        .map(|k| k.source_sec)
                        .fold(first_kf.source_sec, f64::max);
                    let s_out = ((s_max.max(0.0) * clip_fps.as_f64()).round() as i64)
                        .max(s_in.saturating_add(1));
                    let s_in_t =
                        (first_kf.source_sec.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round()
                            as i64;
                    let s_out_t = ((s_max.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64)
                        .max(s_in_t.saturating_add(1));
                    (s_in, s_out, Some(s_in_t), Some(s_out_t))
                } else {
                    let fps_ratio = if seq_fps.as_f64() > 0.0
                        && clip_fps.as_f64() > 0.0
                        && (seq_fps.as_f64() - clip_fps.as_f64()).abs() > 1e-3
                    {
                        clip_fps.as_f64() / seq_fps.as_f64()
                    } else {
                        1.0
                    };
                    let spd = if speed_percent.is_finite() && speed_percent.abs() > 1e-3 {
                        speed_percent.abs() / 100.0
                    } else {
                        1.0
                    };
                    // Resolve stores `<In>` in record-domain frames (`source / source_fps / |speed| * seq_fps`,
                    // and measured backwards from media end when `reversed == true`). Normalize back into
                    // canonical source-media frames here AND preserve exact Adobe ticks so sub-source-frame
                    // J/L-cut sync (e.g. 25fps clips on odd 50fps timeline frames) survives round-trips.
                    let scaled_in = ((in_frame_f64.max(0.0)) * fps_ratio * spd).round() as i64;
                    let s_dur = ((dur_f64.max(1e-3)) * fps_ratio * spd).round().max(1.0) as i64;
                    let scaled_in_ticks =
                        (in_frame_f64.max(0.0) * spd * ticks_per_seq_frame).round() as i64;
                    let s_dur_ticks = (dur_f64.max(1e-3) * spd * ticks_per_seq_frame)
                        .round()
                        .max(1.0) as i64;
                    if reversed {
                        if source_kind.is_nested_container() {
                            pending_nested_reversals.push((
                                seq_idx,
                                kind == TrackKind::Video,
                                tracks.len(),
                                clips.len(),
                                scaled_in,
                                s_dur,
                            ));
                            (scaled_in, scaled_in.saturating_add(s_dur), None, None)
                        } else {
                            let asset_dur = media_assets
                                .get(&media_id)
                                .map(|a| a.duration_frames)
                                .unwrap_or(0);
                            if asset_dur > 0 {
                                let s_out = asset_dur.saturating_sub(scaled_in).max(s_dur);
                                let s_in = s_out.saturating_sub(s_dur).max(0);
                                let asset_ticks = clip_fps.frames_to_adobe_ticks(asset_dur);
                                let s_out_t =
                                    asset_ticks.saturating_sub(scaled_in_ticks).max(s_dur_ticks);
                                let s_in_t = s_out_t.saturating_sub(s_dur_ticks).max(0);
                                (s_in, s_out, Some(s_in_t), Some(s_out_t))
                            } else {
                                (
                                    scaled_in,
                                    scaled_in.saturating_add(s_dur),
                                    Some(scaled_in_ticks),
                                    Some(scaled_in_ticks.saturating_add(s_dur_ticks)),
                                )
                            }
                        }
                    } else {
                        (
                            scaled_in,
                            scaled_in.saturating_add(s_dur),
                            Some(scaled_in_ticks),
                            Some(scaled_in_ticks.saturating_add(s_dur_ticks)),
                        )
                    }
                };

                let (active_angle, link_group_id) = child_text(cnode, "FieldsBlob")
                    .map(|h| decode_clip_fields_blob(&h, &clip_db_id))
                    .unwrap_or((None, None));

                let mut fx = child_text(cnode, "EffectFiltersBA")
                    .map(|h| decode_effect_filters(&h, in_frame, dur, seq_fps))
                    .unwrap_or_default();

                // Backfill MediaAsset full path when Resolve 21.2 zstd-compressed BtVideoInfo/Clip
                // could not be unpacked directly from MpFolder.xml.
                let mut clip_w = width;
                let mut clip_h = height;
                let mut clip_par = 1.0_f64;
                if source_kind.is_nested_container() {
                    if let Some(&(sw, sh)) = seq_dims_by_id.get(&resolved_media_id)
                        && sw > 0
                        && sh > 0
                    {
                        clip_w = sw;
                        clip_h = sh;
                    }
                } else if let Some(asset) = media_assets.get_mut(&media_id) {
                    if !media_path.is_empty() && (asset.path.is_empty() || asset.path == asset.name)
                    {
                        asset.path = media_path.clone();
                    }
                    if asset.width > 0 && asset.height > 0 {
                        clip_w = asset.width;
                        clip_h = asset.height;
                    }
                    if let Some(par) = asset.pixel_aspect_ratio.filter(|p| p.is_finite() && *p > 0.0)
                    {
                        clip_par = par;
                    }
                }

                // Resolve's ZoomX/ZoomY are relative to the fitted frame ("Scale entire image to fit"),
                // whereas our canonical MotionTransform.scale (and Premiere's Motion Scale) is relative
                // to the clip's native source pixel dimensions. Convert fitted zoom -> native pixel scale.
                if kind == TrackKind::Video
                    && (source_kind == ClipSourceKind::Media || source_kind.is_nested_container())
                    && clip_w > 0
                    && clip_h > 0
                    && width > 0
                    && height > 0
                    && (clip_w != width || clip_h != height || (clip_par - 1.0).abs() > 1e-3)
                {
                    let eff_w = (clip_w as f64) * clip_par;
                    let (fit_x, fit_y) = match fx.scaling_mode {
                        // 1 = Crop (1:1 native pixels, no pre-scaling)
                        Some(1) => (1.0, 1.0),
                        // 3 = Fill (cover)
                        Some(3) => {
                            let f = (width as f64 / eff_w).max(height as f64 / clip_h as f64);
                            (f, f)
                        }
                        // 4 = Stretch (independent X/Y stretch to timeline frame)
                        Some(4) => (width as f64 / eff_w, height as f64 / clip_h as f64),
                        // 0 / 2 / None = Fit (contain)
                        _ => {
                            let f = (width as f64 / eff_w).min(height as f64 / clip_h as f64);
                            (f, f)
                        }
                    };
                    if fit_x.is_finite() && fit_x > 1e-6 && fit_y.is_finite() && fit_y > 1e-6 {
                        let base_y_before = fx.motion.scale_y.unwrap_or(fx.motion.scale);
                        fx.motion.scale *= fit_x;
                        if let Some(sy) = fx.motion.scale_y.as_mut() {
                            *sy *= fit_y;
                        } else if (fit_x - fit_y).abs() > 1e-4 {
                            fx.motion.scale_y = Some(base_y_before * fit_y);
                        }
                        for kf in &mut fx.motion.scale_keyframes {
                            kf.value *= fit_x;
                        }
                        if !fx.motion.scale_y_keyframes.is_empty() {
                            for kf in &mut fx.motion.scale_y_keyframes {
                                kf.value *= fit_y;
                            }
                        } else if !fx.motion.scale_keyframes.is_empty()
                            && (fit_x - fit_y).abs() > 1e-4
                        {
                            fx.motion.scale_y_keyframes = fx
                                .motion
                                .scale_keyframes
                                .iter()
                                .map(|kf| ScalarKeyframe {
                                    time_sec: kf.time_sec,
                                    value: (kf.value / fit_x) * fit_y,
                                    interpolation: kf.interpolation,
                                })
                                .collect();
                        }
                    }
                }

                let label_preset_index = clip_color_by_id
                    .get(&clip_db_id)
                    .and_then(|&c| resolve_color_to_premiere_label(c));
                let label_name =
                    label_preset_index.map(|idx| format!("BE.Prefs.LabelColors.{idx}"));
                let clip_markers = clip_markers_by_id
                    .get(&clip_db_id)
                    .cloned()
                    .unwrap_or_default();

                let mut clip_effects = fx.edit_ofx_effects;
                let mut lumetri_effects = Vec::new();
                if kind == TrackKind::Video
                    && let Some(vt) = cnode.children().find(|n| n.has_tag_name("pLmVerTable"))
                {
                    let active_id = vt
                        .descendants()
                        .find(|n| n.has_tag_name("pActive"))
                        .and_then(|n| n.text())
                        .map(|s| s.trim().to_string());
                    let versions: Vec<_> = vt
                        .descendants()
                        .filter(|n| n.tag_name().name().ends_with("LmVersion"))
                        .collect();
                    let active_body = active_id
                        .as_deref()
                        .and_then(|aid| {
                            versions
                                .iter()
                                .find(|v| v.attribute("DbId") == Some(aid))
                                .and_then(|v| {
                                    v.children()
                                        .find(|c| c.has_tag_name("Body"))
                                        .and_then(|b| b.text())
                                })
                        })
                        .or_else(|| {
                            vt.descendants()
                                .filter(|n| n.has_tag_name("Body"))
                                .filter_map(|b| b.text())
                                .next()
                        });

                    if let Some(body) = active_body
                        && let Some(top) = decode_drx_body_top(body)
                    {
                        let drx_in_frame = if is_still_clip {
                            in_frame
                        } else {
                            effective_in_frame
                        };
                        lumetri_effects = parse_resolve_grade_nodes_with_context_from_top(
                            &top,
                            drx_in_frame,
                            clip_fps.as_f64(),
                            width,
                            height,
                        );
                        let ofx_and_windows = parse_resolve_ofx_and_windows_from_top(
                            &top,
                            drx_in_frame,
                            clip_fps.as_f64(),
                            width,
                            height,
                        );
                        clip_effects.extend(ofx_and_windows);
                        if has_resolve_stabilization_from_top(&top) {
                            clip_effects.push(EffectInstance {
                                id: "resolve-stab".to_string(),
                                match_name: "resolve.inspector.stabilization".to_string(),
                                display_name: "Stabilization".to_string(),
                                category: EffectCategory::Stabilization,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: false,
                                parameters: Vec::new(),
                                masks: Vec::new(),
                            });
                        }
                    }
                }

                let clip_flags: u32 = child_text(cnode, "Flags")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                let clip_enabled = (clip_flags & 2) == 0;

                let clip_display_name = if let Some(ref td) = title_data {
                    td.text
                        .lines()
                        .next()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or(cname)
                } else {
                    cname
                };

                clips.push(Clip {
                    id: clip_db_id,
                    name: clip_display_name,
                    media_id: resolved_media_id,
                    media_path,
                    media_kind: if kind == TrackKind::Video {
                        if is_still_clip {
                            MediaKind::Image
                        } else {
                            MediaKind::Video
                        }
                    } else {
                        MediaKind::Audio
                    },
                    source_kind,
                    solid_color: None,
                    active_angle,
                    start_frame: start,
                    end_frame: end,
                    start_ticks: clip_start_ticks,
                    end_ticks: clip_end_ticks,
                    source_in_frame: effective_in_frame,
                    source_out_frame: effective_out_frame,
                    source_in_ticks: effective_in_ticks,
                    source_out_ticks: effective_out_ticks,
                    source_fps: clip_fps,
                    source_width: clip_w,
                    source_height: clip_h,
                    speed_percent,
                    reversed,
                    speed_keyframes,
                    retime_interpolation: fx.retime_interpolation,
                    maintain_audio_pitch: None,
                    enabled: clip_enabled,
                    audio_channel,
                    audio_source_channels,
                    link_group_id,
                    label_name,
                    label_preset_index,
                    motion: fx.motion,
                    opacity: fx.opacity,
                    opacity_keyframes: if kind == TrackKind::Video {
                        fx.opacity_keyframes
                    } else {
                        Vec::new()
                    },
                    blend_mode: fx.blend_mode,
                    volume_db: if kind == TrackKind::Audio {
                        fx.volume_db
                    } else {
                        0.0
                    },
                    volume_keyframes: if kind == TrackKind::Audio {
                        fx.volume_keyframes
                    } else {
                        Vec::new()
                    },
                    pan: if kind == TrackKind::Audio {
                        fx.pan
                    } else {
                        0.0
                    },
                    pan_keyframes: if kind == TrackKind::Audio {
                        fx.pan_keyframes
                    } else {
                        Vec::new()
                    },
                    pitch_semitones: if kind == TrackKind::Audio {
                        fx.pitch_semitones
                    } else {
                        0.0
                    },
                    fade_in_frames: if kind == TrackKind::Audio {
                        fx.audio_fade_in_frames
                    } else {
                        fx.video_fade_in_frames
                    },
                    fade_out_frames: if kind == TrackKind::Audio {
                        fx.audio_fade_out_frames
                    } else {
                        fx.video_fade_out_frames
                    },
                    fade_in_curve: if kind == TrackKind::Audio {
                        fx.audio_fade_in_curve
                    } else {
                        None
                    },
                    fade_out_curve: if kind == TrackKind::Audio {
                        fx.audio_fade_out_curve
                    } else {
                        None
                    },
                    lumetri_effects,
                    effects: clip_effects,
                    markers: clip_markers,
                    title_data,
                });
            }
        }

        let audio_channels = if kind == TrackKind::Audio {
            match child_text(track_el, "SubType").and_then(|s| s.trim().parse::<u32>().ok()) {
                Some(1) => 1,
                Some(0) => 2,
                Some(4) => 6,
                Some(s) if s > 256 => (s - 256).min(32),
                _ => 2,
            }
        } else {
            0
        };

        tracks.push(Track {
            index: idx + 1,
            kind,
            name,
            enabled: !disabled,
            locked,
            muted: disabled,
            solo: false,
            audio_channels,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips,
            transitions,
            markers: Vec::new(),
        });
    }
    tracks
}

/// Parse Resolve 21.2 `<SubtitleTrackVec>` tracks, including individual `<Sm2TiGenerator PrettyType="Subtitle">`
/// cues and optional `<FusionCompHolderItems>` track-level Fusion `Text+` styling.
fn parse_resolve_subtitle_tracks(root: Node<'_, '_>, start_tc_frame: i64) -> Vec<SubtitleTrack> {
    let Some(vec_el) = root.children().find(|n| n.has_tag_name("SubtitleTrackVec")) else {
        return Vec::new();
    };
    let mut tracks = Vec::new();
    for (idx, elem) in vec_el
        .children()
        .filter(|n| n.has_tag_name("Element"))
        .enumerate()
    {
        let Some(track_el) = elem.children().find(|n| n.has_tag_name("Sm2TiTrack")) else {
            continue;
        };
        let flags: u32 = child_text(track_el, "Flags")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let locked = (flags & 1) != 0;
        let disabled = (flags & 2) != 0;
        let name = child_text(track_el, "UserDefinedName")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("ST{}", idx + 1));

        // Optional track-level Fusion Text+ style inside `<FusionCompHolderItems>`
        let mut style = TextStyle::default();
        if let Some(holder) = track_el
            .children()
            .find(|n| n.has_tag_name("FusionCompHolderItems"))
            && let Some(comp_ba) = holder
                .descendants()
                .find(|n| n.has_tag_name("CompositionBA"))
                .and_then(|n| n.text())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && let Some(decoded) = decode_fusion_text_plus_composition(comp_ba)
        {
            style = decoded.style;
        }

        let mut cues = Vec::new();
        if let Some(items_el) = track_el.children().find(|n| n.has_tag_name("Items")) {
            for item_el in items_el.children().filter(|n| n.has_tag_name("Element")) {
                let Some(gnode) = item_el
                    .children()
                    .find(|n| n.has_tag_name("Sm2TiGenerator"))
                else {
                    continue;
                };
                let raw_start = child_text(gnode, "Start")
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                let dur = child_text(gnode, "Duration")
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                if dur <= 0 {
                    continue;
                }
                let start = raw_start.saturating_sub(start_tc_frame).max(0);
                let g_flags: u32 = child_text(gnode, "Flags")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                let name_text = child_text(gnode, "Name")
                    .map(|s| s.replace("\r\n", "\n").replace('\r', "\n"))
                    .unwrap_or_default();
                let text = if !name_text.trim().is_empty() {
                    name_text.trim().to_string()
                } else {
                    child_text(gnode, "FieldsBlob")
                        .as_deref()
                        .and_then(decode_subtitle_fields_text)
                        .unwrap_or_default()
                };
                if text.is_empty() {
                    continue;
                }
                cues.push(SubtitleCue {
                    id: gnode
                        .attribute("DbId")
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("sub-{}-{}", idx + 1, cues.len() + 1)),
                    start_frame: start,
                    end_frame: start.saturating_add(dur),
                    text,
                    enabled: (g_flags & 2) == 0,
                    style_override: None,
                });
            }
        }
        cues.sort_by_key(|c| c.start_frame);
        tracks.push(SubtitleTrack {
            index: idx + 1,
            name,
            language: None,
            enabled: !disabled,
            locked,
            style,
            cues,
        });
    }
    tracks
}

fn sanitize_resolve_xml(xml: &str) -> String {
    xml.replace("<ListMgt::", "<ListMgt__")
        .replace("</ListMgt::", "</ListMgt__")
        .replace("<Gallery::", "<Gallery__")
        .replace("</Gallery::", "</Gallery__")
}

fn extract_simple_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)?;
    let raw = &xml[s..s + e];
    Some(
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

fn child_text(node: Node<'_, '_>, tag: &str) -> Option<String> {
    node.children()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .map(|s| s.to_string())
}

fn decode_resolve_fps_and_df(hex: &str) -> Option<(Rational, bool)> {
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

fn decode_resolve_fps(hex: &str) -> Option<Rational> {
    decode_resolve_fps_and_df(hex).map(|(fps, _)| fps)
}

fn decode_resolve_resolution(hex: &str) -> Option<(u32, u32)> {
    let bytes = hex_decode(hex).ok()?;
    if bytes.len() < 16 {
        return None;
    }
    let w = u64::from_be_bytes(bytes[0..8].try_into().ok()?) as u32;
    let h = u64::from_be_bytes(bytes[8..16].try_into().ok()?) as u32;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

fn decode_resolve_media_extents(hex: &str) -> Option<(f64, f64)> {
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

fn decode_bt_geometry(hex: &str) -> (Option<(u32, u32)>, Option<f64>, bool) {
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

fn decode_bt_time(hex: &str) -> (Option<i64>, Option<i64>, Option<Rational>) {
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

fn decode_bt_clip_codec(hex: &str) -> Option<String> {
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
fn decode_bt_radiometry(hex: &str) -> (AlphaMode, DataLevels, Option<u16>) {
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

fn decode_bt_audio_tracks(hex: &str) -> BtAudioTracksDecoded {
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

fn decode_bt_clip_path(hex: &str) -> Option<String> {
    let raw = decode_wrapper_hex(hex).ok()?;
    decode_bt_clip_path_bytes(&raw)
}

/// Decode MediaPool `Sm2MpVideoClip/FieldsBlob` / `Sm2MpAudioClip/FieldsBlob` (wrapper protobuf) for:
/// - Custom Media Pool display clip name (`f1.f1.f1.f2` on `Sm2MpVideoClip`, `f1.f1.f2` on `Sm2MpAudioClip`, UTF-8)
/// - Linked proxy file path (`f2` keyed-dict `"VIDEO_INFO"` -> keyed-dict `"Clip"` wrapper protobuf)
fn decode_mp_clip_fields_blob(hex: &str, is_audio: bool) -> (Option<String>, Option<String>) {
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

/// Decode Resolve 21.2 transition parameters from `<Sm2TiTransition><EffectFiltersBA>`:
/// - `Filter 100` (Push) / `Filter 98` (Slide): `direction` (`Param 85`/`86`), `motion_blur` (`Param 150`),
///   `border` (`Param 66`), `feather` (`Param 69`), `ease` (`Param 73`).
/// - `Filter 18` (Cross Dissolve): `dissolve_start` (`Param 62`), `dissolve_end` (`Param 63`), `ease` (`Param 73`).
/// - `Filter 78` (Smooth Cut): `smooth_mode` (`Param 90`).
/// - `Filter 80` (Cross Fade): `fade_curve_in` (`Param 74`), `fade_curve_out` (`Param 75`).
fn decode_resolve_transition_params(hex: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(raw) = decode_wrapper_hex(hex) else {
        return out;
    };
    let Ok(outer) = decode_protobuf(&raw) else {
        return out;
    };
    for f in outer {
        if f.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(filter_bytes) = f.value else {
            continue;
        };
        let Ok(filter_fields) = decode_protobuf(&filter_bytes) else {
            continue;
        };
        let filter_id = filter_fields.iter().find_map(|x| match (x.number, &x.value) {
            (1, ProtoValue::Varint(id)) => Some(*id),
            _ => None,
        });
        for pf in filter_fields {
            if pf.number != 9 {
                continue;
            }
            let ProtoValue::Bytes(param_bytes) = pf.value else {
                continue;
            };
            if param_bytes.is_empty() {
                continue;
            }
            let Ok(param_fields) = decode_protobuf(&param_bytes) else {
                continue;
            };
            let param_id = param_fields.iter().find_map(|x| match (x.number, &x.value) {
                (1, ProtoValue::Varint(id)) => Some(*id),
                _ => None,
            });
            let f3_bytes = param_fields.iter().find_map(|x| match (x.number, &x.value) {
                (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            });
            let (Some(pid), Some(f3)) = (param_id, f3_bytes) else {
                continue;
            };
            let Ok(f3_msg) = decode_protobuf(f3) else {
                continue;
            };
            let Some(ProtoValue::Bytes(f31)) = f3_msg
                .iter()
                .find(|x| x.number == 1)
                .map(|x| &x.value)
            else {
                continue;
            };
            let Ok(val_msg) = decode_protobuf(f31) else {
                continue;
            };
            let get_varint = |fnum: u32| -> Option<u64> {
                val_msg.iter().find_map(|x| match (x.number, &x.value) {
                    (n, ProtoValue::Varint(v)) if n == fnum => Some(*v),
                    _ => None,
                })
            };
            let get_f64 = |fnum: u32| -> Option<f64> {
                val_msg.iter().find_map(|x| match (x.number, &x.value) {
                    (n, ProtoValue::Fixed64(b)) if n == fnum => {
                        let v = f64::from_le_bytes(*b);
                        v.is_finite().then_some(v)
                    }
                    _ => None,
                })
            };
            match (filter_id, pid) {
                (Some(98 | 100), 85 | 86) => {
                    if let Some(v) = get_varint(4) {
                        let dir = match v {
                            0 => "left",
                            1 => "right",
                            2 => "up",
                            3 => "down",
                            other => {
                                out.insert("direction".into(), other.to_string());
                                continue;
                            }
                        };
                        out.insert("direction".into(), dir.into());
                    }
                }
                (Some(98 | 100), 150) => {
                    if let Some(v) = get_f64(2)
                        && v > 0.0
                    {
                        out.insert("motion_blur".into(), format!("{:.4}", v.clamp(0.0, 1.0)));
                    }
                }
                (Some(98 | 100), 66) => {
                    if let Some(v) = get_f64(2)
                        && v > 0.0
                    {
                        out.insert("border".into(), format!("{v:.4}"));
                    }
                }
                (Some(98 | 100), 69) => {
                    if let Some(v) = get_varint(5).or_else(|| get_varint(4))
                        && v != 0
                    {
                        out.insert("feather".into(), "true".into());
                    }
                }
                (_, 73) => {
                    if let Some(v) = get_varint(4) {
                        let ease = match v {
                            1 => "in",
                            2 => "out",
                            3 => "in_out",
                            4 => "custom",
                            _ => "linear",
                        };
                        out.insert("ease".into(), ease.into());
                    }
                }
                (Some(18), 62) => {
                    if let Some(v) = get_varint(1) {
                        out.insert("dissolve_start".into(), v.to_string());
                    }
                }
                (Some(18), 63) => {
                    if let Some(v) = get_varint(1) {
                        out.insert("dissolve_end".into(), v.to_string());
                    }
                }
                (Some(78), 90) => {
                    if let Some(v) = get_varint(4) {
                        out.insert("smooth_mode".into(), v.to_string());
                    }
                }
                (Some(80), 74) => {
                    if let Some(v) = get_varint(4) {
                        out.insert("fade_curve_in".into(), v.to_string());
                    }
                }
                (Some(80), 75) => {
                    if let Some(v) = get_varint(4) {
                        out.insert("fade_curve_out".into(), v.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Decode Fusion Transition template path from `<Sm2TiTransition><FieldsBlob>`
/// (`f1.f4`, e.g. `"Templates/Edit/Transitions/Slide Right"`).
fn decode_transition_template_id(hex: &str) -> Option<String> {
    let raw = decode_wrapper_hex(hex).ok()?;
    let outer = decode_protobuf(&raw).ok()?;
    for f in outer {
        if f.number == 1
            && let ProtoValue::Bytes(f1_bytes) = f.value
            && let Ok(inner) = decode_protobuf(&f1_bytes)
        {
            for sf in inner {
                if sf.number == 4
                    && let ProtoValue::Bytes(path_bytes) = sf.value
                    && let Ok(s) = String::from_utf8(path_bytes)
                {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Decode Resolve 21.2 clip `<FieldsBlob>` (supports `0x80` and `0x81` zstd) for:
/// - `active_angle` (UTF-8 camera/angle name at `f1.f3`, e.g. `"Camera 3"`)
/// - `link_group_id` (canonical group ID computed from `f1.f1.f1` keyed-dict of linked sibling DbIds)
fn decode_clip_fields_blob(hex: &str, self_db_id: &str) -> (Option<String>, Option<String>) {
    let Ok(raw) = decode_wrapper_hex(hex) else {
        return (None, None);
    };
    let Ok(outer) = decode_protobuf(&raw) else {
        return (None, None);
    };
    let mut active_angle: Option<String> = None;
    let mut linked_ids: Vec<String> = Vec::new();

    for f in outer {
        if f.number == 1
            && let ProtoValue::Bytes(f1_bytes) = f.value
            && let Ok(inner) = decode_protobuf(&f1_bytes)
        {
            for sf in inner {
                match (sf.number, sf.value) {
                    (1, ProtoValue::Bytes(f11_bytes)) => {
                        if let Ok(sub) = decode_protobuf(&f11_bytes) {
                            for ssf in sub {
                                if ssf.number == 1
                                    && let ProtoValue::Bytes(dict_bytes) = ssf.value
                                    && let Ok(entries) = decode_keyed_fields(&dict_bytes)
                                {
                                    for (_, kind, val) in entries {
                                        if kind == 10
                                            && let Ok(id) = decode_utf16be(&val)
                                        {
                                            let id = id.trim().to_string();
                                            if !id.is_empty() {
                                                linked_ids.push(id);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    (3, ProtoValue::Bytes(angle_bytes)) => {
                        if let Ok(s) = String::from_utf8(angle_bytes) {
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                active_angle = Some(trimmed.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let link_group_id = if !linked_ids.is_empty() {
        if !self_db_id.is_empty() {
            linked_ids.push(self_db_id.to_string());
        }
        linked_ids.sort();
        linked_ids.dedup();
        linked_ids
            .first()
            .map(|min_id| format!("resolve-link-{min_id}"))
    } else {
        None
    };

    (active_angle, link_group_id)
}

struct DecodedResolveEffects {
    motion: MotionTransform,
    opacity: f64,
    opacity_keyframes: Vec<ScalarKeyframe>,
    blend_mode: BlendMode,
    retime_interpolation: RetimeInterpolation,
    /// Filter 44 Param 92 (`Scaling`): `Some(3)` = Fill, `Some(2)` = Fit, `Some(1)` = Crop, `Some(4)` = Stretch.
    scaling_mode: Option<u64>,
    volume_db: f64,
    volume_keyframes: Vec<ScalarKeyframe>,
    pan: f64,
    pan_keyframes: Vec<ScalarKeyframe>,
    pitch_semitones: f64,
    video_fade_in_frames: i64,
    video_fade_out_frames: i64,
    audio_fade_in_frames: i64,
    audio_fade_out_frames: i64,
    audio_fade_in_curve: Option<[f64; 2]>,
    audio_fade_out_curve: Option<[f64; 2]>,
    rich_title: Option<TitleData>,
    solid_color: Option<SolidColorData>,
    edit_ofx_effects: Vec<EffectInstance>,
}

impl Default for DecodedResolveEffects {
    fn default() -> Self {
        Self {
            motion: MotionTransform::default(),
            opacity: 100.0,
            opacity_keyframes: Vec::new(),
            blend_mode: BlendMode::Normal,
            retime_interpolation: RetimeInterpolation::Default,
            scaling_mode: None,
            volume_db: 0.0,
            volume_keyframes: Vec::new(),
            pan: 0.0,
            pan_keyframes: Vec::new(),
            pitch_semitones: 0.0,
            video_fade_in_frames: 0,
            video_fade_out_frames: 0,
            audio_fade_in_frames: 0,
            audio_fade_out_frames: 0,
            audio_fade_in_curve: None,
            audio_fade_out_curve: None,
            rich_title: None,
            solid_color: None,
            edit_ofx_effects: Vec::new(),
        }
    }
}

/// Compute trailing payload bytes after the value field in a Resolve `param.f10` keyframe record:
/// - `flags & 0x0001 != 0`: +48 bytes (6 × `f64le` Bezier tangent handles; e.g. `0x000D`, `0x0035`)
/// - `flags & 0x0200 != 0`: +8 bytes (`f64le` audio curve tension; e.g. `0x020C`)
fn resolve_f10_extra_bytes(flags: u16) -> usize {
    let mut extra = 0usize;
    if (flags & 0x0001) != 0 {
        extra += 48;
    }
    if (flags & 0x0200) != 0 {
        extra += 8;
    }
    extra
}

/// Decode Resolve's compact `param.f10` scalar keyframe array.
/// Supports linear (`0x000C`, 16 B/entry), Bezier eased (`0x000D`, 64 B/entry — e.g. AI Smart Reframe
/// Pan/Tilt & Dynamic Zoom), and audio curve tension (`0x020C`, 24 B/entry — e.g. Volume keyframes).
/// Returns `(source_frame, value, interpolation)` tuples sorted by frame.
fn decode_resolve_f10_scalar(raw: &[u8]) -> Vec<(i64, f64, KeyframeInterpolation)> {
    if raw.len() < 4 + 16 {
        return Vec::new();
    }
    let body = &raw[4..];
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 16 <= body.len() {
        let frame = i32::from_le_bytes(body[pos..pos + 4].try_into().unwrap()) as i64;
        let flags = u16::from_le_bytes(body[pos + 6..pos + 8].try_into().unwrap());
        if (flags & 0x003C) != 0x000C {
            break;
        }
        let step = 16 + resolve_f10_extra_bytes(flags);
        if pos + step > body.len() {
            break;
        }
        let val = f64::from_le_bytes(body[pos + 8..pos + 16].try_into().unwrap());
        let interp = if (flags & 0x0001) != 0 {
            KeyframeInterpolation::Bezier
        } else {
            KeyframeInterpolation::Linear
        };
        if val.is_finite() {
            out.push((frame, val, interp));
        }
        pos += step;
    }
    out.sort_by_key(|(f, _, _)| *f);
    out
}

/// Decode Resolve's compact `param.f10` 2D point keyframe array (`(flags & 0x003C) == 0x0034`,
/// 24 B/entry linear or 72 B/entry with Bezier handles `0x0035`, used by Filter 4 Param 48
/// `AnchorPoint` and Filter 118 Param 60). Returns `(source_frame, x, y, interpolation)` tuples sorted by frame.
fn decode_resolve_f10_point(raw: &[u8]) -> Vec<(i64, f64, f64, KeyframeInterpolation)> {
    if raw.len() < 4 + 24 {
        return Vec::new();
    }
    let body = &raw[4..];
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 24 <= body.len() {
        let frame = i32::from_le_bytes(body[pos..pos + 4].try_into().unwrap()) as i64;
        let flags = u16::from_le_bytes(body[pos + 6..pos + 8].try_into().unwrap());
        if (flags & 0x003C) != 0x0034 {
            break;
        }
        let step = 24 + resolve_f10_extra_bytes(flags);
        if pos + step > body.len() {
            break;
        }
        let x = f64::from_le_bytes(body[pos + 8..pos + 16].try_into().unwrap());
        let y = f64::from_le_bytes(body[pos + 16..pos + 24].try_into().unwrap());
        let interp = if (flags & 0x0001) != 0 {
            KeyframeInterpolation::Bezier
        } else {
            KeyframeInterpolation::Linear
        };
        if x.is_finite() && y.is_finite() {
            out.push((frame, x, y, interp));
        }
        pos += step;
    }
    out.sort_by_key(|(f, _, _, _)| *f);
    out
}

/// Parse Resolve's `<In>` field (`whole` or `whole|<f64_le_hex>`) preserving sub-frame precision.
fn parse_resolve_in_frames_f64(raw: &str) -> Option<f64> {
    let mut parts = raw.trim().split('|');
    let whole = parts.next()?.trim().parse::<i64>().ok()? as f64;
    let frac = parts
        .next()
        .and_then(|hex| hex_decode(hex.trim()).ok())
        .and_then(|bytes| {
            let arr: [u8; 8] = bytes.try_into().ok()?;
            let v = f64::from_le_bytes(arr);
            if v.is_finite() && (0.0..=1.0).contains(&v) {
                Some(v)
            } else {
                None
            }
        })
        .unwrap_or(0.0);
    Some(whole + frac)
}

fn eval_scalar_curve_at(pts: &[(i64, f64, KeyframeInterpolation)], frame: i64) -> f64 {
    if pts.is_empty() {
        return 0.0;
    }
    if frame <= pts[0].0 {
        return pts[0].1;
    }
    let last = pts[pts.len() - 1];
    if frame >= last.0 {
        return last.1;
    }
    for w in pts.windows(2) {
        let (f0, v0, _) = w[0];
        let (f1, v1, _) = w[1];
        if frame >= f0 && frame <= f1 {
            if f1 == f0 {
                return v1;
            }
            let alpha = (frame - f0) as f64 / (f1 - f0) as f64;
            return v0 + (v1 - v0) * alpha;
        }
    }
    last.1
}

fn eval_point_curve_at(pts: &[(i64, f64, f64, KeyframeInterpolation)], frame: i64) -> (f64, f64) {
    if pts.is_empty() {
        return (0.0, 0.0);
    }
    if frame <= pts[0].0 {
        return (pts[0].1, pts[0].2);
    }
    let last = pts[pts.len() - 1];
    if frame >= last.0 {
        return (last.1, last.2);
    }
    for w in pts.windows(2) {
        let (f0, x0, y0, _) = w[0];
        let (f1, x1, y1, _) = w[1];
        if frame >= f0 && frame <= f1 {
            if f1 == f0 {
                return (x1, y1);
            }
            let alpha = (frame - f0) as f64 / (f1 - f0) as f64;
            return (x0 + (x1 - x0) * alpha, y0 + (y1 - y0) * alpha);
        }
    }
    (last.1, last.2)
}

/// Trim a source-frame scalar keyframe curve into clip-local seconds `[0.0, dur / fps]`,
/// linearly interpolating boundary values when keyframes lie outside `[in_frame, in_frame + dur]`.
fn trim_scalar_curve_to_clip(
    pts: &[(i64, f64, KeyframeInterpolation)],
    in_frame: i64,
    dur_frames: i64,
    fps: f64,
) -> Vec<ScalarKeyframe> {
    if pts.is_empty() {
        return Vec::new();
    }
    let out_frame = in_frame.saturating_add(dur_frames.max(1));
    let mut clipped: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let has_before = pts.first().is_some_and(|(f, _, _)| *f < in_frame);
    let has_after = pts.last().is_some_and(|(f, _, _)| *f > out_frame);

    if has_before && !pts.iter().any(|(f, _, _)| *f == in_frame) {
        clipped.push((
            in_frame,
            eval_scalar_curve_at(pts, in_frame),
            KeyframeInterpolation::Linear,
        ));
    }
    for &(f, v, interp) in pts {
        if f >= in_frame && f <= out_frame {
            clipped.push((f, v, interp));
        }
    }
    if has_after && !pts.iter().any(|(f, _, _)| *f == out_frame) {
        clipped.push((
            out_frame,
            eval_scalar_curve_at(pts, out_frame),
            KeyframeInterpolation::Linear,
        ));
    }
    if clipped.is_empty() {
        clipped.push((
            in_frame,
            eval_scalar_curve_at(pts, in_frame),
            KeyframeInterpolation::Linear,
        ));
    }
    clipped.sort_by_key(|(f, _, _)| *f);
    clipped.dedup_by_key(|(f, _, _)| *f);
    clipped
        .into_iter()
        .map(|(f, v, interpolation)| ScalarKeyframe {
            time_sec: (f.saturating_sub(in_frame) as f64 / fps.max(1.0)).max(0.0),
            value: v,
            interpolation,
        })
        .collect()
}

/// Trim a source-frame 2D point keyframe curve into clip-local seconds `[0.0, dur / fps]`.
fn trim_point_curve_to_clip(
    pts: &[(i64, f64, f64, KeyframeInterpolation)],
    in_frame: i64,
    dur_frames: i64,
    fps: f64,
) -> Vec<PointKeyframe> {
    if pts.is_empty() {
        return Vec::new();
    }
    let out_frame = in_frame.saturating_add(dur_frames.max(1));
    let mut clipped: Vec<(i64, f64, f64, KeyframeInterpolation)> = Vec::new();
    let has_before = pts.first().is_some_and(|(f, _, _, _)| *f < in_frame);
    let has_after = pts.last().is_some_and(|(f, _, _, _)| *f > out_frame);

    if has_before && !pts.iter().any(|(f, _, _, _)| *f == in_frame) {
        let (x, y) = eval_point_curve_at(pts, in_frame);
        clipped.push((in_frame, x, y, KeyframeInterpolation::Linear));
    }
    for &(f, x, y, interp) in pts {
        if f >= in_frame && f <= out_frame {
            clipped.push((f, x, y, interp));
        }
    }
    if has_after && !pts.iter().any(|(f, _, _, _)| *f == out_frame) {
        let (x, y) = eval_point_curve_at(pts, out_frame);
        clipped.push((out_frame, x, y, KeyframeInterpolation::Linear));
    }
    if clipped.is_empty() {
        let (x, y) = eval_point_curve_at(pts, in_frame);
        clipped.push((in_frame, x, y, KeyframeInterpolation::Linear));
    }
    clipped.sort_by_key(|(f, _, _, _)| *f);
    clipped.dedup_by_key(|(f, _, _, _)| *f);
    clipped
        .into_iter()
        .map(|(f, x, y, interpolation)| PointKeyframe {
            time_sec: (f.saturating_sub(in_frame) as f64 / fps.max(1.0)).max(0.0),
            x,
            y,
            interpolation,
        })
        .collect()
}

/// Merge two independent source-frame scalar curves (`x` and `y`) onto the sorted union of
/// their timestamps (linearly interpolating the missing axis), then trim to clip-local seconds.
fn merge_xy_curves_to_clip(
    xs: &[(i64, f64, KeyframeInterpolation)],
    ys: &[(i64, f64, KeyframeInterpolation)],
    static_x: f64,
    static_y: f64,
    in_frame: i64,
    dur_frames: i64,
    fps: f64,
) -> Vec<PointKeyframe> {
    let mut frames: Vec<i64> = xs
        .iter()
        .map(|(f, _, _)| *f)
        .chain(ys.iter().map(|(f, _, _)| *f))
        .collect();
    frames.sort_unstable();
    frames.dedup();
    if frames.is_empty() {
        return Vec::new();
    }
    let combined: Vec<(i64, f64, f64, KeyframeInterpolation)> = frames
        .into_iter()
        .map(|f| {
            let x = if xs.is_empty() {
                static_x
            } else {
                eval_scalar_curve_at(xs, f)
            };
            let y = if ys.is_empty() {
                static_y
            } else {
                eval_scalar_curve_at(ys, f)
            };
            let xi = xs.iter().find(|(xf, _, _)| *xf == f).map(|(_, _, i)| *i);
            let yi = ys.iter().find(|(yf, _, _)| *yf == f).map(|(_, _, i)| *i);
            let interp = match (xi, yi) {
                (Some(KeyframeInterpolation::Bezier), _)
                | (_, Some(KeyframeInterpolation::Bezier)) => KeyframeInterpolation::Bezier,
                (Some(KeyframeInterpolation::Hold), _)
                | (_, Some(KeyframeInterpolation::Hold)) => KeyframeInterpolation::Hold,
                _ => KeyframeInterpolation::Linear,
            };
            (f, x, y, interp)
        })
        .collect();
    trim_point_curve_to_clip(&combined, in_frame, dur_frames, fps)
}

/// Decode Resolve `<EffectFiltersBA>` (`0x80` or `0x81` zstd) including static `f3` parameters,
/// compact `f10` keyframe curves (ZoomX/Y, Pan, Tilt, Rotation, AnchorPoint, Opacity, AudioVolume),
/// and native fade handles (Filter 72 Video FadeIn/FadeOut, Filter 124 Audio FadeIn/FadeOut).
fn decode_effect_filters(
    hex: &str,
    in_frame: i64,
    dur_frames: i64,
    seq_fps: Rational,
) -> DecodedResolveEffects {
    let mut out = DecodedResolveEffects::default();
    let fps = seq_fps.as_f64().max(1.0);

    let Ok(raw) = decode_wrapper_hex(hex) else {
        return out;
    };
    let Ok(outer) = decode_protobuf(&raw) else {
        return out;
    };

    let mut zoom_x: Option<f64> = None;
    let mut zoom_y: Option<f64> = None;
    let mut zoom_x_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut zoom_y_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut pan_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut tilt_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut pitch_semitones_int: Option<f64> = None;
    let mut pitch_cents_int: Option<f64> = None;
    let mut dz_center_kfs: Vec<(i64, f64, f64, KeyframeInterpolation)> = Vec::new();
    let mut dz_size_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut clip_eq_params: Vec<EffectParameter> = Vec::new();

    for f in outer {
        if f.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(filter_bytes) = f.value else {
            continue;
        };
        let Ok(filter_fields) = decode_protobuf(&filter_bytes) else {
            continue;
        };
        let filter_id = filter_fields
            .iter()
            .find_map(|ff| match (ff.number, &ff.value) {
                (1, ProtoValue::Varint(v)) => Some(*v),
                _ => None,
            });
        let Some(filter_id) = filter_id else {
            continue;
        };

        // Filter 126: Fairlight 6-Band Clip Equalizer (one filter message per band:
        // Param 105 = band slot 0/2/4/6/8/10 -> Band 1..6, Param 102 = freq Hz,
        // Param 104 = gain, Param 103 = Q factor; all k.f1 varints).
        if filter_id == 126 {
            let mut band_slot: Option<i64> = None;
            let mut freq_hz: Option<i64> = None;
            let mut gain_raw: Option<i64> = None;
            let mut q_raw: Option<i64> = None;
            for ff in &filter_fields {
                if ff.number != 9 {
                    continue;
                }
                let ProtoValue::Bytes(pbytes) = &ff.value else {
                    continue;
                };
                let Ok(pfields) = decode_protobuf(pbytes) else {
                    continue;
                };
                let pid = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                    (1, ProtoValue::Varint(v)) => Some(*v),
                    _ => None,
                });
                let curve_bytes = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                    (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                    _ => None,
                });
                let (Some(pid), Some(cb)) = (pid, curve_bytes) else {
                    continue;
                };
                let Ok(cfields) = decode_protobuf(cb) else {
                    continue;
                };
                let iv = cfields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kb) = &cf.value else {
                        return None;
                    };
                    let ksub = decode_protobuf(kb).ok()?;
                    ksub.iter().find_map(|k| match (k.number, &k.value) {
                        (1, ProtoValue::Varint(v)) => Some(*v as i64),
                        _ => None,
                    })
                });
                if let Some(v) = iv {
                    match pid {
                        105 => band_slot = Some(v),
                        102 => freq_hz = Some(v),
                        104 => gain_raw = Some(v),
                        103 => q_raw = Some(v),
                        _ => {}
                    }
                }
            }
            if freq_hz.is_some() || gain_raw.is_some() || q_raw.is_some() {
                let band_num = band_slot.map(|s| (s / 2) + 1).unwrap_or(1);
                if let Some(hz) = freq_hz {
                    clip_eq_params.push(EffectParameter {
                        id: format!("band{band_num}_freq"),
                        name: format!("Band {band_num} Freq"),
                        value: format!("{hz} Hz"),
                        is_animated: false,
                    });
                }
                if let Some(g) = gain_raw {
                    clip_eq_params.push(EffectParameter {
                        id: format!("band{band_num}_gain"),
                        name: format!("Band {band_num} Gain"),
                        value: g.to_string(),
                        is_animated: false,
                    });
                }
                if let Some(q) = q_raw {
                    clip_eq_params.push(EffectParameter {
                        id: format!("band{band_num}_q"),
                        name: format!("Band {band_num} Q"),
                        value: q.to_string(),
                        is_animated: false,
                    });
                }
            }
            continue;
        }

        for ff in &filter_fields {
            if ff.number != 9 {
                continue;
            }
            let ProtoValue::Bytes(param_bytes) = &ff.value else {
                continue;
            };
            if param_bytes.is_empty() {
                continue;
            }
            let Ok(pfields) = decode_protobuf(param_bytes) else {
                continue;
            };
            let pid = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                (1, ProtoValue::Varint(v)) => Some(*v),
                _ => None,
            });
            let Some(pid) = pid else {
                continue;
            };

            // 1. Compact multi-keyframe array (`param.f10`, verified live on Resolve 21.2)
            if let Some(f10_bytes) = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                (10, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            }) {
                if filter_id == 4 && pid == 48 {
                    // Filter 4 Param 48: 2D AnchorPoint (x right, y up -> IR anchor_y is +down)
                    let pts: Vec<(i64, f64, f64, KeyframeInterpolation)> =
                        decode_resolve_f10_point(f10_bytes)
                            .into_iter()
                            .map(|(fr, x, y, interp)| (fr, x, -y, interp))
                            .collect();
                    let trimmed = trim_point_curve_to_clip(&pts, in_frame, dur_frames, fps);
                    if let Some(first) = trimmed.first() {
                        out.motion.anchor_x = first.x;
                        out.motion.anchor_y = first.y;
                    }
                    if trimmed.len() > 1 {
                        out.motion.anchor_keyframes = trimmed;
                        out.motion.has_keyframes = true;
                    }
                    continue;
                }
                if filter_id == 118 && pid == 60 {
                    let pts = decode_resolve_f10_point(f10_bytes);
                    if !pts.is_empty() {
                        dz_center_kfs = pts;
                    }
                    continue;
                }
                let pts = decode_resolve_f10_scalar(f10_bytes);
                if !pts.is_empty() {
                    match (filter_id, pid) {
                        (118, 61) => {
                            dz_size_kfs = pts;
                        }
                        (4, 42) => {
                            zoom_x = Some(eval_scalar_curve_at(&pts, in_frame));
                            zoom_x_kfs = pts;
                        }
                        (4, 43) => {
                            zoom_y = Some(eval_scalar_curve_at(&pts, in_frame));
                            zoom_y_kfs = pts;
                        }
                        (4, 40) => {
                            out.motion.position_x = eval_scalar_curve_at(&pts, in_frame);
                            pan_kfs = pts;
                        }
                        (4, 41) => {
                            out.motion.position_y = eval_scalar_curve_at(&pts, in_frame);
                            tilt_kfs = pts;
                        }
                        (4, 47) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, -v, interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.rotation = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.rotation_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (2, 1) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, v.clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.opacity = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.opacity_keyframes = trimmed;
                            }
                        }
                        (124, 95) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| {
                                    (fr, v.clamp(nle_core::AUDIO_SILENCE_DB, 24.0), interp)
                                })
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.volume_db = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.volume_keyframes = trimmed;
                            }
                        }
                        (144, 96) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, v.clamp(-100.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.pan = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.pan_keyframes = trimmed;
                            }
                        }
                        (134, 140) => {
                            out.pitch_semitones =
                                eval_scalar_curve_at(&pts, in_frame).clamp(-24.0, 24.0);
                        }
                        (6, 54) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_left = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_left_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 55) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_right = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_right_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 56) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_top = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_top_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 57) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_bottom = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_bottom_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 58) => {
                            out.motion.crop_softness = eval_scalar_curve_at(&pts, in_frame);
                        }
                        (4, 45) => {
                            out.motion.pitch = eval_scalar_curve_at(&pts, in_frame);
                        }
                        (4, 46) => {
                            out.motion.yaw = eval_scalar_curve_at(&pts, in_frame);
                        }
                        _ => {}
                    }
                    continue;
                }
            }

            // Edit-page OpenFX filter (Filter 50, Param 109)
            if filter_id == 50 && pid == 109 {
                if let Some(ofx_fx) = decode_edit_page_ofx_param(&pfields) {
                    out.edit_ofx_effects.push(ofx_fx);
                }
                continue;
            }

            // 2. Static protobuf curve (`param.f3`)
            let curve_bytes = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            });
            let Some(curve_bytes) = curve_bytes else {
                continue;
            };
            let Ok(curve_fields) = decode_protobuf(curve_bytes) else {
                continue;
            };

            // Solid Color Generator Qt QColor payload (Filter 10, Param 6, c.f1.k.f6)
            if filter_id == 10 && pid == 6 {
                let qcolor_blob = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (6, ProtoValue::Bytes(b)) => Some(b.clone()),
                        _ => None,
                    })
                });
                if let Some(blob) = qcolor_blob
                    && let Some(sc) = decode_solid_color_qcolor(&blob)
                {
                    out.solid_color = Some(sc);
                }
                continue;
            }

            // Basic Title (`Rich`) binary text/style payload (Filter 48, Param 15, c.f1.k.f8)
            if filter_id == 48 && pid == 15 {
                let rich_blob = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (8, ProtoValue::Bytes(b)) => Some(b.clone()),
                        _ => None,
                    })
                });
                if let Some(blob) = rich_blob
                    && let Some(title) = decode_rich_title_blob(&blob)
                {
                    out.rich_title = Some(title);
                }
                continue;
            }
            let kf_count = curve_fields.iter().filter(|cf| cf.number == 1).count();
            if kf_count > 1 && filter_id == 4 {
                out.motion.has_keyframes = true;
            }

            // Handle enum-valued parameters:
            // - Filter 2 param 0: CompositeMode (Blend Mode)
            // - Filter 44 param 91: RetimeProcess
            // - Filter 44 param 92: Scaling (0=Project, 1=Crop, 2=Fit, 3=Fill, 4=Stretch)
            if (filter_id == 2 && pid == 0) || (filter_id == 44 && (pid == 91 || pid == 92)) {
                let first_enum = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (4, ProtoValue::Varint(v)) => Some(*v),
                        _ => None,
                    })
                });
                if let Some(ev) = first_enum {
                    if filter_id == 2 && pid == 0 {
                        if let Some(bm) = BlendMode::from_resolve_code(ev) {
                            out.blend_mode = bm;
                        }
                    } else if pid == 92 {
                        out.scaling_mode = Some(ev);
                    } else {
                        out.retime_interpolation = match ev {
                            1 => RetimeInterpolation::FrameSampling,
                            2 => RetimeInterpolation::FrameBlending,
                            3 => RetimeInterpolation::OpticalFlow,
                            _ => RetimeInterpolation::Default,
                        };
                    }
                }
                continue;
            }

            // Handle Audio Fade Curve Bezier handles (Filter 124 Params 99/100, 2x f64be in k.f7)
            if filter_id == 124 && (pid == 99 || pid == 100) {
                let first_handle = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (7, ProtoValue::Bytes(b)) if b.len() >= 16 => {
                            let x = f64::from_be_bytes(b[0..8].try_into().ok()?);
                            let y = f64::from_be_bytes(b[8..16].try_into().ok()?);
                            if x.is_finite() && y.is_finite() {
                                Some([x, y])
                            } else {
                                None
                            }
                        }
                        _ => None,
                    })
                });
                if let Some(handle) = first_handle {
                    if pid == 99 {
                        out.audio_fade_in_curve = Some(handle);
                    } else {
                        out.audio_fade_out_curve = Some(handle);
                    }
                }
                continue;
            }

            // Handle static 2D AnchorPoint (Filter 4 param 48, QPointF stored as two big-endian f64s in k.f7)
            if filter_id == 4 && pid == 48 {
                let first_pt = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (7, ProtoValue::Bytes(b)) if b.len() >= 16 => {
                            let x = f64::from_be_bytes(b[0..8].try_into().ok()?);
                            let y = f64::from_be_bytes(b[8..16].try_into().ok()?);
                            if x.is_finite() && y.is_finite() {
                                Some((x, -y))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    })
                });
                if let Some((ax, ay)) = first_pt {
                    out.motion.anchor_x = ax;
                    out.motion.anchor_y = ay;
                }
                continue;
            }

            // Handle bool-valued parameters:
            // - Filter 4 param 50: FlipX
            // - Filter 4 param 51: FlipY
            if filter_id == 4 && (pid == 50 || pid == 51) {
                let first_bool = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (5, ProtoValue::Varint(v)) | (4, ProtoValue::Varint(v)) => Some(*v != 0),
                        (2, ProtoValue::Fixed64(arr)) => Some(f64::from_le_bytes(*arr).abs() > 0.5),
                        _ => None,
                    })
                });
                if let Some(flag) = first_bool {
                    if pid == 50 {
                        out.motion.flip_h = flag;
                    } else {
                        out.motion.flip_v = flag;
                    }
                }
                continue;
            }

            // Handle Filter 134: Audio Pitch (Param 140 = integer semitones, Param 141 = integer cents).
            // Native Resolve 21.2 stores both as signed two's-complement varint in `k.f1`, while
            // older generated files may store `k.f2` f64le on Param 140.
            if filter_id == 134 && (pid == 140 || pid == 141) {
                let first_pitch = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (1, ProtoValue::Varint(v)) => Some((*v as i64) as f64),
                        (2, ProtoValue::Fixed64(arr)) => {
                            let val = f64::from_le_bytes(*arr);
                            val.is_finite().then_some(val)
                        }
                        _ => None,
                    })
                });
                if let Some(val) = first_pitch {
                    if pid == 140 {
                        pitch_semitones_int = Some(val);
                    } else {
                        pitch_cents_int = Some(val);
                    }
                }
                continue;
            }

            let first_val = curve_fields.iter().find_map(|cf| {
                if cf.number != 1 {
                    return None;
                }
                let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                    return None;
                };
                let kf_sub = decode_protobuf(kf_bytes).ok()?;
                kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                    (2, ProtoValue::Fixed64(arr)) => Some(f64::from_le_bytes(*arr)),
                    _ => None,
                })
            });
            let Some(val) = first_val.filter(|v| v.is_finite()) else {
                continue;
            };
            match (filter_id, pid) {
                (4, 42) => zoom_x = Some(val),
                (4, 43) => zoom_y = Some(val),
                (4, 40) => out.motion.position_x = val,
                (4, 41) => out.motion.position_y = val,
                (4, 45) => out.motion.pitch = val,
                (4, 46) => out.motion.yaw = val,
                (4, 47) => out.motion.rotation = -val,
                (6, 54) => out.motion.crop_left = val * 100.0,
                (6, 55) => out.motion.crop_right = val * 100.0,
                (6, 56) => out.motion.crop_top = val * 100.0,
                (6, 57) => out.motion.crop_bottom = val * 100.0,
                (6, 58) => out.motion.crop_softness = val,
                (2, 1) => out.opacity = val.clamp(0.0, 100.0),
                // Filter 72: Video Fade Handles (frames)
                (72, 137) => out.video_fade_in_frames = val.round().max(0.0) as i64,
                (72, 138) => out.video_fade_out_frames = val.round().max(0.0) as i64,
                // Filter 124: Audio Volume (dB) & Audio Fade Handles (frames)
                (124, 95) => out.volume_db = val.clamp(nle_core::AUDIO_SILENCE_DB, 24.0),
                (124, 97) => out.audio_fade_in_frames = val.round().max(0.0) as i64,
                (124, 98) => out.audio_fade_out_frames = val.round().max(0.0) as i64,
                // Filter 144: Audio Pan (-100..=100)
                (144, 96) => out.pan = val.clamp(-100.0, 100.0),
                _ => {}
            }
        }
    }

    if pitch_semitones_int.is_some() || pitch_cents_int.is_some() {
        let total = pitch_semitones_int.unwrap_or(0.0) + pitch_cents_int.unwrap_or(0.0) / 100.0;
        out.pitch_semitones = total.clamp(-24.0, 24.0);
    }

    if !clip_eq_params.is_empty() {
        out.edit_ofx_effects.push(EffectInstance {
            id: "resolve-clip-eq".to_string(),
            match_name: "resolve.fairlight.clip_eq".to_string(),
            display_name: "Clip Equalizer".to_string(),
            category: EffectCategory::Audio,
            media_kind: TrackKind::Audio,
            enabled: true,
            is_intrinsic: false,
            is_animated: false,
            parameters: clip_eq_params,
            masks: Vec::new(),
        });
    }

    // Finalize ZoomX / ZoomY static & animated scale curves (handle ZoomY-only overrides when ZoomX is default 1.0)
    if zoom_x.is_some() || zoom_y.is_some() {
        let zx = zoom_x.unwrap_or(1.0);
        out.motion.scale = zx * 100.0;
        if let Some(zy) = zoom_y
            && (zx - zy).abs() > 1e-4
        {
            out.motion.scale_y = Some(zy * 100.0);
        }
    }
    if !zoom_x_kfs.is_empty() || !zoom_y_kfs.is_empty() {
        let zx_pct: Vec<(i64, f64, KeyframeInterpolation)> = zoom_x_kfs
            .iter()
            .map(|&(f, v, interp)| (f, v * 100.0, interp))
            .collect();
        let zy_pct: Vec<(i64, f64, KeyframeInterpolation)> = zoom_y_kfs
            .iter()
            .map(|&(f, v, interp)| (f, v * 100.0, interp))
            .collect();
        let sx_trimmed = if !zx_pct.is_empty() {
            trim_scalar_curve_to_clip(&zx_pct, in_frame, dur_frames, fps)
        } else {
            Vec::new()
        };
        let sy_trimmed = if !zy_pct.is_empty() {
            trim_scalar_curve_to_clip(&zy_pct, in_frame, dur_frames, fps)
        } else {
            Vec::new()
        };
        if sx_trimmed.len() > 1 {
            out.motion.scale = sx_trimmed[0].value;
            out.motion.scale_keyframes = sx_trimmed;
            out.motion.has_keyframes = true;
        }
        let non_uniform = sy_trimmed.len() > 1
            && (out.motion.scale_keyframes.is_empty()
                || sy_trimmed.len() != out.motion.scale_keyframes.len()
                || sy_trimmed
                    .iter()
                    .zip(out.motion.scale_keyframes.iter())
                    .any(|(a, b)| {
                        (a.value - b.value).abs() > 1e-2 || (a.time_sec - b.time_sec).abs() > 1e-3
                    }));
        if non_uniform {
            out.motion.scale_y = Some(sy_trimmed[0].value);
            out.motion.scale_y_keyframes = sy_trimmed;
            out.motion.has_keyframes = true;
        } else if out.motion.scale_keyframes.len() > 1 && sy_trimmed.len() <= 1 {
            // Unlinked animated ZoomX with static/single-keyframe ZoomY: lock scale_y explicitly
            // so writers don't treat `scale_y: None` as uniform animated scale.
            let static_y = sy_trimmed
                .first()
                .map(|k| k.value)
                .unwrap_or_else(|| zoom_y.unwrap_or(1.0) * 100.0);
            if static_y.is_finite() {
                out.motion.scale_y = Some(static_y);
            }
        }
    }

    // Merge Pan (40) & Tilt (41) keyframe curves into canonical 2D position_keyframes
    if !pan_kfs.is_empty() || !tilt_kfs.is_empty() {
        let merged = merge_xy_curves_to_clip(
            &pan_kfs,
            &tilt_kfs,
            out.motion.position_x,
            out.motion.position_y,
            in_frame,
            dur_frames,
            fps,
        );
        if let Some(first) = merged.first() {
            out.motion.position_x = first.x;
            out.motion.position_y = first.y;
        }
        if merged.len() > 1 {
            out.motion.position_keyframes = merged;
            out.motion.has_keyframes = true;
        }
    }

    // Bake Resolve Dynamic Zoom (`Filter 118`, Param 60 center + Param 61 rect size) into
    // canonical Transform scale & position keyframes when the clip has no manual Transform curves.
    if dz_size_kfs.len() >= 2 && dur_frames > 0 && fps.is_finite() && fps > 0.0 {
        let s0 = dz_size_kfs[0].1;
        let s1 = dz_size_kfs[dz_size_kfs.len() - 1].1;
        if s0.is_finite() && s1.is_finite() && s0 > 0.01 && s1 > 0.01 {
            let dur_sec = dur_frames as f64 / fps;
            let scale0 = (100.0 / s0).clamp(1.0, 10000.0);
            let scale1 = (100.0 / s1).clamp(1.0, 10000.0);
            if zoom_x.is_none()
                && zoom_y.is_none()
                && out.motion.scale_keyframes.is_empty()
                && out.motion.scale_y_keyframes.is_empty()
            {
                if (scale0 - scale1).abs() > 1e-2 {
                    out.motion.scale = scale0;
                    out.motion.scale_keyframes = vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: scale0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: dur_sec,
                            value: scale1,
                            interpolation: Default::default(),
                        },
                    ];
                    out.motion.has_keyframes = true;
                } else if (scale0 - 100.0).abs() > 1e-2 {
                    out.motion.scale = scale0;
                }
            }
            if dz_center_kfs.len() >= 2
                && pan_kfs.is_empty()
                && tilt_kfs.is_empty()
                && out.motion.position_keyframes.is_empty()
                && out.motion.position_x.abs() <= 1e-6
                && out.motion.position_y.abs() <= 1e-6
            {
                let (_, rx0, ry0, _) = dz_center_kfs[0];
                let (_, rx1, ry1, _) = dz_center_kfs[dz_center_kfs.len() - 1];
                let px0 = -rx0 / s0;
                let py0 = -ry0 / s0;
                let px1 = -rx1 / s1;
                let py1 = -ry1 / s1;
                if px0.is_finite()
                    && py0.is_finite()
                    && px1.is_finite()
                    && py1.is_finite()
                    && (px0.abs() > 1e-4
                        || py0.abs() > 1e-4
                        || px1.abs() > 1e-4
                        || py1.abs() > 1e-4)
                {
                    out.motion.position_x = px0;
                    out.motion.position_y = py0;
                    out.motion.position_keyframes = vec![
                        PointKeyframe {
                            time_sec: 0.0,
                            x: px0,
                            y: py0,
                            interpolation: Default::default(),
                        },
                        PointKeyframe {
                            time_sec: dur_sec,
                            x: px1,
                            y: py1,
                            interpolation: Default::default(),
                        },
                    ];
                    out.motion.has_keyframes = true;
                }
            }
        }
    }

    out
}

fn is_still_image_path(path: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::{ProtoField, encode_protobuf, encode_wrapper_hex};

    #[test]
    fn decodes_static_anchor_point_filter4_param48_qpointf() {
        // Resolve 21.2 stores static AnchorPoint (Filter 4, Param 48) as p.f3 -> c.f1 -> k.f7
        // containing 16 bytes of two big-endian f64 values (QPointF: x right, y up).
        let mut qpoint = Vec::with_capacity(16);
        qpoint.extend_from_slice(&(-0.014583333333333332_f64).to_be_bytes());
        qpoint.extend_from_slice(&0.025_f64.to_be_bytes());

        let kf = encode_protobuf(&[ProtoField::bytes(7, qpoint)]);
        let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
        let param = encode_protobuf(&[ProtoField::varint(1, 48), ProtoField::bytes(3, curve)]);
        let filter = encode_protobuf(&[ProtoField::varint(1, 4), ProtoField::bytes(9, param)]);
        let outer = encode_protobuf(&[ProtoField::bytes(1, filter)]);
        let hex = encode_wrapper_hex(&outer);

        let parsed = decode_effect_filters(&hex, 0, 100, Rational::FPS_50);
        assert!((parsed.motion.anchor_x - (-0.014583333333333332)).abs() < 1e-12);
        assert!((parsed.motion.anchor_y - (-0.025)).abs() < 1e-12);
    }

    #[test]
    fn decodes_f10_bezier_ai_reframe_and_audio_tension_keyframes() {
        // Build Filter 4 Param 40 (Pan) with `flags = 0x000D` (64 B/entry = 16 B scalar + 48 B Bezier handles)
        let mut pan_body = Vec::new();
        for &(frame, val) in &[(0i32, -0.25f64), (50i32, 0.125f64), (100i32, 0.30f64)] {
            pan_body.extend_from_slice(&frame.to_le_bytes());
            pan_body.extend_from_slice(&0u16.to_le_bytes());
            pan_body.extend_from_slice(&0x000Du16.to_le_bytes());
            pan_body.extend_from_slice(&val.to_le_bytes());
            pan_body.extend_from_slice(&[0u8; 48]); // 6 × f64le Bezier handles
        }
        let mut pan_f10 = (-(pan_body.len() as i32) as u32).to_be_bytes().to_vec();
        pan_f10.extend_from_slice(&pan_body);

        // Build Filter 4 Param 48 (Anchor) with `flags = 0x0035` (72 B/entry = 24 B point + 48 B Bezier handles)
        let mut anc_body = Vec::new();
        for &(frame, x, y) in &[(0i32, 0.1f64, 0.2f64), (100i32, -0.15f64, 0.05f64)] {
            anc_body.extend_from_slice(&frame.to_le_bytes());
            anc_body.extend_from_slice(&0u16.to_le_bytes());
            anc_body.extend_from_slice(&0x0035u16.to_le_bytes());
            anc_body.extend_from_slice(&x.to_le_bytes());
            anc_body.extend_from_slice(&y.to_le_bytes());
            anc_body.extend_from_slice(&[0u8; 48]);
        }
        let mut anc_f10 = (-(anc_body.len() as i32) as u32).to_be_bytes().to_vec();
        anc_f10.extend_from_slice(&anc_body);

        // Build Filter 124 Param 95 (Audio Volume) with `flags = 0x020C` (24 B/entry = 16 B scalar + 8 B tension)
        let mut vol_body = Vec::new();
        for &(frame, db) in &[(10i32, -3.5f64), (80i32, -12.0f64)] {
            vol_body.extend_from_slice(&frame.to_le_bytes());
            vol_body.extend_from_slice(&0u16.to_le_bytes());
            vol_body.extend_from_slice(&0x020Cu16.to_le_bytes());
            vol_body.extend_from_slice(&db.to_le_bytes());
            vol_body.extend_from_slice(&0.333333_f64.to_le_bytes());
        }
        let mut vol_f10 = (-(vol_body.len() as i32) as u32).to_be_bytes().to_vec();
        vol_f10.extend_from_slice(&vol_body);

        let pan_param = encode_protobuf(&[ProtoField::varint(1, 40), ProtoField::bytes(10, pan_f10)]);
        let anc_param = encode_protobuf(&[ProtoField::varint(1, 48), ProtoField::bytes(10, anc_f10)]);
        let f4 = encode_protobuf(&[
            ProtoField::varint(1, 4),
            ProtoField::bytes(9, pan_param),
            ProtoField::bytes(9, anc_param),
        ]);
        let vol_param = encode_protobuf(&[ProtoField::varint(1, 95), ProtoField::bytes(10, vol_f10)]);
        let f124 = encode_protobuf(&[ProtoField::varint(1, 124), ProtoField::bytes(9, vol_param)]);
        let outer = encode_protobuf(&[ProtoField::bytes(1, f4), ProtoField::bytes(1, f124)]);
        let hex = encode_wrapper_hex(&outer);

        let parsed = decode_effect_filters(&hex, 0, 100, Rational::FPS_25);
        assert_eq!(parsed.motion.position_keyframes.len(), 3);
        assert!((parsed.motion.position_keyframes[0].x - (-0.25)).abs() < 1e-6);
        assert!((parsed.motion.position_keyframes[1].x - 0.125).abs() < 1e-6);
        assert!((parsed.motion.position_keyframes[2].x - 0.30).abs() < 1e-6);
        assert_eq!(parsed.motion.anchor_keyframes.len(), 2);
        assert!((parsed.motion.anchor_keyframes[0].x - 0.1).abs() < 1e-6);
        assert!((parsed.motion.anchor_keyframes[0].y - (-0.2)).abs() < 1e-6);
        assert_eq!(parsed.volume_keyframes.len(), 2);
        assert!((parsed.volume_keyframes[0].value - (-3.5)).abs() < 1e-6);
        assert!((parsed.volume_keyframes[1].value - (-12.0)).abs() < 1e-6);
    }

    fn encode_test_f10_scalar(pts: &[(i32, f64)]) -> Vec<u8> {
        let mut body = Vec::new();
        for &(frame, val) in pts {
            body.extend_from_slice(&frame.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(&0x000Cu16.to_le_bytes());
            body.extend_from_slice(&val.to_le_bytes());
        }
        let mut out = (-(body.len() as i32) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&body);
        out
    }

    fn encode_test_f10_point(pts: &[(i32, f64, f64)]) -> Vec<u8> {
        let mut body = Vec::new();
        for &(frame, x, y) in pts {
            body.extend_from_slice(&frame.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(&0x0034u16.to_le_bytes());
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
        }
        let mut out = (-(body.len() as i32) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&body);
        out
    }

    fn encode_test_static_f64_param(pid: u64, val: f64) -> Vec<u8> {
        let kf = encode_protobuf(&[ProtoField {
            number: 2,
            value: ProtoValue::Fixed64(val.to_le_bytes()),
        }]);
        let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
        encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
    }

    #[test]
    fn dynamic_zoom_does_not_clobber_manual_filter4_transform() {
        // Filter 118 (Dynamic Zoom): size 1.0 -> 0.5 (100% -> 200%), center (0,0) -> (0.2, 0.1)
        let dz_center = encode_protobuf(&[
            ProtoField::varint(1, 60),
            ProtoField::bytes(10, encode_test_f10_point(&[(0, 0.0, 0.0), (100, 0.2, 0.1)])),
        ]);
        let dz_size = encode_protobuf(&[
            ProtoField::varint(1, 61),
            ProtoField::bytes(10, encode_test_f10_scalar(&[(0, 1.0), (100, 0.5)])),
        ]);
        let f118 = encode_protobuf(&[
            ProtoField::varint(1, 118),
            ProtoField::bytes(9, dz_center),
            ProtoField::bytes(9, dz_size),
        ]);

        // Case A: Manual Filter 4 animated ZoomX & Pan
        let f4_anim = encode_protobuf(&[
            ProtoField::varint(1, 4),
            ProtoField::bytes(
                9,
                encode_protobuf(&[
                    ProtoField::varint(1, 42),
                    ProtoField::bytes(10, encode_test_f10_scalar(&[(0, 1.25), (100, 1.5)])),
                ]),
            ),
            ProtoField::bytes(
                9,
                encode_protobuf(&[
                    ProtoField::varint(1, 40),
                    ProtoField::bytes(10, encode_test_f10_scalar(&[(0, -0.1), (100, 0.1)])),
                ]),
            ),
        ]);
        let hex_anim = encode_wrapper_hex(&encode_protobuf(&[
            ProtoField::bytes(1, f4_anim),
            ProtoField::bytes(1, f118.clone()),
        ]));
        let parsed_anim = decode_effect_filters(&hex_anim, 0, 100, Rational::FPS_25);
        assert!((parsed_anim.motion.scale - 125.0).abs() < 1e-3);
        assert_eq!(parsed_anim.motion.scale_keyframes.len(), 2);
        assert!((parsed_anim.motion.scale_keyframes[1].value - 150.0).abs() < 1e-3);
        assert_eq!(parsed_anim.motion.position_keyframes.len(), 2);
        assert!((parsed_anim.motion.position_keyframes[0].x - (-0.1)).abs() < 1e-4);
        assert!((parsed_anim.motion.position_keyframes[1].x - 0.1).abs() < 1e-4);

        // Case B: Manual Filter 4 static ZoomX (1.4 -> 140%) & Pan (0.25)
        let f4_static = encode_protobuf(&[
            ProtoField::varint(1, 4),
            ProtoField::bytes(9, encode_test_static_f64_param(42, 1.4)),
            ProtoField::bytes(9, encode_test_static_f64_param(40, 0.25)),
        ]);
        let hex_static = encode_wrapper_hex(&encode_protobuf(&[
            ProtoField::bytes(1, f4_static),
            ProtoField::bytes(1, f118),
        ]));
        let parsed_static = decode_effect_filters(&hex_static, 0, 100, Rational::FPS_25);
        assert!((parsed_static.motion.scale - 140.0).abs() < 1e-3);
        assert!(parsed_static.motion.scale_keyframes.is_empty());
        assert!((parsed_static.motion.position_x - 0.25).abs() < 1e-4);
        assert!(parsed_static.motion.position_keyframes.is_empty());
    }

    #[test]
    fn dynamic_zoom_pan_only_constant_zoom_preserves_scale() {
        // Pan-only Dynamic Zoom at constant s0 == s1 == 0.5 (200% zoom)
        let dz_center = encode_protobuf(&[
            ProtoField::varint(1, 60),
            ProtoField::bytes(
                10,
                encode_test_f10_point(&[(0, -0.1, 0.0), (100, 0.1, 0.0)]),
            ),
        ]);
        let dz_size = encode_protobuf(&[
            ProtoField::varint(1, 61),
            ProtoField::bytes(10, encode_test_f10_scalar(&[(0, 0.5), (100, 0.5)])),
        ]);
        let f118 = encode_protobuf(&[
            ProtoField::varint(1, 118),
            ProtoField::bytes(9, dz_center),
            ProtoField::bytes(9, dz_size),
        ]);
        let hex = encode_wrapper_hex(&encode_protobuf(&[ProtoField::bytes(1, f118)]));

        let parsed = decode_effect_filters(&hex, 0, 100, Rational::FPS_25);
        assert!((parsed.motion.scale - 200.0).abs() < 1e-3);
        assert!(parsed.motion.scale_keyframes.is_empty());
        assert_eq!(parsed.motion.position_keyframes.len(), 2);
        assert!((parsed.motion.position_keyframes[0].x - 0.2).abs() < 1e-4);
        assert!((parsed.motion.position_keyframes[1].x - (-0.2)).abs() < 1e-4);
    }
}
