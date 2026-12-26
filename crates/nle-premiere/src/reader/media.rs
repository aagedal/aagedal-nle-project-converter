use super::sequences::parse_marker_owner;
use super::{SAFE_XML_OPTIONS, decode_color_profile_name, is_synthetic_media_node, resolve_node};
use crate::lumetri::{child_text, find_descendant, nested_text};
use crate::{
    parse_premiere_label_preset, unescape_premiere_prop_tag, unwrap_adobe_localized_label,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AlphaMode, CustomMetadataType, DataLevels, Marker, MarkerScope,
    MediaAsset, MediaKind, ProjectBin, Rational, frames_to_timecode,
};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub(super) fn extract_custom_metadata_schema(
    root: Node<'_, '_>,
) -> (BTreeMap<String, String>, BTreeMap<String, CustomMetadataType>) {
    let mut schema = BTreeMap::new();
    let mut types = BTreeMap::new();
    let Some(schema_node) = root
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "Project.Metadata.Schema")
    else {
        return (schema, types);
    };
    let Some(raw_xml) = schema_node.text().filter(|s| !s.trim().is_empty()) else {
        return (schema, types);
    };
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(raw_xml) else {
        return (schema, types);
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, SAFE_XML_OPTIONS) else {
        return (schema, types);
    };
    for prop in doc
        .root_element()
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("xmp_property"))
    {
        if let Some(name) = prop.attribute("name").filter(|s| !s.is_empty()) {
            let label = prop
                .attribute("label")
                .map(unwrap_adobe_localized_label)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| name.to_string());
            schema.insert(name.to_string(), label);
            if let Some(raw_ty) = prop.attribute("type").filter(|s| !s.is_empty()) {
                let ty = CustomMetadataType::from_premiere_type(raw_ty);
                if ty != CustomMetadataType::Text {
                    types.insert(name.to_string(), ty);
                }
            }
        }
    }
    (schema, types)
}

pub(super) fn is_ignored_premiere_ui_prop(tag: &str) -> bool {
    tag.starts_with("project.")
        || tag.starts_with("list.view.")
        || tag.starts_with("ProjectViewState.")
        || tag.starts_with("TL.")
        || tag.starts_with("MZ.")
        || tag.starts_with("AMM.")
        || tag.starts_with("Monitor.")
}

pub(super) fn map_premiere_column_prop_to_canonical(tag: &str) -> Option<&'static str> {
    match tag {
        "Column.PropertyText.Description" => Some("Description"),
        "Column.PropertyText.Comment" => Some("Comments"),
        "Column.PropertyText.LogNote" => Some("Log Note"),
        "Column.PropertyText.Scene" => Some("Scene"),
        "Column.PropertyText.Shot" => Some("Shot"),
        "Column.PropertyText.Take" => Some("Take"),
        "Column.PropertyText.Keywords" => Some("Keywords"),
        "Column.PropertyText.Client" => Some("Client"),
        "Column.PropertyText.TapeName" => Some("Tape Name"),
        "Column.PropertyText.Good" | "Column.PropertyBool.Good" => Some("Good Take"),
        "Column.PropertyBool.Hide" => Some("Hide"),
        "Column.PropertyText.CameraAngle" => Some("Angle"),
        "Column.PropertyText.CameraLabel" => Some("Camera #"),
        "Column.PropertyText.SoundRoll" => Some("Sound Roll"),
        "Column.PropertyText.FilmCameraRoll" => Some("Roll/Card"),
        "Column.PropertyText.Lut" => Some("LUT Used"),
        _ => None,
    }
}

pub(super) struct ExtractedNodeProps {
    pub(super) std_meta: BTreeMap<String, String>,
    pub(super) custom_meta: BTreeMap<String, String>,
    pub(super) label_name: Option<String>,
    pub(super) label_preset_index: Option<u8>,
}

pub(super) fn extract_node_properties_metadata(
    props_node: Node<'_, '_>,
    _custom_schema: &BTreeMap<String, String>,
) -> ExtractedNodeProps {
    let mut std_meta = BTreeMap::new();
    let mut custom_meta = BTreeMap::new();
    let mut label_name = None;
    let mut label_preset_index = None;
    for ch in props_node.children().filter(|n| n.is_element()) {
        let tag = ch.tag_name().name();
        if is_ignored_premiere_ui_prop(tag) {
            continue;
        }
        let val = ch.text().unwrap_or("").trim();
        if val.is_empty() {
            continue;
        }
        if tag == "Column.PropertyText.Label" {
            if !val.eq_ignore_ascii_case("BE.Prefs.LabelColors.Unknown") {
                label_name = Some(val.to_string());
                label_preset_index = parse_premiere_label_preset(val);
            }
            continue;
        }
        if let Some(canon) = map_premiere_column_prop_to_canonical(tag) {
            std_meta.insert(canon.to_string(), val.to_string());
        } else if let Some(rest) = tag
            .strip_prefix("Column.PropertyText.")
            .or_else(|| tag.strip_prefix("Column.PropertyBool."))
        {
            if !rest.is_empty() {
                std_meta.insert(rest.to_string(), val.to_string());
            }
        } else if !tag.starts_with("Column.") {
            let unescaped = unescape_premiere_prop_tag(tag);
            custom_meta.insert(unescaped, val.to_string());
        }
    }
    ExtractedNodeProps {
        std_meta,
        custom_meta,
        label_name,
        label_preset_index,
    }
}

#[derive(Default)]
pub(super) struct MetadataMaps {
    pub(super) std_meta: BTreeMap<String, String>,
    pub(super) custom_meta: BTreeMap<String, String>,
}

pub(super) struct ClipProjectItemInfo {
    pub(super) meta_by_id: HashMap<String, MetadataMaps>,
    pub(super) meta_by_path: HashMap<String, MetadataMaps>,
    pub(super) name_by_id: HashMap<String, String>,
    pub(super) name_by_path: HashMap<String, String>,
    pub(super) label_by_id: HashMap<String, (Option<String>, Option<u8>)>,
    pub(super) label_by_path: HashMap<String, (Option<String>, Option<u8>)>,
    pub(super) markers_by_id: HashMap<String, Vec<Marker>>,
    pub(super) markers_by_path: HashMap<String, Vec<Marker>>,
    pub(super) marks_by_id: HashMap<String, (Option<i64>, Option<i64>)>,
    pub(super) marks_by_path: HashMap<String, (Option<i64>, Option<i64>)>,
}

pub(super) fn insert_preferred_clip_name(
    map: &mut HashMap<String, String>,
    key: String,
    candidate: &str,
    file_name: &str,
) {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return;
    }
    match map.get(&key) {
        None => {
            map.insert(key, trimmed.to_string());
        }
        Some(existing) if existing == file_name && trimmed != file_name => {
            map.insert(key, trimmed.to_string());
        }
        _ => {}
    }
}

pub(super) fn extract_clip_project_item_metadata(
    root: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    custom_schema: &BTreeMap<String, String>,
    media_map: &mut BTreeMap<String, MediaAsset>,
) -> ClipProjectItemInfo {
    let mut meta_by_id: HashMap<String, MetadataMaps> = HashMap::new();
    let mut meta_by_path: HashMap<String, MetadataMaps> = HashMap::new();
    let mut name_by_id: HashMap<String, String> = HashMap::new();
    let mut name_by_path: HashMap<String, String> = HashMap::new();
    let mut label_by_id: HashMap<String, (Option<String>, Option<u8>)> = HashMap::new();
    let mut label_by_path: HashMap<String, (Option<String>, Option<u8>)> = HashMap::new();
    let mut markers_by_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut markers_by_path: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut marks_by_id: HashMap<String, (Option<i64>, Option<i64>)> = HashMap::new();
    let mut marks_by_path: HashMap<String, (Option<i64>, Option<i64>)> = HashMap::new();

    for cpi in root
        .children()
        .filter(|n| n.has_tag_name("ClipProjectItem"))
    {
        let project_item = cpi.children().find(|n| n.has_tag_name("ProjectItem"));
        let cpi_project_name = project_item
            .and_then(|pi| child_text(pi, "Name"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let extracted_props = project_item
            .and_then(|pi| pi.children().find(|n| n.has_tag_name("Node")))
            .and_then(|node| node.children().find(|n| n.has_tag_name("Properties")))
            .map(|props| extract_node_properties_metadata(props, custom_schema));
        let (mut std_meta, custom_meta, cpi_label_name, cpi_label_preset) = match extracted_props {
            Some(ep) => (
                ep.std_meta,
                ep.custom_meta,
                ep.label_name,
                ep.label_preset_index,
            ),
            None => (BTreeMap::new(), BTreeMap::new(), None, None),
        };

        let Some(master) = cpi
            .children()
            .find(|n| n.has_tag_name("MasterClip"))
            .and_then(|r| resolve_node(r, by_id, by_uid))
        else {
            continue;
        };
        let master_name = child_text(master, "Name")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        // Read ClipLoggingInfo fields (ClipName, TapeName, Description, LogNote, Comment, Scene, ShotTake/Shot, TC, duration)
        let mut log_fps: Option<Rational> = None;
        let mut log_sample_rate: Option<u32> = None;
        let mut log_mip_ticks: Option<i64> = None;
        let mut log_mop_ticks: Option<i64> = None;
        let mut log_clip_name: Option<String> = None;
        if let Some(cli) = master
            .children()
            .find(|n| n.has_tag_name("LoggingInfo"))
            .and_then(|r| resolve_node(r, by_id, by_uid))
        {
            log_clip_name = child_text(cli, "ClipName")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let cli_clip_id = child_text(cli, "ClipID")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            for (xml_tag, canon) in [
                ("Description", "Description"),
                ("Comment", "Comments"),
                ("LogNote", "Log Note"),
                ("TapeName", "Tape Name"),
                ("Scene", "Scene"),
                ("ShotTake", "Shot"),
                ("Shot", "Shot"),
            ] {
                if let Some(v) = child_text(cli, xml_tag)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    // Panasonic P2 MXF clips auto-fill <ShotTake> with the 64-hex SMPTE UMID
                    // identical to <ClipID>; skip those raw UMIDs so they don't pollute Shot.
                    if xml_tag == "ShotTake"
                        && cli_clip_id.as_deref() == Some(v.as_str())
                        && v.len() >= 32
                        && v.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        continue;
                    }
                    std_meta.entry(canon.to_string()).or_insert(v);
                }
            }
            if let Some(mfr) = child_text(cli, "MediaFrameRate")
                .and_then(|s| s.trim().parse::<i64>().ok())
                .filter(|&v| v > 0 && v < 9_000_000_000_000_000_000)
            {
                let approx_hz = ADOBE_TICKS_PER_SECOND as f64 / mfr as f64;
                if approx_hz > 1000.0 {
                    log_sample_rate = Some(approx_hz.round().clamp(8_000.0, 384_000.0) as u32);
                } else {
                    log_fps = Some(Rational::from_adobe_frame_ticks(mfr));
                }
            }
            log_mip_ticks = child_text(cli, "MediaInPoint").and_then(|s| s.trim().parse::<i64>().ok());
            log_mop_ticks = child_text(cli, "MediaOutPoint").and_then(|s| s.trim().parse::<i64>().ok());
        }

        // Resolve the primary Media node referenced by this MasterClip (prefer VideoClip over AudioClip)
        let Some(clips_el) = master.children().find(|n| n.has_tag_name("Clips")) else {
            continue;
        };
        let mut chosen_media: Option<(String, String, Node<'_, '_>)> = None;
        let mut chosen_proxy_path: Option<String> = None;
        let mut is_sequence_master = false;
        let mut audio_language: Option<String> = None;
        let mut master_marker_owner: Option<Node<'_, '_>> = None;
        let mut master_in_ticks: Option<i64> = None;
        let mut master_out_ticks: Option<i64> = None;
        for clip_ref in clips_el.children().filter(|n| n.has_tag_name("Clip")) {
            let Some(clip_el) = resolve_node(clip_ref, by_id, by_uid) else {
                continue;
            };
            if find_sequence_uid_for_clip(clip_el, by_id, by_uid).is_some() {
                is_sequence_master = true;
                break;
            }
            let is_video_clip = clip_el.has_tag_name("VideoClip");
            if let Some(inner_clip) = clip_el.children().find(|n| n.has_tag_name("Clip")) {
                if let Some(mo) = inner_clip.children().find(|n| n.has_tag_name("MarkerOwner"))
                    && (master_marker_owner.is_none() || is_video_clip)
                {
                    master_marker_owner = Some(mo);
                }
                if let Some(inp) = child_text(inner_clip, "InPoint")
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    && (master_in_ticks.is_none() || is_video_clip)
                {
                    master_in_ticks = Some(inp);
                }
                if let Some(outp) = child_text(inner_clip, "OutPoint")
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    && (master_out_ticks.is_none() || is_video_clip)
                {
                    master_out_ticks = Some(outp);
                }
            }
            if audio_language.is_none()
                && let Some(lang) = find_descendant(clip_el, "BE.Text.LanguageIdentifier")
                    .and_then(|n| n.text())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            {
                audio_language = Some(lang);
            }
            if let Some(found) = find_media_for_clip(clip_el, by_id, by_uid) {
                let has_vs = found.2.children().any(|n| n.has_tag_name("VideoStream"));
                if chosen_media.is_none() || has_vs {
                    chosen_media = Some(found);
                }
            }
            if let Some(ppath) = find_proxy_media_for_clip(clip_el, by_id, by_uid)
                && (chosen_proxy_path.is_none() || is_video_clip)
            {
                chosen_proxy_path = Some(ppath);
            }
        }
        if let Some(lang) = audio_language {
            std_meta.entry("Language".to_string()).or_insert(lang);
        }
        if is_sequence_master {
            continue;
        }
        let Some((path, media_id, media_node)) = chosen_media else {
            continue;
        };

        let file_name = Path::new(&path.replace('\\', "/"))
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let proxy_file_name = chosen_proxy_path.as_deref().and_then(|p| {
            Path::new(&p.replace('\\', "/"))
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        });
        let linked_proxy_path = chosen_proxy_path.filter(|p| !p.is_empty() && p != &path);
        let is_raw_file_name = |s: &str| {
            (!file_name.is_empty() && s == file_name)
                || proxy_file_name.as_deref().is_some_and(|pf| !pf.is_empty() && s == pf)
        };
        // Premiere's "Name" column lives on <ClipProjectItem><ProjectItem><Name> and <MasterClip><Name>.
        // When a MAM/proxy plugin sets <MasterClip><Name> while leaving
        // <ProjectItem><Name> equal to the raw full-res or proxy filename, prefer the non-filename display name.
        let premiere_display_name = [cpi_project_name, master_name, log_clip_name]
            .into_iter()
            .flatten()
            .fold(None::<String>, |best, cand| match best {
                None => Some(cand),
                Some(cur) if is_raw_file_name(&cur) && !is_raw_file_name(&cand) => Some(cand),
                Some(cur) => Some(cur),
            });

        // Ensure unplaced bin media items exist in media_map with accurate properties
        let mut resolved_fps = log_fps.unwrap_or(Rational::FPS_25);
        let mut resolved_kind = MediaKind::Video;
        let mut resolved_dur_frames = 0i64;
        if let Some((mut asset, has_explicit_fps)) = extract_media_asset(media_node, by_id) {
            if let Some(ref dn) = premiere_display_name {
                asset.name = dn.clone();
            }
            if asset.proxy_path.is_none()
                && let Some(ref ppath) = linked_proxy_path
            {
                asset.proxy_path = Some(ppath.clone());
            }
            if let Some(f) = log_fps
                && !has_explicit_fps
            {
                asset.frame_rate = f;
            }
            if let Some(sr) = log_sample_rate {
                asset.audio_sample_rate = sr;
            }
            let effective_fps = if asset.frame_rate.num > 0 && asset.frame_rate.den > 0 {
                asset.frame_rate
            } else {
                log_fps.unwrap_or(Rational::FPS_25)
            };
            if let Some(mip_t) = log_mip_ticks.filter(|&v| v >= 0) {
                let tc = effective_fps.adobe_ticks_to_frames(mip_t);
                asset.source_tc_frame = tc;
                asset.source_tc_string = frames_to_timecode(tc, effective_fps);
            }
            if let (Some(mip_t), Some(mop_t)) = (log_mip_ticks, log_mop_ticks)
                && mop_t > mip_t
            {
                let dur = effective_fps.adobe_ticks_to_frames(mop_t.saturating_sub(mip_t));
                asset.duration_frames = asset.duration_frames.max(dur);
            }
            resolved_fps = effective_fps;
            resolved_kind = asset.media_kind;
            resolved_dur_frames = asset.duration_frames;
            media_map
                .entry(asset.id.clone())
                .and_modify(|existing| {
                    if existing.proxy_path.is_none()
                        && let Some(ref ppath) = linked_proxy_path
                    {
                        existing.proxy_path = Some(ppath.clone());
                    }
                })
                .or_insert(asset);
        }

        // Source clip markers on the MasterClip's shared MarkerOwner
        let mut source_markers =
            parse_marker_owner(master_marker_owner, by_id, resolved_fps, MarkerScope::Clip);
        source_markers.sort_by_key(|m| m.frame);
        if !source_markers.is_empty() {
            if !media_id.is_empty() {
                markers_by_id
                    .entry(media_id.clone())
                    .or_insert_with(|| source_markers.clone());
            }
            if !path.is_empty() {
                markers_by_path
                    .entry(path.clone())
                    .or_insert(source_markers);
            }
        }

        // Source clip Mark In / Mark Out on the MasterClip's VideoClip/AudioClip
        // Skip Premiere's synthetic 0..5s still-image range and synthetic full-clip 0..dur ranges.
        if resolved_kind != MediaKind::Image && (master_in_ticks.is_some() || master_out_ticks.is_some()) {
            let mut mi = master_in_ticks
                .filter(|&t| t >= 0)
                .map(|t| resolved_fps.adobe_ticks_to_frames(t));
            let mut mo = master_out_ticks
                .filter(|&t| t > 0)
                .map(|t| resolved_fps.adobe_ticks_to_frames(t));
            if mi == Some(0)
                && mo.is_some_and(|o| resolved_dur_frames > 0 && (o - resolved_dur_frames).abs() <= 1)
            {
                mi = None;
                mo = None;
            }
            if mi.is_some() || mo.is_some() {
                if !media_id.is_empty() {
                    marks_by_id.entry(media_id.clone()).or_insert((mi, mo));
                }
                if !path.is_empty() {
                    marks_by_path.entry(path.clone()).or_insert((mi, mo));
                }
            }
        }

        if let Some(ref dn) = premiere_display_name {
            if !media_id.is_empty() {
                insert_preferred_clip_name(&mut name_by_id, media_id.clone(), dn, &file_name);
            }
            if !path.is_empty() {
                insert_preferred_clip_name(&mut name_by_path, path.clone(), dn, &file_name);
            }
        }

        if cpi_label_name.is_some() || cpi_label_preset.is_some() {
            if !media_id.is_empty() {
                label_by_id
                    .entry(media_id.clone())
                    .or_insert_with(|| (cpi_label_name.clone(), cpi_label_preset));
            }
            if !path.is_empty() {
                label_by_path
                    .entry(path.clone())
                    .or_insert_with(|| (cpi_label_name.clone(), cpi_label_preset));
            }
        }

        if !std_meta.is_empty() || !custom_meta.is_empty() {
            if !media_id.is_empty() {
                let entry = meta_by_id.entry(media_id).or_default();
                entry.std_meta.extend(std_meta.clone());
                entry.custom_meta.extend(custom_meta.clone());
            }
            if !path.is_empty() {
                let entry = meta_by_path.entry(path).or_default();
                entry.std_meta.extend(std_meta);
                entry.custom_meta.extend(custom_meta);
            }
        }
    }

    ClipProjectItemInfo {
        meta_by_id,
        meta_by_path,
        name_by_id,
        name_by_path,
        label_by_id,
        label_by_path,
        markers_by_id,
        markers_by_path,
        marks_by_id,
        marks_by_path,
    }
}

pub(super) fn extract_bins(
    root: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    custom_schema: &BTreeMap<String, String>,
) -> Vec<ProjectBin> {
    let bin_nodes: Vec<_> = root
        .children()
        .filter(|n| n.has_tag_name("BinProjectItem"))
        .collect();

    let mut parent_by_uid: HashMap<String, String> = HashMap::new();
    for parent in &bin_nodes {
        let Some(puid) = parent.attribute("ObjectUID") else {
            continue;
        };
        if let Some(items) = find_descendant(*parent, "Items") {
            for item in items.children().filter(|n| n.has_tag_name("Item")) {
                if let Some(child) = resolve_node(item, by_id, by_uid)
                    && child.has_tag_name("BinProjectItem")
                    && let Some(cuid) = child.attribute("ObjectUID")
                {
                    parent_by_uid.insert(cuid.to_string(), puid.to_string());
                }
            }
        }
    }

    let mut result = Vec::new();
    for bin_el in bin_nodes {
        let Some(uid) = bin_el.attribute("ObjectUID") else {
            continue;
        };
        let name = nested_text(bin_el, &["ProjectItem", "Name"])
            .or_else(|| child_text(bin_el, "Name"))
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let mut media_paths = Vec::new();
        let mut sequence_ids = Vec::new();

        if let Some(items) = find_descendant(bin_el, "Items") {
            for item in items.children().filter(|n| n.has_tag_name("Item")) {
                let Some(target) = resolve_node(item, by_id, by_uid) else {
                    continue;
                };
                if !target.has_tag_name("ClipProjectItem") {
                    continue;
                }
                let Some(mc_ref) = target.children().find(|n| n.has_tag_name("MasterClip")) else {
                    continue;
                };
                let Some(master) = resolve_node(mc_ref, by_id, by_uid) else {
                    continue;
                };
                let Some(clips_el) = master.children().find(|n| n.has_tag_name("Clips")) else {
                    continue;
                };
                for clip_ref in clips_el.children().filter(|n| n.has_tag_name("Clip")) {
                    let Some(clip_el) = resolve_node(clip_ref, by_id, by_uid) else {
                        continue;
                    };
                    if let Some(seq_uid) = find_sequence_uid_for_clip(clip_el, by_id, by_uid) {
                        if !sequence_ids.contains(&seq_uid) {
                            sequence_ids.push(seq_uid);
                        }
                    } else if let Some((path, _, media_node)) =
                        find_media_for_clip(clip_el, by_id, by_uid)
                        && !is_synthetic_media_node(media_node)
                        && !path.is_empty()
                        && !media_paths.contains(&path)
                    {
                        media_paths.push(path);
                    }
                }
            }
        }

        let extracted_bin_props = bin_el
            .children()
            .find(|n| n.has_tag_name("ProjectItem"))
            .and_then(|pi| pi.children().find(|n| n.has_tag_name("Node")))
            .and_then(|node| node.children().find(|n| n.has_tag_name("Properties")))
            .map(|props| extract_node_properties_metadata(props, custom_schema));
        let (bin_std_meta, bin_custom_meta, bin_label_name, bin_label_preset) =
            match extracted_bin_props {
                Some(ep) => (
                    ep.std_meta,
                    ep.custom_meta,
                    ep.label_name,
                    ep.label_preset_index,
                ),
                None => (BTreeMap::new(), BTreeMap::new(), None, None),
            };

        result.push(ProjectBin {
            id: uid.to_string(),
            name,
            parent_id: parent_by_uid.get(uid).cloned(),
            media_paths,
            sequence_ids,
            label_name: bin_label_name,
            label_preset_index: bin_label_preset,
            metadata: bin_std_meta,
            custom_metadata: bin_custom_meta,
        });
    }
    result
}

pub(super) fn find_sequence_uid_for_clip(
    clip_el: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
) -> Option<String> {
    let inner = clip_el.children().find(|n| n.has_tag_name("Clip"))?;
    let src_ref = inner.children().find(|n| n.has_tag_name("Source"))?;
    let source = resolve_node(src_ref, by_id, by_uid)?;
    let seq_src = source
        .children()
        .find(|n| n.has_tag_name("SequenceSource"))?;
    let seq_ref = seq_src.children().find(|n| n.has_tag_name("Sequence"))?;
    let seq = resolve_node(seq_ref, by_id, by_uid)?;
    seq.attribute("ObjectUID").map(|s| s.to_string())
}

pub(super) fn find_media_for_clip<'a, 'input>(
    clip_el: Node<'a, 'input>,
    by_id: &HashMap<&str, Node<'a, 'input>>,
    by_uid: &HashMap<&str, Node<'a, 'input>>,
) -> Option<(String, String, Node<'a, 'input>)> {
    let inner = clip_el.children().find(|n| n.has_tag_name("Clip"))?;
    let src_ref = inner.children().find(|n| n.has_tag_name("Source"))?;
    let source = resolve_node(src_ref, by_id, by_uid)?;
    let media_ref = source
        .children()
        .find(|n| n.has_tag_name("MediaSource") || n.has_tag_name("Media"))
        .and_then(|ms| {
            if ms.has_tag_name("Media") {
                Some(ms)
            } else {
                ms.children().find(|n| n.has_tag_name("Media"))
            }
        })?;
    let media = resolve_node(media_ref, by_id, by_uid)?;
    let path = child_text(media, "FilePath")
        .filter(|s| !s.is_empty())
        .or_else(|| child_text(media, "ActualMediaFilePath").filter(|s| !s.is_empty()))
        .or_else(|| child_text(media, "RelativePath"))
        .unwrap_or_default();
    let media_id = media
        .attribute("ObjectUID")
        .or_else(|| media.attribute("ObjectID"))
        .unwrap_or("")
        .to_string();
    Some((path, media_id, media))
}

pub(super) fn find_proxy_media_for_clip<'a, 'input>(
    clip_el: Node<'a, 'input>,
    by_id: &HashMap<&str, Node<'a, 'input>>,
    by_uid: &HashMap<&str, Node<'a, 'input>>,
) -> Option<String> {
    let inner = clip_el.children().find(|n| n.has_tag_name("Clip"))?;
    let src_ref = inner.children().find(|n| n.has_tag_name("Source"))?;
    let source = resolve_node(src_ref, by_id, by_uid)?;
    let ms = source.children().find(|n| n.has_tag_name("MediaSource"))?;
    let content = ms.children().find(|n| n.has_tag_name("Content"))?;
    let proxy_ref = content
        .children()
        .find(|n| n.has_tag_name("ProxyMedia"))
        .or_else(|| {
            content
                .children()
                .find(|n| n.has_tag_name("AudioProxies"))
                .and_then(|ap| ap.children().find(|n| n.has_tag_name("AudioProxyItem")))
                .and_then(|item| resolve_node(item, by_id, by_uid))
                .and_then(|ap_node| ap_node.children().find(|n| n.has_tag_name("ProxyMedia")))
        })?;
    let media = resolve_node(proxy_ref, by_id, by_uid)?;
    child_text(media, "FilePath")
        .filter(|s| !s.is_empty())
        .or_else(|| child_text(media, "ActualMediaFilePath").filter(|s| !s.is_empty()))
        .or_else(|| child_text(media, "RelativePath").filter(|s| !s.is_empty()))
}

pub(super) fn extract_link_groups(
    root: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
) -> HashMap<String, String> {
    let mut track_item_to_group = HashMap::new();
    for (idx, link_el) in root
        .children()
        .filter(|n| n.has_tag_name("Link"))
        .enumerate()
    {
        let group_id = format!("link-{idx}");
        if let Some(items) = find_descendant(link_el, "TrackItems") {
            for ti in items.children().filter(|n| n.has_tag_name("TrackItem")) {
                if let Some(oref) = ti.attribute("ObjectRef")
                    && by_id.contains_key(oref)
                {
                    track_item_to_group.insert(oref.to_string(), group_id.clone());
                }
            }
        }
    }
    track_item_to_group
}

pub(super) fn extract_media_asset(
    media: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
) -> Option<(MediaAsset, bool)> {
    if is_synthetic_media_node(media) {
        return None;
    }
    let path = child_text(media, "FilePath")
        .filter(|s| !s.is_empty())
        .or_else(|| child_text(media, "ActualMediaFilePath").filter(|s| !s.is_empty()))
        .or_else(|| child_text(media, "RelativePath").filter(|s| !s.is_empty()))?;

    let id = media
        .attribute("ObjectUID")
        .or_else(|| media.attribute("ObjectID"))
        .map(|s| s.to_string())
        .unwrap_or_else(|| path.clone());

    let name = Path::new(&path.replace('\\', "/"))
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .or_else(|| child_text(media, "Title"))
        .unwrap_or_else(|| "media".to_string());

    let video_stream_node = media
        .children()
        .find(|n| n.has_tag_name("VideoStream"))
        .and_then(|vs_ref| vs_ref.attribute("ObjectRef"))
        .and_then(|oref| by_id.get(oref).copied());

    let rotation_deg = video_stream_node.and_then(extract_video_stream_rotation);
    let (raw_w, raw_h) = video_stream_node
        .and_then(|vs| parse_frame_rect(child_text(vs, "FrameRect").as_deref()))
        .unwrap_or((0, 0));
    let (width, height) = if matches!(rotation_deg, Some(90) | Some(270)) {
        (raw_h, raw_w)
    } else {
        (raw_w, raw_h)
    };

    let explicit_fps = video_stream_node.and_then(extract_video_stream_fps);
    let asset_fps = explicit_fps.unwrap_or(Rational::FPS_25);

    let color_space = video_stream_node.and_then(extract_video_stream_color_space);
    let alpha_mode = video_stream_node
        .map(extract_video_stream_alpha_mode)
        .unwrap_or(AlphaMode::Default);
    let pixel_aspect_ratio = video_stream_node.and_then(extract_video_stream_par);

    let audio_stream_node = media
        .children()
        .find(|n| n.has_tag_name("AudioStream"))
        .and_then(|as_ref| as_ref.attribute("ObjectRef"))
        .and_then(|oref| by_id.get(oref).copied());
    let stream_audio_ch = audio_stream_node.and_then(extract_audio_stream_channels);
    let audio_stream_channels = stream_audio_ch.map(|c| vec![c]).unwrap_or_default();
    let audio_channels = stream_audio_ch.unwrap_or(2);

    let ext = Path::new(&name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_infinite = child_text(media, "Infinite")
        .map(|s| s.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let has_video = media.children().any(|n| n.has_tag_name("VideoStream"));
    let is_image_seq_ext = matches!(ext.as_str(), "exr" | "dpx" | "cin");
    let media_kind = if is_image_seq_ext && !is_infinite {
        MediaKind::Video
    } else if matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "tif"
            | "tiff"
            | "psd"
            | "bmp"
            | "webp"
            | "heic"
            | "heif"
            | "avif"
            | "svg"
            | "tga"
            | "gif"
            | "arw"
            | "cr2"
            | "cr3"
            | "nef"
            | "dng"
    ) || (is_image_seq_ext && is_infinite)
    {
        MediaKind::Image
    } else if has_video || width > 0 {
        MediaKind::Video
    } else {
        MediaKind::Audio
    };

    Some((
        MediaAsset {
            id,
            name,
            path,
            proxy_path: None,
            audio_stream_channels,
            audio_track_mappings: Vec::new(),
            media_kind,
            width,
            height,
            frame_rate: asset_fps,
            duration_frames: 0,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".to_string(),
            audio_channels,
            audio_sample_rate: 48_000,
            color_space,
            video_codec: None,
            audio_codec: None,
            alpha_mode,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio,
            rotation_deg,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        },
        explicit_fps.is_some(),
    ))
}

pub(super) fn extract_video_stream_rotation(vs: Node<'_, '_>) -> Option<u16> {
    let raw = child_text(vs, "ImageOrientationType")
        .or_else(|| child_text(vs, "OriginalImageOrientationType"))?;
    match raw.trim().parse::<u32>().ok()? {
        1 => Some(0),
        3 => Some(180),
        6 => Some(90),
        8 => Some(270),
        _ => None,
    }
}

pub(super) fn extract_video_stream_alpha_mode(vs: Node<'_, '_>) -> AlphaMode {
    let ignore_alpha = child_text(vs, "IgnoreAlpha")
        .map(|v| v.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    if ignore_alpha {
        return AlphaMode::None;
    }
    match child_text(vs, "AlphaType").and_then(|s| s.trim().parse::<u32>().ok()) {
        Some(0) => AlphaMode::None,
        Some(1) => AlphaMode::Straight,
        Some(2) => AlphaMode::Premultiplied,
        _ => AlphaMode::Default,
    }
}

pub(super) fn extract_video_stream_par(vs: Node<'_, '_>) -> Option<f64> {
    let overridden = child_text(vs, "IsPAROverridden")
        .map(|v| v.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let raw = if overridden {
        child_text(vs, "OverriddenPAR")
            .or_else(|| child_text(vs, "PixelAspectRatio"))
            .or_else(|| child_text(vs, "OriginalPAR"))?
    } else {
        child_text(vs, "PixelAspectRatio").or_else(|| child_text(vs, "OriginalPAR"))?
    };
    let (n_str, d_str) = raw.split_once(',')?;
    let num = n_str.trim().parse::<f64>().ok()?;
    let den = d_str.trim().parse::<f64>().ok()?;
    if num.is_finite() && den.is_finite() && num > 0.0 && den > 0.0 {
        let ratio = num / den;
        if ratio.is_finite() && (overridden || (ratio - 1.0).abs() > 1e-4) {
            return Some(ratio);
        }
    }
    None
}

pub(super) fn extract_video_stream_color_space(vs: Node<'_, '_>) -> Option<String> {
    find_descendant(vs, "ColorSpaceOverride")
        .or_else(|| find_descendant(vs, "OriginalColorSpace"))
        .and_then(|n| n.text())
        .filter(|s| !s.trim().is_empty())
        .map(|raw| decode_color_profile_name(raw, false))
}

pub(super) fn extract_video_stream_fps(vs: Node<'_, '_>) -> Option<Rational> {
    let overridden = child_text(vs, "IsFrameRateOverridden")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    // Note: Premiere Pro's XML schema spells this tag "OveriddenFrameRate" (single 'r', double 'd').
    let ticks_opt = if overridden {
        child_text(vs, "OveriddenFrameRate")
            .or_else(|| child_text(vs, "OverriddenFrameRate"))
            .or_else(|| child_text(vs, "FrameRate"))
    } else {
        child_text(vs, "FrameRate")
    };
    let ticks = ticks_opt?.trim().parse::<i64>().ok()?;
    if ticks > 0 && ticks < 9_000_000_000_000_000_000 {
        Some(Rational::from_adobe_frame_ticks(ticks))
    } else {
        None
    }
}

pub(super) fn parse_frame_rect(rect: Option<&str>) -> Option<(u32, u32)> {
    let parts: Vec<&str> = rect?.split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let w = parts[2].trim().parse::<u32>().ok()?;
    let h = parts[3].trim().parse::<u32>().ok()?;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

pub(super) fn extract_audio_stream_channels(node: Node<'_, '_>) -> Option<u32> {
    if let Some(acl) = child_text(node, "AudioChannelLayout") {
        let count = acl.matches("channellabel").count() as u32;
        if count > 0 {
            return Some(count.clamp(1, 32));
        }
    }
    match child_text(node, "ChannelType").and_then(|s| s.trim().parse::<u32>().ok()) {
        Some(0) => Some(1),
        Some(1) => Some(2),
        Some(2) => Some(6),
        _ => None,
    }
}
