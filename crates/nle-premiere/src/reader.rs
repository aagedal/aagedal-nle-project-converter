use crate::lumetri::{
    child_text, find_descendant, nested_text, parse_keyframe_bool, parse_keyframe_scalar,
    parse_lumetri_component_with_hashes,
};
use base64::Engine as _;
use crate::text::{
    DecodedPremiereText, decode_premiere_formatted_text, decode_premiere_formatted_text_b64,
    decode_premiere_formatted_text_with_box,
};
use flate2::read::GzDecoder;
use crate::{
    parse_premiere_label_preset, unescape_premiere_prop_tag, unwrap_adobe_localized_label,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AUDIO_SILENCE_DB, AlphaMode, AudioBus, BlendMode, Clip, ClipSourceKind,
    ColorConfig, CustomMetadataType, DataLevels, EffectCategory, EffectInstance, EffectParameter,
    KeyframeInterpolation, LumetriData, Marker, MarkerScope, MarkerType, MediaAsset, MediaKind,
    MotionTransform, NleError, NleFormat, NleResult, PointKeyframe, Project, ProjectBin,
    ProjectReader, Rational, RetimeInterpolation, ScalarKeyframe, Sequence, SequenceKind,
    SolidColorData, SpeedKeyframe, SubtitleCue, SubtitleTrack, TextStyle, TitleData, TitleKind,
    Track, TrackKind, Transition, frames_to_timecode, linear_to_db, slice_speed_curve,
};

const PREMIERE_SYNTHETIC_IMPL_ID: &str = "42008e7a-de6f-4270-96de-7e287abb9b4b";

fn is_synthetic_media_node(media: Node<'_, '_>) -> bool {
    if child_text(media, "ImplementationID")
        .map(|s| s.trim().eq_ignore_ascii_case(PREMIERE_SYNTHETIC_IMPL_ID))
        .unwrap_or(false)
    {
        return true;
    }
    let is_infinite = child_text(media, "Infinite")
        .map(|s| s.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let path = child_text(media, "FilePath").unwrap_or_default();
    is_infinite
        && !path.is_empty()
        && path.bytes().all(|b| b.is_ascii_digit())
        && !path.contains('/')
        && !path.contains('\\')
}
use roxmltree::{Document, Node, ParsingOptions};

const SAFE_XML_OPTIONS: ParsingOptions = ParsingOptions {
    allow_dtd: false,
    nodes_limit: 4_000_000,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::path::Path;

pub struct PremiereReader;

impl ProjectReader for PremiereReader {
    fn format(&self) -> NleFormat {
        NleFormat::PremierePro
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_prproj_file(path)
    }
}

/// Read an Adobe Premiere Pro `.prproj` file (gzip-compressed or plain XML) directly into the canonical `Project` IR.
pub fn read_prproj_file(path: &Path) -> NleResult<Project> {
    const MAX_PRPROJ_XML_BYTES: usize = 512 * 1024 * 1024;
    let mut file = File::open(path)?;
    let raw = nle_core::read_to_end_bounded(&mut file, MAX_PRPROJ_XML_BYTES, ".prproj file")?;

    let xml_bytes = if raw.len() >= 2 && raw[0] == 0x1F && raw[1] == 0x8B {
        let mut decoder = GzDecoder::new(&raw[..]);
        nle_core::read_to_end_bounded(&mut decoder, MAX_PRPROJ_XML_BYTES, "gzipped .prproj XML")?
    } else {
        raw
    };

    let xml_text = String::from_utf8(xml_bytes)
        .map_err(|e| NleError::InvalidFormat(format!(".prproj is not valid UTF-8 XML: {e}")))?;

    let project_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Premiere Project")
        .to_string();

    let mut project = parse_prproj_xml(&xml_text, &project_name)?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

/// Parse decompressed `<PremiereData>` XML text directly into a `Project`.
pub fn parse_prproj_xml(xml_text: &str, project_name: &str) -> NleResult<Project> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml_text)?;
    let doc = Document::parse_with_options(&cleaned, SAFE_XML_OPTIONS)
        .map_err(|e| NleError::Xml(e.to_string()))?;
    let root = doc.root_element();
    if root.tag_name().name() != "PremiereData" {
        return Err(NleError::InvalidFormat(format!(
            "Expected <PremiereData> root element, found <{}>",
            root.tag_name().name()
        )));
    }

    // Build fast ObjectID and ObjectUID lookup tables.
    // Top-level children of <PremiereData> MUST be indexed first because nested UI nodes
    // (such as <ColumnList>, <StringColumn>, <ProjectViewState>) reuse low ObjectIDs like
    // "1", "2", "3", ... and would otherwise shadow top-level <ProjectSettings> or <VideoMediaSource> nodes.
    let mut by_id: HashMap<&str, Node<'_, '_>> = HashMap::new();
    let mut by_uid: HashMap<&str, Node<'_, '_>> = HashMap::new();
    for node in root.children().filter(|n| n.is_element()) {
        if let Some(id) = node.attribute("ObjectID") {
            by_id.entry(id).or_insert(node);
        }
        if let Some(uid) = node.attribute("ObjectUID") {
            by_uid.entry(uid).or_insert(node);
        }
    }
    for node in root.descendants().filter(|n| n.is_element()) {
        if let Some(id) = node.attribute("ObjectID") {
            by_id.entry(id).or_insert(node);
        }
        if let Some(uid) = node.attribute("ObjectUID") {
            by_uid.entry(uid).or_insert(node);
        }
    }

    let scale_to_frame_size = root
        .children()
        .find(|n| n.has_tag_name("ProjectSettings"))
        .and_then(|ps| child_text(ps, "ShouldScaleMedia"))
        .map(|v| !v.eq_ignore_ascii_case("false"))
        .unwrap_or(true);

    let color_config = extract_color_config(root);
    let (custom_metadata_schema, custom_metadata_types) = extract_custom_metadata_schema(root);
    let bins = extract_bins(root, &by_id, &by_uid, &custom_metadata_schema);
    let link_map = extract_link_groups(root, &by_id);
    let arb_hash_index = crate::masks::build_arb_binary_hash_index(root);
    let audio_layout_index = build_premiere_audio_layout_index(root, &by_id, &by_uid);

    let mut media_map: BTreeMap<String, MediaAsset> = BTreeMap::new();
    let mut sequences = Vec::new();

    for seq_node in root.children().filter(|n| n.has_tag_name("Sequence")) {
        let seq = parse_sequence(
            seq_node,
            &by_id,
            &by_uid,
            &link_map,
            &arb_hash_index,
            &audio_layout_index,
            &mut media_map,
        );
        sequences.push(seq);
    }

    // Tag multicam source sequences and upgrade linked audio clips referencing them.
    let mut multicam_seq_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for seq in &sequences {
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::MulticamClip && !clip.media_id.is_empty() {
                    multicam_seq_ids.insert(clip.media_id.clone());
                }
            }
        }
    }
    if !multicam_seq_ids.is_empty() {
        for seq in &mut sequences {
            if multicam_seq_ids.contains(&seq.id) {
                seq.kind = SequenceKind::MulticamClip;
            }
            for track in seq
                .video_tracks
                .iter_mut()
                .chain(seq.audio_tracks.iter_mut())
            {
                for clip in &mut track.clips {
                    if clip.source_kind == ClipSourceKind::NestedSequence
                        && multicam_seq_ids.contains(&clip.media_id)
                    {
                        clip.source_kind = ClipSourceKind::MulticamClip;
                    }
                }
            }
        }
    }

    // Collect metadata, Premiere display names & unplaced bin assets from all ClipProjectItems
    let cpi_info = extract_clip_project_item_metadata(
        root,
        &by_id,
        &by_uid,
        &custom_metadata_schema,
        &mut media_map,
    );

    // Also collect any remaining project-level Media elements not yet referenced (skip secondary streams;
    // link `<IsProxy>true</IsProxy>` media onto their matching full-res MediaAsset.proxy_path).
    let mut known_paths: std::collections::HashSet<String> = media_map
        .values()
        .filter(|a| !a.path.is_empty())
        .map(|a| a.path.clone())
        .collect();
    let mut proxy_by_stem: HashMap<String, String> = HashMap::new();
    for media_node in root.children().filter(|n| n.has_tag_name("Media")) {
        if child_text(media_node, "IsProxy")
            .map(|s| s.trim().eq_ignore_ascii_case("true"))
            .unwrap_or(false)
        {
            if let Some(ppath) = child_text(media_node, "FilePath")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                let norm_ppath = ppath.replace('\\', "/");
                let stem_lower = std::path::Path::new(&norm_ppath)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let stem = stem_lower
                    .trim_end_matches("_proxy")
                    .trim_end_matches("-proxy")
                    .to_string();
                if !stem.is_empty() {
                    proxy_by_stem.entry(stem).or_insert(ppath);
                }
            }
            continue;
        }
        if child_text(media_node, "StreamNumber")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0)
            > 0
        {
            continue;
        }
        if let Some((asset, _)) = extract_media_asset(media_node, &by_id)
            && !media_map.contains_key(&asset.id)
            && !known_paths.contains(&asset.path)
        {
            known_paths.insert(asset.path.clone());
            media_map.insert(asset.id.clone(), asset);
        }
    }
    if !proxy_by_stem.is_empty() {
        for asset in media_map.values_mut() {
            if asset.proxy_path.is_none() && !asset.path.is_empty() {
                let norm_apath = asset.path.replace('\\', "/");
                let stem = std::path::Path::new(&norm_apath)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if let Some(ppath) = proxy_by_stem.get(&stem) {
                    asset.proxy_path = Some(ppath.clone());
                }
            }
        }
    }

    // Merge MasterClip multi-stream audio layouts & ClipProjectItem display names + metadata onto MediaAssets
    for asset in media_map.values_mut() {
        if let Some(streams) = audio_layout_index
            .primary_uid_to_stream_channels
            .get(&asset.id)
            && !streams.is_empty()
        {
            let total: u32 = streams.iter().sum();
            asset.audio_stream_channels = streams.clone();
            if total > 0 {
                asset.audio_channels = total;
            }
        }
        if let Some(display_name) = cpi_info
            .name_by_id
            .get(&asset.id)
            .or_else(|| {
                (!asset.path.is_empty())
                    .then(|| cpi_info.name_by_path.get(&asset.path))
                    .flatten()
            })
            && !display_name.trim().is_empty()
        {
            asset.name = display_name.clone();
        }
        if let Some((sm, cm)) = cpi_info.meta_by_id.get(&asset.id) {
            for (k, v) in sm {
                asset.metadata.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in cm {
                asset
                    .custom_metadata
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
        if !asset.path.is_empty()
            && let Some((sm, cm)) = cpi_info.meta_by_path.get(&asset.path)
        {
            for (k, v) in sm {
                asset.metadata.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in cm {
                asset
                    .custom_metadata
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
        if let Some((lbl_name, lbl_idx)) = cpi_info
            .label_by_id
            .get(&asset.id)
            .or_else(|| {
                (!asset.path.is_empty())
                    .then(|| cpi_info.label_by_path.get(&asset.path))
                    .flatten()
            })
        {
            if asset.label_name.is_none() {
                asset.label_name = lbl_name.clone();
            }
            if asset.label_preset_index.is_none() {
                asset.label_preset_index = *lbl_idx;
            }
        }
        if asset.markers.is_empty()
            && let Some(src_markers) = cpi_info.markers_by_id.get(&asset.id).or_else(|| {
                (!asset.path.is_empty())
                    .then(|| cpi_info.markers_by_path.get(&asset.path))
                    .flatten()
            })
        {
            asset.markers = src_markers.clone();
        }
        if let Some(&(mi, mo)) = cpi_info.marks_by_id.get(&asset.id).or_else(|| {
            (!asset.path.is_empty())
                .then(|| cpi_info.marks_by_path.get(&asset.path))
                .flatten()
        }) {
            if asset.mark_in.is_none() {
                asset.mark_in = mi;
            }
            if asset.mark_out.is_none() {
                asset.mark_out = mo;
            }
        }
    }

    let mut project_metadata = BTreeMap::new();
    if let Ok(ver) = crate::downgrade::detect_prproj_version_from_xml(xml_text) {
        project_metadata.insert("premiere_project_version".into(), ver.to_string());
        project_metadata.insert(
            "source_version".into(),
            crate::downgrade::format_premiere_version(ver),
        );
    }

    let valid_seq_ids: HashSet<&str> = sequences.iter().map(|s| s.id.as_str()).collect();
    let open_seq_ids = extract_open_sequence_guids(root, &valid_seq_ids);

    let mut project = Project {
        name: project_name.to_string(),
        source_format: NleFormat::PremierePro,
        source_path: None,
        color_config,
        scale_to_frame_size,
        bins,
        media_assets: media_map.into_values().collect(),
        sequences,
        metadata: project_metadata,
        custom_metadata_schema,
        custom_metadata_types,
    };
    if !open_seq_ids.is_empty() {
        project.set_active_sequence_id(open_seq_ids.first().map(String::as_str));
        project.set_open_sequence_ids(&open_seq_ids);
    }
    Ok(project)
}

fn extract_open_sequence_guids(root: Node<'_, '_>, valid_seq_ids: &HashSet<&str>) -> Vec<String> {
    let mut numbered: Vec<(u32, String)> = Vec::new();
    for proj_el in root.children().filter(|n| n.has_tag_name("Project")) {
        let Some(props) = proj_el
            .children()
            .find(|n| n.has_tag_name("Node"))
            .and_then(|n| n.children().find(|c| c.has_tag_name("Properties")))
        else {
            continue;
        };
        for prop in props.children().filter(|n| n.is_element()) {
            let tag = prop.tag_name().name();
            if let Some(suffix) = tag.strip_prefix("MZ.PrefixKey.OpenSequenceGuidList.")
                && let Ok(idx) = suffix.parse::<u32>()
                && let Some(uid) = prop.text().map(str::trim).filter(|s| !s.is_empty())
                && valid_seq_ids.contains(uid)
            {
                numbered.push((idx, uid.to_string()));
            }
        }
    }
    numbered.sort_by_key(|(idx, _)| *idx);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (_, uid) in numbered {
        if seen.insert(uid.clone()) {
            out.push(uid);
        }
    }
    out
}

fn extract_color_config(root: Node<'_, '_>) -> ColorConfig {
    let mut working = None;
    let mut output = None;

    for node in root.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        if tag == "WorkingColorSpace" || tag == "WorkingColorSpaceConfiguration" {
            if working.is_none()
                && let Some(text) = node.text().filter(|t| !t.trim().is_empty())
            {
                working = Some(decode_color_profile_name(
                    text,
                    tag == "WorkingColorSpaceConfiguration",
                ));
            }
        } else if tag == "OutputColorSpace"
            && output.is_none()
            && let Some(text) = node.text().filter(|t| !t.trim().is_empty())
        {
            output = Some(decode_color_profile_name(text, false));
        }
    }

    ColorConfig {
        working_space: working,
        output_space: output,
    }
}

fn decode_color_profile_name(raw: &str, is_config: bool) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        if is_config && let Some(s) = val.get("workingSpaceID").and_then(|v| v.as_str()) {
            return s.to_string();
        }
        if let Some(s) = val
            .get("baseColorProfile")
            .and_then(|b| b.get("colorProfileName"))
            .and_then(|v| v.as_str())
        {
            return s.to_string();
        }
    }
    raw.trim().to_string()
}

fn resolve_node<'a, 'input>(
    ref_el: Node<'a, 'input>,
    by_id: &HashMap<&str, Node<'a, 'input>>,
    by_uid: &HashMap<&str, Node<'a, 'input>>,
) -> Option<Node<'a, 'input>> {
    if let Some(uref) = ref_el.attribute("ObjectURef")
        && let Some(n) = by_uid.get(uref)
    {
        return Some(*n);
    }
    if let Some(oref) = ref_el.attribute("ObjectRef")
        && let Some(n) = by_id.get(oref)
    {
        return Some(*n);
    }
    None
}

fn extract_custom_metadata_schema(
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

fn is_ignored_premiere_ui_prop(tag: &str) -> bool {
    tag.starts_with("project.")
        || tag.starts_with("list.view.")
        || tag.starts_with("ProjectViewState.")
        || tag.starts_with("TL.")
        || tag.starts_with("MZ.")
        || tag.starts_with("AMM.")
        || tag.starts_with("Monitor.")
}

fn map_premiere_column_prop_to_canonical(tag: &str) -> Option<&'static str> {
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

struct ExtractedNodeProps {
    std_meta: BTreeMap<String, String>,
    custom_meta: BTreeMap<String, String>,
    label_name: Option<String>,
    label_preset_index: Option<u8>,
}

fn extract_node_properties_metadata(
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

#[allow(clippy::type_complexity)]
type MetadataMaps = (BTreeMap<String, String>, BTreeMap<String, String>);

struct ClipProjectItemInfo {
    meta_by_id: HashMap<String, MetadataMaps>,
    meta_by_path: HashMap<String, MetadataMaps>,
    name_by_id: HashMap<String, String>,
    name_by_path: HashMap<String, String>,
    label_by_id: HashMap<String, (Option<String>, Option<u8>)>,
    label_by_path: HashMap<String, (Option<String>, Option<u8>)>,
    markers_by_id: HashMap<String, Vec<Marker>>,
    markers_by_path: HashMap<String, Vec<Marker>>,
    marks_by_id: HashMap<String, (Option<i64>, Option<i64>)>,
    marks_by_path: HashMap<String, (Option<i64>, Option<i64>)>,
}

fn insert_preferred_clip_name(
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

fn extract_clip_project_item_metadata(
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
                entry.0.extend(std_meta.clone());
                entry.1.extend(custom_meta.clone());
            }
            if !path.is_empty() {
                let entry = meta_by_path.entry(path).or_default();
                entry.0.extend(std_meta);
                entry.1.extend(custom_meta);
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

fn extract_bins(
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
                    } else if let Some((path, _, _)) = find_media_for_clip(clip_el, by_id, by_uid)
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

fn find_sequence_uid_for_clip(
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

/// Extract `(width, height, frame_rate)` from a referenced Premiere `<Sequence>` node so
/// nested sequences and multicam clips inherit their true source resolution and frame rate
/// rather than the parent sequence's dimensions/FPS.
fn extract_sequence_geometry_and_fps(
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

/// Read Premiere Pro track mixer state from `<AudioTrack>`:
/// - `<ComponentOwner><Components>` → `<AudioFader>`: `Mute` (`bool`) and `Volume` (linear → dB)
/// - `<Panner>` → `*PanProcessor`: `Balance`/`Pan` (`0.0..=1.0` → `-100.0..=100.0`)
fn parse_audio_track_mixer_state(
    audio_track: Option<Node<'_, '_>>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
) -> (bool, f64, f64) {
    let Some(at) = audio_track else {
        return (false, 0.0, 0.0);
    };
    let mut muted = false;
    let mut volume_db = 0.0_f64;
    let mut pan = 0.0_f64;

    if let Some(cc) = at
        .children()
        .find(|n| n.has_tag_name("ComponentOwner"))
        .and_then(|co| co.children().find(|n| n.has_tag_name("Components")))
        .and_then(|r| resolve_node(r, by_id, by_uid))
        && let Some(comps) = cc
            .children()
            .find(|n| n.has_tag_name("ComponentChain"))
            .and_then(|c| c.children().find(|n| n.has_tag_name("Components")))
    {
        for comp_ref in comps.children().filter(|n| n.has_tag_name("Component")) {
            let Some(comp) = resolve_node(comp_ref, by_id, by_uid) else {
                continue;
            };
            if !comp.has_tag_name("AudioFader") {
                continue;
            }
            let Some(params) = find_descendant(comp, "Params") else {
                continue;
            };
            for pref in params.children().filter(|n| n.has_tag_name("Param")) {
                let Some(p) = resolve_node(pref, by_id, by_uid) else {
                    continue;
                };
                let pname = child_text(p, "Name").unwrap_or_default();
                if pname == "Mute"
                    && let Some(sk) = child_text(p, "StartKeyframe")
                    && sk
                        .split(',')
                        .nth(1)
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
                {
                    muted = true;
                } else if pname.eq_ignore_ascii_case("Volume") {
                    let lin = child_text(p, "Keyframes")
                        .as_deref()
                        .and_then(parse_first_keyframe_list_scalar)
                        .or_else(|| {
                            child_text(p, "StartKeyframe")
                                .and_then(|sk| parse_keyframe_scalar(&sk))
                        })
                        .or_else(|| {
                            child_text(p, "CurrentValue")
                                .and_then(|s| s.trim().parse::<f64>().ok())
                        });
                    if let Some(v) = lin.filter(|v| v.is_finite() && *v >= 0.0) {
                        let db = linear_to_db(v);
                        if db.is_finite() && db.abs() > 1e-3 {
                            volume_db = db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
                        }
                    }
                }
            }
        }
    }

    if let Some(panner_node) = at
        .children()
        .find(|n| n.has_tag_name("Panner"))
        .and_then(|r| resolve_node(r, by_id, by_uid))
        && let Some(params) = find_descendant(panner_node, "Params")
    {
        let is_pan_processor = panner_node.tag_name().name().ends_with("PanProcessor");
        for pref in params.children().filter(|n| n.has_tag_name("Param")) {
            let Some(p) = resolve_node(pref, by_id, by_uid) else {
                continue;
            };
            let pid = child_text(p, "ParameterID").unwrap_or_default();
            let pname = child_text(p, "Name").unwrap_or_default().to_ascii_lowercase();
            let is_pan_param = pid == "1"
                || pname == "balance"
                || pname == "pan"
                || pname.contains("balance")
                || pname.contains("pan")
                || pname.is_empty();
            if is_pan_param {
                let raw = child_text(p, "Keyframes")
                    .as_deref()
                    .and_then(parse_first_keyframe_list_scalar)
                    .or_else(|| {
                        child_text(p, "StartKeyframe").and_then(|sk| parse_keyframe_scalar(&sk))
                    })
                    .or_else(|| {
                        child_text(p, "CurrentValue").and_then(|s| s.trim().parse::<f64>().ok())
                    });
                if let Some(v) = raw.filter(|v| v.is_finite()) {
                    let pval = premiere_pan_decoder(p, is_pan_processor)(v);
                    if pval.abs() > 1e-3 {
                        pan = pval;
                    }
                    break;
                }
            }
        }
    }

    (muted, volume_db, pan)
}

fn find_media_for_clip<'a, 'input>(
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

fn find_proxy_media_for_clip<'a, 'input>(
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

fn extract_link_groups(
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

fn extract_media_asset(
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
    } else if is_infinite
        && matches!(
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
                | "exr"
                | "dpx"
                | "tga"
                | "gif"
                | "arw"
                | "cr2"
                | "cr3"
                | "nef"
                | "dng"
        )
        || matches!(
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
        )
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

fn extract_video_stream_rotation(vs: Node<'_, '_>) -> Option<u16> {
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

fn extract_video_stream_alpha_mode(vs: Node<'_, '_>) -> AlphaMode {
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

fn extract_video_stream_par(vs: Node<'_, '_>) -> Option<f64> {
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

fn extract_video_stream_color_space(vs: Node<'_, '_>) -> Option<String> {
    find_descendant(vs, "ColorSpaceOverride")
        .or_else(|| find_descendant(vs, "OriginalColorSpace"))
        .and_then(|n| n.text())
        .filter(|s| !s.trim().is_empty())
        .map(|raw| decode_color_profile_name(raw, false))
}

fn extract_video_stream_fps(vs: Node<'_, '_>) -> Option<Rational> {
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

fn parse_frame_rect(rect: Option<&str>) -> Option<(u32, u32)> {
    let parts: Vec<&str> = rect?.split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let w = parts[2].trim().parse::<u32>().ok()?;
    let h = parts[3].trim().parse::<u32>().ok()?;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

fn extract_audio_stream_channels(node: Node<'_, '_>) -> Option<u32> {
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

#[derive(Default)]
struct PremiereAudioLayoutIndex {
    /// Maps secondary audio-stream `Media` UIDs (e.g. Streams 2..4 of a 4× mono `.mov`) to the
    /// `MasterClip`'s primary `Media` UID so all streams unify onto one `MediaAsset`.
    secondary_media_uid_to_primary: HashMap<String, String>,
    /// Maps an `AudioMediaSource` `ObjectID` to its 1-based physical audio stream index.
    source_id_to_stream_idx: HashMap<String, u32>,
    /// Maps a `Media` `ObjectUID` to its 1-based physical audio stream index.
    media_uid_to_stream_idx: HashMap<String, u32>,
    /// Maps a primary `Media` `ObjectUID` to its ordered physical audio stream channel widths
    /// (e.g. `[1, 1, 1, 1]` for 4× mono PCM, `[2]` for stereo, `[1]` for mono WAV).
    primary_uid_to_stream_channels: HashMap<String, Vec<u32>>,
}

fn build_premiere_audio_layout_index(
    root: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
) -> PremiereAudioLayoutIndex {
    let mut index = PremiereAudioLayoutIndex::default();

    for mc in root.children().filter(|n| n.has_tag_name("MasterClip")) {
        let Some(clips_node) = mc.children().find(|n| n.has_tag_name("Clips")) else {
            continue;
        };
        let mut video_media_uid: Option<(String, String)> = None;
        let mut audio_streams: Vec<(String, String, String, u32)> = Vec::new(); // (src_id, media_uid, norm_path, ch)

        for clip_ref in clips_node.children().filter(|n| n.has_tag_name("Clip")) {
            let Some(clip_el) = resolve_node(clip_ref, by_id, by_uid) else {
                continue;
            };
            let Some(inner) = clip_el.children().find(|n| n.has_tag_name("Clip")) else {
                continue;
            };
            let Some(src_ref) = inner.children().find(|n| n.has_tag_name("Source")) else {
                continue;
            };
            let Some(src_el) = resolve_node(src_ref, by_id, by_uid) else {
                continue;
            };
            let src_id = src_el
                .attribute("ObjectID")
                .or_else(|| src_ref.attribute("ObjectRef"))
                .unwrap_or("")
                .to_string();
            let Some(ms) = src_el.children().find(|n| n.has_tag_name("MediaSource")) else {
                continue;
            };
            let Some(media_ref) = ms.children().find(|n| n.has_tag_name("Media")) else {
                continue;
            };
            let Some(media_el) = resolve_node(media_ref, by_id, by_uid) else {
                continue;
            };
            let m_uid = media_el
                .attribute("ObjectUID")
                .or_else(|| media_el.attribute("ObjectID"))
                .unwrap_or("")
                .to_string();
            if m_uid.is_empty() {
                continue;
            }
            let norm_path = child_text(media_el, "FilePath")
                .filter(|s| !s.is_empty())
                .or_else(|| child_text(media_el, "ActualMediaFilePath").filter(|s| !s.is_empty()))
                .unwrap_or_default()
                .replace('\\', "/");

            if clip_el.has_tag_name("VideoClip") {
                if video_media_uid.is_none() {
                    video_media_uid = Some((m_uid, norm_path));
                }
            } else if clip_el.has_tag_name("AudioClip") {
                let ch = media_el
                    .children()
                    .find(|n| n.has_tag_name("AudioStream"))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                    .and_then(extract_audio_stream_channels)
                    .or_else(|| extract_audio_stream_channels(clip_el))
                    .unwrap_or(1);
                audio_streams.push((src_id, m_uid, norm_path, ch));
            }
        }

        if audio_streams.is_empty() {
            continue;
        }
        let (primary_uid, primary_path) = video_media_uid
            .unwrap_or_else(|| (audio_streams[0].1.clone(), audio_streams[0].2.clone()));

        let mut stream_channels = Vec::with_capacity(audio_streams.len());
        for (i, (src_id, m_uid, norm_path, ch)) in audio_streams.into_iter().enumerate() {
            let stream_1based = (i as u32) + 1;
            if !src_id.is_empty() {
                index.source_id_to_stream_idx.insert(src_id, stream_1based);
            }
            index
                .media_uid_to_stream_idx
                .entry(m_uid.clone())
                .or_insert(stream_1based);
            if m_uid != primary_uid && !primary_path.is_empty() && norm_path == primary_path {
                index
                    .secondary_media_uid_to_primary
                    .insert(m_uid, primary_uid.clone());
            }
            stream_channels.push(ch);
        }
        let existing_total: u32 = index
            .primary_uid_to_stream_channels
            .get(&primary_uid)
            .map(|v| v.iter().sum())
            .unwrap_or(0);
        let new_total: u32 = stream_channels.iter().sum();
        if new_total > existing_total || !index.primary_uid_to_stream_channels.contains_key(&primary_uid)
        {
            index
                .primary_uid_to_stream_channels
                .insert(primary_uid, stream_channels);
        }
    }

    index
}

fn parse_sequence(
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

fn decode_formatted_text_node(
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

fn decode_formatted_text_node_with_box(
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

fn parse_caption_track(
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
fn parse_track(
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

fn parse_transition(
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

#[allow(clippy::too_many_arguments)]
fn parse_clip(
    cti: Node<'_, '_>,
    ti_obj_id: &str,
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
) -> Clip {
    let ti_inner = cti.children().find(|n| n.has_tag_name("TrackItem"));
    let raw_start_ticks = ti_inner
        .and_then(|n| child_text(n, "Start"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let raw_end_ticks = ti_inner
        .and_then(|n| child_text(n, "End"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(raw_start_ticks);
    let start_frame = seq_fps.adobe_ticks_to_frames(raw_start_ticks);
    let end_frame = seq_fps.adobe_ticks_to_frames(raw_end_ticks);
    let (start_ticks, end_ticks) = if kind == TrackKind::Audio {
        let q_start = seq_fps.frames_to_adobe_ticks(start_frame);
        let q_end = seq_fps.frames_to_adobe_ticks(end_frame);
        if (raw_start_ticks - q_start).abs() > 1_000 || (raw_end_ticks - q_end).abs() > 1_000 {
            (Some(raw_start_ticks), Some(raw_end_ticks))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    let enabled = !ti_inner
        .and_then(|n| child_text(n, "Deactivated"))
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let mut name = "(unnamed clip)".to_string();
    let mut media_path = String::new();
    let mut media_id = String::new();
    let mut media_kind = if kind == TrackKind::Audio {
        MediaKind::Audio
    } else {
        MediaKind::Video
    };
    let mut source_kind = ClipSourceKind::Media;
    let mut solid_color: Option<SolidColorData> = None;
    let mut active_angle: Option<String> = None;
    let mut source_fps = seq_fps;
    let mut source_w = seq_w;
    let mut source_h = seq_h;
    let mut source_in_ticks: Option<i64> = None;
    let mut source_out_ticks: Option<i64> = None;
    let mut source_in_frame = 0i64;
    let mut source_out_frame = end_frame.saturating_sub(start_frame).max(0);
    let mut source_full_duration = 0i64;
    let mut source_tc_frame = 0i64;
    let mut clip_log_mip_ticks: Option<i64> = None;
    let mut clip_log_mop_ticks: Option<i64> = None;
    let mut sample_rate = 48_000u32;
    let mut media_color_space: Option<String> = None;
    let mut media_alpha_mode = AlphaMode::Default;
    let mut media_par: Option<f64> = None;
    let mut media_rotation: Option<u16> = None;
    let mut media_proxy_path: Option<String> = None;
    let mut speed_percent = 100.0f64;
    let mut static_speed_factor = 1.0f64;
    let mut reversed = false;
    let mut speed_keyframes: Vec<SpeedKeyframe> = Vec::new();
    let mut has_native_time_remapping = false;
    let mut raw_clip_in_ticks: Option<i64> = None;
    let mut raw_clip_out_ticks: Option<i64> = None;
    let mut retime_interpolation = RetimeInterpolation::Default;
    let mut maintain_audio_pitch: Option<bool> = None;
    let mut audio_channel = 1u32;
    let mut audio_source_channels: Vec<(u32, u32)> = Vec::new();
    let mut clip_audio_channels_hint: Option<u32> = None;
    let mut label_name: Option<String> = None;
    let mut label_preset_index: Option<u8> = None;
    let mut clip_markers: Vec<Marker> = Vec::new();
    let mut is_adjustment_layer = false;
    let mut is_synthetic_graphic = false;
    let mut scale_to_frame_policy: u32 = 0;
    let mut master_clip_name: Option<String> = None;

    if let Some(sc_el) = cti
        .children()
        .find(|n| n.has_tag_name("SubClip"))
        .and_then(|r| resolve_node(r, by_id, by_uid))
    {
        let mut subclip_name_found = false;
        if let Some(n) = child_text(sc_el, "Name").filter(|s| !s.trim().is_empty()) {
            name = n;
            subclip_name_found = true;
        }
        // MasterClip -> Name, LoggingInfo & IsAdjustmentLayer
        if let Some(mc_el) = sc_el
            .children()
            .find(|n| n.has_tag_name("MasterClip"))
            .and_then(|r| resolve_node(r, by_id, by_uid))
        {
            master_clip_name = child_text(mc_el, "Name")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if child_text(mc_el, "IsAdjustmentLayer")
                .map(|v| v.eq_ignore_ascii_case("true"))
                .unwrap_or(false)
            {
                is_adjustment_layer = true;
            }
            if let Some(cli) = mc_el
                .children()
                .find(|n| n.has_tag_name("LoggingInfo"))
                .and_then(|r| resolve_node(r, by_id, by_uid))
            {
                if master_clip_name.is_none() {
                    master_clip_name = child_text(cli, "ClipName")
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                }
                if let Some(mfr_ticks) = child_text(cli, "MediaFrameRate")
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .filter(|&v| v > 0 && v < 9_000_000_000_000_000_000)
                {
                    let approx_hz = ADOBE_TICKS_PER_SECOND as f64 / mfr_ticks as f64;
                    if approx_hz > 1000.0 {
                        sample_rate = approx_hz.round().clamp(8_000.0, 384_000.0) as u32;
                    } else {
                        source_fps = Rational::from_adobe_frame_ticks(mfr_ticks);
                    }
                }
                let mip =
                    child_text(cli, "MediaInPoint").and_then(|s| s.trim().parse::<i64>().ok());
                let mop =
                    child_text(cli, "MediaOutPoint").and_then(|s| s.trim().parse::<i64>().ok());
                clip_log_mip_ticks = mip;
                clip_log_mop_ticks = mop;
                if let Some(mip_ticks) = mip.filter(|&v| v >= 0) {
                    source_tc_frame = source_fps.adobe_ticks_to_frames(mip_ticks);
                }
                if let (Some(mip_t), Some(mop_t)) = (mip, mop)
                    && mop_t > mip_t
                {
                    source_full_duration =
                        source_fps.adobe_ticks_to_frames(mop_t.saturating_sub(mip_t));
                }
            }
            if !subclip_name_found
                && let Some(ref mname) = master_clip_name
            {
                name = mname.clone();
            }
        }

        // SubClip -> Clip
        if let Some(clip_el) = sc_el
            .children()
            .find(|n| n.has_tag_name("Clip"))
            .and_then(|r| resolve_node(r, by_id, by_uid))
        {
            if child_text(clip_el, "AdjustmentLayer")
                .map(|v| v.eq_ignore_ascii_case("true"))
                .unwrap_or(false)
            {
                is_adjustment_layer = true;
            }
            if let Some(lbl) = find_descendant(clip_el, "asl.clip.label.name")
                .and_then(|n| n.text())
                .filter(|s| !s.is_empty())
            {
                label_name = Some(lbl.to_string());
                label_preset_index = lbl
                    .rsplit('.')
                    .next()
                    .and_then(|num| num.parse::<u8>().ok());
            }

            if let Some(seq_uid) = find_sequence_uid_for_clip(clip_el, by_id, by_uid) {
                media_id = seq_uid.clone();
                if let Some(&target_seq) = by_uid.get(seq_uid.as_str()) {
                    let (tw, th, tfps) = extract_sequence_geometry_and_fps(target_seq, by_id, by_uid);
                    if tw > 0 && th > 0 {
                        source_w = tw;
                        source_h = th;
                    }
                    if let Some(fps) = tfps {
                        source_fps = fps;
                    }
                }
                if let Some(orig_dur_ticks) = clip_el
                    .children()
                    .find(|n| n.has_tag_name("Clip"))
                    .and_then(|c| c.children().find(|n| n.has_tag_name("Source")))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                    .and_then(|s| child_text(s, "OriginalDuration"))
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .filter(|&v| v > 0)
                {
                    source_full_duration = source_fps.adobe_ticks_to_frames(orig_dur_ticks);
                }
                let inner_clip = clip_el.children().find(|n| n.has_tag_name("Clip"));
                let is_mc = inner_clip
                    .and_then(|c| child_text(c, "IsMulticam"))
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                if is_mc {
                    source_kind = ClipSourceKind::MulticamClip;
                    active_angle = inner_clip
                        .and_then(|c| child_text(c, "SelectedTrackIndex"))
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .map(|idx| format!("Camera {}", idx + 1));
                } else {
                    source_kind = ClipSourceKind::NestedSequence;
                }
            } else if let Some((path, mid, media_node)) =
                find_media_for_clip(clip_el, by_id, by_uid)
            {
                if is_synthetic_media_node(media_node) {
                    let mtitle = child_text(media_node, "Title").unwrap_or_default();
                    if path == "1196574294" || mtitle.eq_ignore_ascii_case("Graphic") {
                        is_synthetic_graphic = true;
                    } else if path == "1129270354" {
                        // Premiere Pro Color Matte ('COLR'): ImporterPrefs = [R, G, B, 0x00, 0x01, 0x00, 0x00, 0x00]
                        source_kind = ClipSourceKind::SolidColor;
                        solid_color = decode_premiere_color_matte(media_node, arb_hash_index)
                            .or(Some(SolidColorData::default()));
                        if name == "(unnamed clip)" && !mtitle.is_empty() {
                            name = mtitle;
                        }
                    } else if !is_adjustment_layer {
                        // Black Video ('BLAK' 1112293707), Transparent Video ('TRNV' 1414680150),
                        // Bars and Tone ('BARS' 1111577171), Counting Leader ('LEAD' 1279607108), etc.
                        source_kind = ClipSourceKind::SolidColor;
                        let alpha = if path == "1414680150" { 0.0 } else { 1.0 };
                        solid_color = Some(SolidColorData {
                            color_rgb: [0, 0, 0],
                            alpha,
                        });
                        if name == "(unnamed clip)" && !mtitle.is_empty() {
                            name = mtitle;
                        }
                    }
                } else {
                    media_path = path;
                    media_id = mid;
                    media_proxy_path = find_proxy_media_for_clip(clip_el, by_id, by_uid)
                        .filter(|p| !p.is_empty() && p != &media_path);
                }
                let ext = Path::new(&media_path.replace('\\', "/"))
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let is_infinite = child_text(media_node, "Infinite")
                    .map(|s| s.trim().eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                let has_vs = media_node.children().any(|n| n.has_tag_name("VideoStream"));
                let is_image_seq_ext = matches!(ext.as_str(), "exr" | "dpx" | "cin");
                if is_image_seq_ext && !is_infinite {
                    media_kind = MediaKind::Video;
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
                    media_kind = MediaKind::Image;
                } else if has_vs {
                    media_kind = MediaKind::Video;
                } else if kind == TrackKind::Audio {
                    media_kind = MediaKind::Audio;
                }

                let mut clip_color_space: Option<String> = None;
                if let Some(vs) = media_node
                    .children()
                    .find(|n| n.has_tag_name("VideoStream"))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                {
                    media_rotation = extract_video_stream_rotation(vs);
                    if let Some((rw, rh)) = parse_frame_rect(child_text(vs, "FrameRect").as_deref())
                    {
                        if matches!(media_rotation, Some(90) | Some(270)) {
                            source_w = rh;
                            source_h = rw;
                        } else {
                            source_w = rw;
                            source_h = rh;
                        }
                    }
                    if let Some(overridden_fps) = extract_video_stream_fps(vs) {
                        source_fps = overridden_fps;
                        if let Some(mip_ticks) = clip_log_mip_ticks.filter(|&v| v >= 0) {
                            source_tc_frame = source_fps.adobe_ticks_to_frames(mip_ticks);
                        }
                        if let (Some(mip_t), Some(mop_t)) = (clip_log_mip_ticks, clip_log_mop_ticks)
                            && mop_t > mip_t
                        {
                            source_full_duration =
                                source_fps.adobe_ticks_to_frames(mop_t.saturating_sub(mip_t));
                        }
                    }
                    clip_color_space = extract_video_stream_color_space(vs);
                    media_alpha_mode = extract_video_stream_alpha_mode(vs);
                    media_par = extract_video_stream_par(vs);
                }
                if clip_color_space.is_some() {
                    media_color_space = clip_color_space;
                }
            }

            if let Some(ti_type) = child_text(clip_el, "TimeInterpolationType")
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                retime_interpolation = match ti_type {
                    0 => RetimeInterpolation::FrameSampling,
                    1 => RetimeInterpolation::FrameBlending,
                    2 => RetimeInterpolation::OpticalFlow,
                    _ => RetimeInterpolation::Default,
                };
            }
            if let Some(stfp) = child_text(clip_el, "ScaleToFramePolicy")
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                scale_to_frame_policy = stfp;
            }

            if let Some(inner) = clip_el.children().find(|n| n.has_tag_name("Clip")) {
                clip_markers = parse_marker_owner(
                    inner.children().find(|n| n.has_tag_name("MarkerOwner")),
                    by_id,
                    seq_fps,
                    MarkerScope::Clip,
                );
                if let Some(ip) =
                    child_text(inner, "InPoint").and_then(|s| s.trim().parse::<i64>().ok())
                {
                    source_in_ticks = Some(ip);
                    raw_clip_in_ticks = Some(ip);
                    source_in_frame = source_fps.adobe_ticks_to_frames(ip);
                }
                if let Some(op) =
                    child_text(inner, "OutPoint").and_then(|s| s.trim().parse::<i64>().ok())
                {
                    source_out_ticks = Some(op);
                    raw_clip_out_ticks = Some(op);
                    source_out_frame = source_fps.adobe_ticks_to_frames(op);
                }
                if let Some(mp) = child_text(inner, "MaintainAudioPitch")
                    .or_else(|| child_text(clip_el, "MaintainAudioPitch"))
                {
                    if mp.trim().eq_ignore_ascii_case("true") {
                        maintain_audio_pitch = Some(true);
                    } else if mp.trim().eq_ignore_ascii_case("false") {
                        maintain_audio_pitch = Some(false);
                    }
                } else if let Some(ats) = child_text(clip_el, "AudioTimeScalerSettings") {
                    if ats.contains("\"mp\":true") || ats.contains("\"mp\": true") {
                        maintain_audio_pitch = Some(true);
                    } else if ats.contains("\"mp\":false") || ats.contains("\"mp\": false") {
                        maintain_audio_pitch = Some(false);
                    }
                }
                if let Some(ps) = child_text(inner, "PlaybackSpeed")
                    .or_else(|| child_text(clip_el, "PlaybackSpeed"))
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                {
                    speed_percent = ps * 100.0;
                }
                if child_text(inner, "PlayBackwards")
                    .or_else(|| child_text(clip_el, "PlayBackwards"))
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false)
                {
                    reversed = true;
                    if speed_percent > 0.0 {
                        speed_percent = -speed_percent;
                    }
                } else if speed_percent < 0.0 {
                    reversed = true;
                }

                // Native Premiere Pro Time Remapping lives directly on <Clip><TimeRemapping ObjectRef="..."/>
                // and composes with static <PlaybackSpeed>, <PlayBackwards>, and remap-domain <InPoint>/<OutPoint>.
                if let Some(tr_node) = inner
                    .children()
                    .find(|n| n.has_tag_name("TimeRemapping"))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                {
                    let clip_dur_sec =
                        (end_frame.saturating_sub(start_frame).max(1) as f64) / seq_fps.as_f64().max(1.0);
                    let static_speed = if speed_percent.is_finite() && speed_percent.abs() > 1e-4 {
                        speed_percent.abs() / 100.0
                    } else {
                        1.0
                    };
                    if let Some(composed) = parse_native_clip_time_remapping(
                        tr_node,
                        by_id,
                        by_uid,
                        raw_clip_in_ticks,
                        raw_clip_out_ticks,
                        source_in_frame,
                        source_fps,
                        clip_dur_sec,
                        static_speed,
                        reversed,
                    ) {
                        has_native_time_remapping = true;
                        static_speed_factor = static_speed;
                        speed_percent = composed.speed_percent;
                        reversed = composed.reversed;
                        speed_keyframes = composed.speed_keyframes;
                        let s_in_ticks = (composed.source_min_sec * ADOBE_TICKS_PER_SECOND as f64)
                            .round() as i64;
                        let s_out_ticks = (composed.source_max_sec * ADOBE_TICKS_PER_SECOND as f64)
                            .round() as i64;
                        source_in_ticks = Some(s_in_ticks.max(0));
                        source_out_ticks = Some(s_out_ticks.max(s_in_ticks.max(0).saturating_add(1)));
                        source_in_frame =
                            (composed.source_min_sec * source_fps.as_f64()).round() as i64;
                        source_out_frame = ((composed.source_max_sec * source_fps.as_f64()).round()
                            as i64)
                            .max(source_in_frame.saturating_add(1));
                        if composed.media_dur_sec > 0.0 {
                            let ub_frames =
                                (composed.media_dur_sec * source_fps.as_f64()).round() as i64;
                            if source_full_duration < ub_frames {
                                source_full_duration = ub_frames;
                            }
                        }
                    }
                }
            }

            // Extract ordered 1-based `(stream_1based, chan_in_stream_1based)` source audio channel
            // routing from ALL `SecondaryContents/SecondaryContentItem` elements on the `AudioClip`.
            if kind == TrackKind::Audio {
                clip_audio_channels_hint = extract_audio_stream_channels(clip_el);
                if let Some(sec_contents) = clip_el
                    .children()
                    .find(|n| n.has_tag_name("SecondaryContents"))
                {
                    for sec_item in sec_contents
                        .children()
                        .filter(|n| n.has_tag_name("SecondaryContentItem"))
                    {
                        let Some(sec_node) = resolve_node(sec_item, by_id, by_uid) else {
                            continue;
                        };
                        let ch_idx = child_text(sec_node, "ChannelIndex")
                            .and_then(|s| s.trim().parse::<u32>().ok())
                            .unwrap_or(0);
                        let mut stream_1based: Option<u32> = None;
                        if let Some(content_ref) = sec_node
                            .children()
                            .find(|n| n.has_tag_name("Content"))
                        {
                            if let Some(oref) = content_ref.attribute("ObjectRef")
                                && let Some(&st) =
                                    audio_layout_index.source_id_to_stream_idx.get(oref)
                            {
                                stream_1based = Some(st);
                            }
                            if stream_1based.is_none()
                                && let Some(src_el) = resolve_node(content_ref, by_id, by_uid)
                                && let Some(ms) =
                                    src_el.children().find(|n| n.has_tag_name("MediaSource"))
                                && let Some(mref) = ms.children().find(|n| n.has_tag_name("Media"))
                                && let Some(muid) = mref
                                    .attribute("ObjectURef")
                                    .or_else(|| mref.attribute("ObjectRef"))
                                && let Some(&st) =
                                    audio_layout_index.media_uid_to_stream_idx.get(muid)
                            {
                                stream_1based = Some(st);
                            }
                        }
                        let st = stream_1based.unwrap_or_else(|| {
                            audio_layout_index
                                .media_uid_to_stream_idx
                                .get(&media_id)
                                .copied()
                                .unwrap_or(1)
                        });
                        audio_source_channels.push((st, ch_idx + 1));
                    }
                }
                // Unify secondary audio-stream Media UIDs (e.g. Stream 3/4 of a 4× mono `.mov`)
                // onto the MasterClip's primary Media UID so all streams share one MediaAsset.
                if let Some(primary_uid) = audio_layout_index
                    .secondary_media_uid_to_primary
                    .get(&media_id)
                {
                    media_id = primary_uid.clone();
                }
                if let Some(&(first_st, first_ch)) = audio_source_channels.first() {
                    if let Some(streams) = audio_layout_index
                        .primary_uid_to_stream_channels
                        .get(&media_id)
                    {
                        let prior: u32 = streams
                            .iter()
                            .take(first_st.saturating_sub(1) as usize)
                            .sum();
                        audio_channel = (prior + first_ch).max(1);
                    } else if first_st > 1 && first_ch == 1 {
                        audio_channel = first_st;
                    } else {
                        audio_channel = first_ch.max(1);
                    }
                }
            }
        }
    }

    // Register or update media asset record
    if is_adjustment_layer && kind == TrackKind::Video {
        source_kind = ClipSourceKind::AdjustmentLayer;
        solid_color = None;
        media_id.clear();
        media_path.clear();
    } else if is_synthetic_graphic && kind == TrackKind::Video {
        source_kind = ClipSourceKind::Title;
        solid_color = None;
        media_id.clear();
        media_path.clear();
    } else if source_kind == ClipSourceKind::SolidColor {
        media_id.clear();
        media_path.clear();
    }

    let resolved_media_id = if source_kind.is_synthetic() {
        String::new()
    } else if !media_id.is_empty() {
        media_id.clone()
    } else if !media_path.is_empty() {
        media_path.clone()
    } else {
        name.clone()
    };

    let dur_est = source_full_duration
        .max(source_out_frame)
        .max((end_frame - start_frame).max(1));

    // Register or update media asset record only for actual media-backed clips
    // (never pollute media_assets with nested sequence / multicam / synthetic title / adjustment layer containers).
    if source_kind == ClipSourceKind::Media && !media_path.is_empty() {
        media_map
            .entry(resolved_media_id.clone())
            .and_modify(|existing| {
                if existing.duration_frames < dur_est {
                    existing.duration_frames = dur_est;
                }
                if existing.width == 0 && source_w > 0 && kind == TrackKind::Video {
                    existing.width = source_w;
                    existing.height = source_h;
                }
                if existing.media_kind == MediaKind::Audio && media_kind == MediaKind::Video {
                    existing.media_kind = MediaKind::Video;
                }
                if existing.color_space.is_none() && media_color_space.is_some() {
                    existing.color_space = media_color_space.clone();
                }
                if existing.alpha_mode == AlphaMode::Default
                    && media_alpha_mode != AlphaMode::Default
                {
                    existing.alpha_mode = media_alpha_mode;
                }
                if existing.pixel_aspect_ratio.is_none() && media_par.is_some() {
                    existing.pixel_aspect_ratio = media_par;
                }
                if existing.rotation_deg.is_none() && media_rotation.is_some() {
                    existing.rotation_deg = media_rotation;
                }
                if kind == TrackKind::Audio && audio_channel > existing.audio_channels {
                    existing.audio_channels = audio_channel;
                }
                if existing.proxy_path.is_none() && media_proxy_path.is_some() {
                    existing.proxy_path = media_proxy_path.clone();
                }
                if let Some(ref mname) = master_clip_name {
                    let norm_path = media_path.replace('\\', "/");
                    let fname = Path::new(&norm_path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    let proxy_fname = existing.proxy_path.as_deref().and_then(|p| {
                        let norm = p.replace('\\', "/");
                        Path::new(&norm)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(str::to_string)
                    });
                    let existing_is_raw = existing.name == fname
                        || proxy_fname.as_deref().is_some_and(|pf| existing.name == pf);
                    let mname_is_raw =
                        mname == fname || proxy_fname.as_deref().is_some_and(|pf| mname == pf);
                    if existing_is_raw && !mname_is_raw {
                        existing.name = mname.clone();
                    }
                }
            })
            .or_insert_with(|| MediaAsset {
                id: resolved_media_id.clone(),
                name: master_clip_name
                    .clone()
                    .or_else(|| {
                        Path::new(&media_path.replace('\\', "/"))
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_else(|| name.clone()),
                path: media_path.clone(),
                proxy_path: media_proxy_path.clone(),
                audio_stream_channels: audio_layout_index
                    .primary_uid_to_stream_channels
                    .get(&resolved_media_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        clip_audio_channels_hint
                            .filter(|_| kind == TrackKind::Audio)
                            .map(|c| vec![c])
                            .unwrap_or_default()
                    }),
                audio_track_mappings: Vec::new(),
                media_kind,
                width: if kind == TrackKind::Video {
                    source_w
                } else {
                    0
                },
                height: if kind == TrackKind::Video {
                    source_h
                } else {
                    0
                },
                frame_rate: source_fps,
                duration_frames: dur_est,
                source_tc_frame,
                source_tc_string: frames_to_timecode(source_tc_frame, source_fps),
                audio_channels: audio_layout_index
                    .primary_uid_to_stream_channels
                    .get(&resolved_media_id)
                    .map(|v| v.iter().sum::<u32>())
                    .filter(|&sum| sum > 0)
                    .unwrap_or_else(|| {
                        if kind == TrackKind::Audio {
                            clip_audio_channels_hint
                                .unwrap_or(2)
                                .max(audio_channel)
                        } else {
                            2
                        }
                    }),
                audio_sample_rate: sample_rate,
                color_space: media_color_space.clone(),
                video_codec: None,
                audio_codec: None,
                alpha_mode: media_alpha_mode,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: media_par,
                rotation_deg: media_rotation,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            });
    }

    // Extract components (Motion, Opacity, Volume, Lumetri, Time Remapping, and ALL other video/audio effects!)
    let mut motion = MotionTransform::default();
    let mut opacity = 100.0f64;
    let mut opacity_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut blend_mode = BlendMode::Normal;
    let mut volume_db = 0.0f64;
    let mut volume_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut pan = 0.0f64;
    let mut pan_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut pitch_semitones = 0.0f64;
    let mut lumetri_effects: Vec<LumetriData> = Vec::new();
    let mut effects: Vec<EffectInstance> = Vec::new();
    let mut title_data: Option<TitleData> = None;
    let mut geometry2_opacity: Option<(f64, Vec<ScalarKeyframe>)> = None;

    let clip_dur_sec =
        (end_frame.saturating_sub(start_frame).max(1) as f64) / seq_fps.as_f64().max(1.0);
    let kf_ctx = PremiereKeyframeCtx {
        start_ticks: seq_fps.frames_to_adobe_ticks(start_frame.max(0)),
        end_ticks: seq_fps.frames_to_adobe_ticks(end_frame.max(start_frame.saturating_add(1))),
        in_ticks: raw_clip_in_ticks
            .or(source_in_ticks)
            .unwrap_or_else(|| source_fps.frames_to_adobe_ticks(source_in_frame.max(0))),
        out_ticks: raw_clip_out_ticks.or(source_out_ticks).unwrap_or_else(|| {
            source_fps.frames_to_adobe_ticks(source_out_frame.max(source_in_frame.saturating_add(1)))
        }),
        speed_factor: if has_native_time_remapping {
            static_speed_factor
        } else if speed_percent.is_finite() && speed_percent.abs() > 1e-3 {
            speed_percent.abs() / 100.0
        } else {
            1.0
        },
        clip_dur_sec,
    };

    if let Some(chain) = cti
        .children()
        .find(|n| n.has_tag_name("ComponentOwner"))
        .and_then(|co| co.children().find(|n| n.has_tag_name("Components")))
        .and_then(|r| resolve_node(r, by_id, by_uid))
    {
        let comp_list = chain
            .children()
            .find(|n| n.has_tag_name("Components"))
            .or_else(|| {
                chain
                    .children()
                    .find(|n| n.has_tag_name("ComponentChain"))
                    .and_then(|cc| cc.children().find(|n| n.has_tag_name("Components")))
            });

        if let Some(comp_list) = comp_list {
            for comp_ref in comp_list.children().filter(|n| n.has_tag_name("Component")) {
                let Some(component) = resolve_node(comp_ref, by_id, by_uid) else {
                    continue;
                };
                let match_name = child_text(component, "MatchName")
                    .or_else(|| child_text(component, "FilterMatchName"))
                    .unwrap_or_default();
                let lower = match_name.to_ascii_lowercase();
                let is_intrinsic = find_descendant(component, "Intrinsic")
                    .and_then(|n| n.text())
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                let is_bypassed = nested_text(component, &["Component", "Bypass"])
                    .or_else(|| child_text(component, "Bypass"))
                    .or_else(|| {
                        find_descendant(component, "Bypass")
                            .and_then(|n| n.text())
                            .map(|s| s.to_string())
                    })
                    .map(|v| v.trim().eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                let display_name = child_text(component, "InstanceName")
                    .or_else(|| nested_text(component, &["Component", "DisplayName"]))
                    .or_else(|| {
                        find_descendant(component, "DisplayName")
                            .and_then(|n| n.text())
                            .map(|s| s.to_string())
                    })
                    .or_else(|| child_text(component, "Name"))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| match_name.clone());

                if lower.contains("adbe motion") {
                    if !is_bypassed {
                        parse_motion_component(component, by_id, &kf_ctx, &mut motion);
                    }
                    continue;
                }
                if source_kind == ClipSourceKind::AdjustmentLayer
                    && (lower == "ae.adbe geometry2" || lower.contains("adbe geometry2"))
                {
                    if !is_bypassed
                        && let Some(op) =
                            parse_geometry2_component(component, by_id, &kf_ctx, &mut motion)
                    {
                        geometry2_opacity = Some(op);
                    }
                    continue;
                }
                if lower.contains("time remapping")
                    || lower.contains("timeremapping")
                    || display_name.eq_ignore_ascii_case("time remapping")
                {
                    if !has_native_time_remapping
                        && !is_bypassed
                        && let Some((ramp_speed, ramp_rev, kfs)) = parse_time_remapping_component(
                            component,
                            by_id,
                            start_frame,
                            end_frame,
                            source_in_frame,
                            source_in_ticks,
                            source_fps,
                            seq_fps,
                        )
                    {
                        speed_percent = ramp_speed;
                        reversed = ramp_rev;
                        speed_keyframes = kfs;
                    }
                    continue;
                }
                if kind == TrackKind::Video
                    && (lower == "ae.adbe horizontal flip"
                        || lower.contains("horizontal flip")
                        || display_name.eq_ignore_ascii_case("horizontal flip"))
                {
                    if !is_bypassed {
                        motion.flip_h = !motion.flip_h;
                    }
                    continue;
                }
                if kind == TrackKind::Video
                    && (lower == "ae.adbe vertical flip"
                        || lower.contains("vertical flip")
                        || display_name.eq_ignore_ascii_case("vertical flip"))
                {
                    if !is_bypassed {
                        motion.flip_v = !motion.flip_v;
                    }
                    continue;
                }
                if lower.contains("lumetri") {
                    if !is_bypassed {
                        let order = lumetri_effects.len();
                        let mut lum = parse_lumetri_component_with_hashes(
                            component,
                            order,
                            by_id,
                            arb_hash_index,
                        );
                        if kind == TrackKind::Video {
                            let masks = crate::masks::parse_filter_masks(
                                component,
                                by_id,
                                arb_hash_index,
                                kf_ctx.in_ticks,
                                kf_ctx.speed_factor,
                                seq_w.max(1) as f64,
                                seq_h.max(1) as f64,
                            );
                            if !masks.is_empty() {
                                lum.is_animated |= masks.iter().any(|m| m.is_tracked());
                                lum.masks = masks;
                            }
                        }
                        lumetri_effects.push(lum);
                    }
                    continue;
                }
                if lower.contains("adbe opacity") {
                    if is_bypassed {
                        continue;
                    }
                    let params = extract_effect_params(component, by_id);
                    let mut has_unhandled_animation = false;
                    let mut p2_code: Option<i64> = None;
                    let mut p3_code: Option<i64> = None;
                    for p in &params {
                        match p.id.as_str() {
                            "1" => {
                                if let Ok(val) = p.value.parse::<f64>()
                                    && val.is_finite()
                                {
                                    opacity = val.clamp(0.0, 100.0);
                                }
                            }
                            "2" => {
                                p2_code = p.value.parse::<f64>().ok().map(|v| v.round() as i64);
                                if p.is_animated {
                                    has_unhandled_animation = true;
                                }
                            }
                            "3" => {
                                p3_code = p.value.parse::<f64>().ok().map(|v| v.round() as i64);
                                if p.is_animated {
                                    has_unhandled_animation = true;
                                }
                            }
                            _ => {
                                if p.is_animated {
                                    has_unhandled_animation = true;
                                }
                            }
                        }
                    }
                    if let Some(op_kfs) = parse_opacity_keyframes(component, by_id, &kf_ctx) {
                        if let Some(first) = op_kfs.first() {
                            opacity = first.value.clamp(0.0, 100.0);
                        }
                        if op_kfs.len() > 1 {
                            opacity_keyframes = op_kfs;
                        }
                    } else if params.iter().any(|p| p.id == "1" && p.is_animated) {
                        has_unhandled_animation = true;
                    }
                    if let Some(bm) = p3_code
                        .filter(|&c| c != 0)
                        .and_then(BlendMode::from_premiere_param3)
                        .or_else(|| {
                            p2_code
                                .filter(|&c| c != 18)
                                .and_then(BlendMode::from_premiere_param2)
                        })
                    {
                        blend_mode = bm;
                    }
                    // Only flag Opacity as a manual-review effect when it has unhandled animation
                    // (e.g. animated blend mode or unparseable mask/opacity curve); standard Opacity
                    // keyframes and static opacity/blend modes are natively represented in IR.
                    let opacity_masks = if kind == TrackKind::Video {
                        crate::masks::parse_filter_masks(
                            component,
                            by_id,
                            arb_hash_index,
                            kf_ctx.in_ticks,
                            kf_ctx.speed_factor,
                            seq_w.max(1) as f64,
                            seq_h.max(1) as f64,
                        )
                    } else {
                        Vec::new()
                    };
                    if has_unhandled_animation || !opacity_masks.is_empty() {
                        effects.push(EffectInstance {
                            id: component.attribute("ObjectID").unwrap_or("").to_string(),
                            match_name,
                            display_name: "Opacity".to_string(),
                            category: EffectCategory::Transform,
                            media_kind: kind,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: has_unhandled_animation
                                || opacity_masks.iter().any(|m| m.is_tracked()),
                            parameters: params,
                            masks: opacity_masks,
                        });
                    }
                    continue;
                }
                // Parse intrinsic audio clip volume (`AE.ADBE Volume` / `Internal Volume`)
                if kind == TrackKind::Audio
                    && (lower.contains("adbe volume")
                        || lower.starts_with("internal volume")
                        || component.tag_name().name() == "AudioFader")
                    && !lower.contains("channel volume")
                {
                    if !is_bypassed {
                        parse_volume_component(
                            component,
                            by_id,
                            &kf_ctx,
                            &mut volume_db,
                            &mut volume_keyframes,
                        );
                    }
                    continue;
                }
                // Parse intrinsic audio clip panner / balance (`AE.ADBE Panner` / `Internal Balance` / `*PanProcessor`)
                if kind == TrackKind::Audio
                    && (lower.contains("adbe panner")
                        || lower.contains("adbe balance")
                        || lower.starts_with("internal panner")
                        || lower.starts_with("internal balance")
                        || component.tag_name().name().ends_with("PanProcessor"))
                {
                    if !is_bypassed {
                        parse_panner_component(
                            component,
                            by_id,
                            &kf_ctx,
                            &mut pan,
                            &mut pan_keyframes,
                        );
                    }
                    continue;
                }
                // Parse Premiere Essential Graphics Text (`AE.ADBE Text`) into canonical TitleData
                if kind == TrackKind::Video && lower == "ae.adbe text" {
                    if !is_bypassed
                        && let Some((txt, mut st)) = parse_premiere_text_component(
                            component,
                            by_id,
                            arb_hash_index,
                            seq_w,
                            seq_h,
                        )
                    {
                        if let Some(existing) = title_data.as_mut() {
                            if !txt.is_empty() {
                                if !existing.text.is_empty() {
                                    existing.text.push('\n');
                                }
                                existing.text.push_str(&txt);
                            }
                        } else {
                            if st.font_family.is_none() && st.font_size.is_none() {
                                st.template_name = Some("Essential Graphics".to_string());
                            }
                            title_data = Some(TitleData {
                                text: txt,
                                kind: TitleKind::EssentialGraphic,
                                style: st,
                            });
                        }
                        source_kind = ClipSourceKind::Title;
                        media_path.clear();
                    }
                    continue;
                }
                // Parse Premiere Crop effect (`AE.ADBE AECrop` / `AE.ADBE Crop`) directly into
                // canonical `MotionTransform.crop_*` when unmasked and `Zoom` (`PID=5`) is off.
                if kind == TrackKind::Video
                    && (lower == "ae.adbe aecrop" || lower == "ae.adbe crop")
                {
                    let has_masks = !crate::masks::parse_filter_masks(
                        component,
                        by_id,
                        arb_hash_index,
                        kf_ctx.in_ticks,
                        kf_ctx.speed_factor,
                        seq_w.max(1) as f64,
                        seq_h.max(1) as f64,
                    )
                    .is_empty();
                    if !has_masks
                        && (is_bypassed
                            || parse_ae_crop_component(component, by_id, &kf_ctx, &mut motion))
                    {
                        continue;
                    }
                }
                // Parse Premiere Pitch Shifter (`AE.ADBE PitchShifter` / `Pitch Shifter`)
                if kind == TrackKind::Audio
                    && (lower.contains("pitchshifter")
                        || lower.contains("pitch shifter")
                        || lower.contains("adbe pitch")
                        || display_name.eq_ignore_ascii_case("pitch shifter"))
                {
                    if !is_bypassed {
                        parse_pitch_shifter_component(component, by_id, &mut pitch_semitones);
                    }
                    continue;
                }
                // Skip remaining intrinsic audio channel volume components
                if is_intrinsic
                    || lower.contains("adbe volume")
                    || lower.contains("adbe panner")
                    || lower.contains("adbe channel volume")
                    || lower.starts_with("internal volume")
                    || lower.starts_with("internal channel volume")
                {
                    continue;
                }

                if !match_name.is_empty() {
                    let params = extract_effect_params(component, by_id);
                    let masks = if kind == TrackKind::Video {
                        crate::masks::parse_filter_masks(
                            component,
                            by_id,
                            arb_hash_index,
                            kf_ctx.in_ticks,
                            kf_ctx.speed_factor,
                            seq_w.max(1) as f64,
                            seq_h.max(1) as f64,
                        )
                    } else {
                        Vec::new()
                    };
                    let is_animated = params.iter().any(|p| p.is_animated)
                        || masks.iter().any(|m| m.is_tracked());
                    let category = classify_effect_category(&lower, kind);
                    effects.push(EffectInstance {
                        id: component.attribute("ObjectID").unwrap_or("").to_string(),
                        match_name,
                        display_name,
                        category,
                        media_kind: kind,
                        enabled: !is_bypassed,
                        is_intrinsic: false,
                        is_animated,
                        parameters: params,
                        masks,
                    });
                }
            }
        }
    }

    if let Some((geom_op, geom_op_kfs)) = geometry2_opacity {
        let base_op = opacity;
        let geom_clamped = if geom_op.is_finite() {
            geom_op.clamp(0.0, 100.0)
        } else {
            100.0
        };
        opacity = (base_op * geom_clamped / 100.0).clamp(0.0, 100.0);
        if !geom_op_kfs.is_empty() && opacity_keyframes.is_empty() {
            opacity_keyframes = geom_op_kfs
                .into_iter()
                .map(|kf| ScalarKeyframe {
                    time_sec: kf.time_sec,
                    value: (base_op * kf.value.clamp(0.0, 100.0) / 100.0).clamp(0.0, 100.0),
                    interpolation: Default::default(),
                })
                .collect();
        } else if geom_op_kfs.is_empty() && !opacity_keyframes.is_empty() {
            let factor = geom_clamped / 100.0;
            for kf in &mut opacity_keyframes {
                kf.value = (kf.value * factor).clamp(0.0, 100.0);
            }
        } else if !geom_op_kfs.is_empty() && !opacity_keyframes.is_empty() {
            let eval_curve = |sorted: &[ScalarKeyframe], t: f64| -> f64 {
                if t <= sorted[0].time_sec {
                    return sorted[0].value;
                }
                let last = sorted.last().unwrap();
                if t >= last.time_sec {
                    return last.value;
                }
                for w in sorted.windows(2) {
                    if t <= w[1].time_sec {
                        let dt = w[1].time_sec - w[0].time_sec;
                        if dt.abs() < 1e-9 {
                            return w[1].value;
                        }
                        let frac = ((t - w[0].time_sec) / dt).clamp(0.0, 1.0);
                        return w[0].value + (w[1].value - w[0].value) * frac;
                    }
                }
                last.value
            };
            let mut sa = opacity_keyframes;
            sa.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            let mut sb = geom_op_kfs;
            sb.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            let mut times: Vec<f64> = sa
                .iter()
                .chain(sb.iter())
                .map(|k| k.time_sec)
                .filter(|t| t.is_finite())
                .collect();
            times.sort_by(|a, b| a.total_cmp(b));
            let mut deduped: Vec<f64> = Vec::with_capacity(times.len());
            for t in times {
                if deduped.last().is_none_or(|&prev| (t - prev).abs() > 1e-4) {
                    deduped.push(t);
                }
            }
            opacity_keyframes = deduped
                .into_iter()
                .map(|t| {
                    let a = eval_curve(&sa, t).clamp(0.0, 100.0);
                    let b = eval_curve(&sb, t).clamp(0.0, 100.0);
                    ScalarKeyframe {
                        time_sec: t,
                        value: (a * b / 100.0).clamp(0.0, 100.0),
                        interpolation: Default::default(),
                    }
                })
                .collect();
            if let Some(first) = opacity_keyframes.first() {
                opacity = first.value;
            }
        }
    }

    // Detect Adobe Essential Sound panel processing stored in TrackItem Properties (ESP.*)
    if kind == TrackKind::Audio
        && let Some(props) = ti_inner.and_then(|n| find_descendant(n, "Properties"))
        && let Some(mode) = child_text(props, "ESP.AdjustmentsModeID").filter(|s| !s.is_empty())
    {
        let mut esp_params = Vec::new();
        for p in props.children().filter(|n| n.is_element()) {
            let tag = p.tag_name().name();
            if (tag.starts_with("ESP.RestorationSection.")
                || tag.starts_with("ESP.ClaritySection.")
                || tag.starts_with("ESP.Loudness")
                || tag.starts_with("ESP.CreativeSection.")
                || tag.starts_with("ESP.SoundEffectsSection.")
                || tag.starts_with("ESP.EnhanceSpeech"))
                && let Some(val) = p.text().map(str::trim).filter(|v| {
                    !v.is_empty()
                        && !v.eq_ignore_ascii_case("false")
                        && *v != "0"
                        && *v != "0.0"
                })
            {
                esp_params.push(EffectParameter {
                    id: tag.to_string(),
                    name: tag.trim_start_matches("ESP.").to_string(),
                    value: val.to_string(),
                    is_animated: false,
                });
            }
        }
        if !esp_params.is_empty() {
            let mode_label = match mode.as_str() {
                "dialog" => "Dialogue",
                "music" => "Music",
                "sfx" => "SFX",
                "ambience" => "Ambience",
                other => other,
            };
            effects.push(EffectInstance {
                id: format!("esp-{ti_obj_id}"),
                match_name: format!("Premiere.EssentialSound.{mode}"),
                display_name: format!("Essential Sound ({mode_label})"),
                category: EffectCategory::Audio,
                media_kind: TrackKind::Audio,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: esp_params,
                masks: Vec::new(),
            });
        }
    }

    // Premiere Pro `ScaleToFramePolicy == 1` ("Scale to Frame Size") pre-scales the source
    // raster `(source_w * par, source_h)` to fit inside `(seq_w, seq_h)` BEFORE `AE.ADBE Motion`
    // Scale runs. Convert into canonical native-pixel scale so Resolve / FCP / Kdenlive / Premiere
    // writers reproduce the exact same on-screen size.
    if kind == TrackKind::Video
        && scale_to_frame_policy == 1
        && (source_kind == ClipSourceKind::Media || source_kind.is_nested_container())
        && source_w > 0
        && source_h > 0
        && seq_w > 0
        && seq_h > 0
    {
        let par = media_par
            .filter(|p| p.is_finite() && *p > 0.0)
            .unwrap_or(1.0);
        let eff_w = (source_w as f64) * par;
        let fit = (seq_w as f64 / eff_w).min(seq_h as f64 / source_h as f64);
        if fit.is_finite() && fit > 1e-6 && (fit - 1.0).abs() > 1e-4 {
            motion.scale *= fit;
            if let Some(sy) = motion.scale_y.as_mut() {
                *sy *= fit;
            }
            for kf in &mut motion.scale_keyframes {
                kf.value *= fit;
            }
            for kf in &mut motion.scale_y_keyframes {
                kf.value *= fit;
            }
        }
    }

    if source_kind == ClipSourceKind::Title {
        if let Some(ref td) = title_data {
            if let Some(first_line) = td
                .text
                .lines()
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                name = first_line.to_string();
            }
        } else {
            title_data = Some(TitleData {
                text: name.clone(),
                kind: TitleKind::EssentialGraphic,
                style: TextStyle::default(),
            });
        }
    }

    Clip {
        id: if ti_obj_id.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            ti_obj_id.to_string()
        },
        name,
        media_id: if source_kind.is_synthetic() {
            String::new()
        } else {
            resolved_media_id
        },
        media_path,
        media_kind,
        source_kind,
        solid_color,
        active_angle,
        start_frame,
        end_frame,
        start_ticks,
        end_ticks,
        source_in_frame,
        source_out_frame,
        source_in_ticks,
        source_out_ticks,
        source_fps,
        source_width: source_w,
        source_height: source_h,
        speed_percent,
        reversed,
        speed_keyframes,
        retime_interpolation,
        maintain_audio_pitch,
        enabled,
        audio_channel,
        audio_source_channels,
        link_group_id: link_map.get(ti_obj_id).cloned(),
        label_name,
        label_preset_index,
        motion,
        opacity,
        opacity_keyframes,
        blend_mode,
        volume_db,
        volume_keyframes,
        pan,
        pan_keyframes,
        pitch_semitones,
        fade_in_frames: 0,
        fade_out_frames: 0,
        fade_in_curve: None,
        fade_out_curve: None,
        lumetri_effects,
        effects,
        markers: clip_markers,
        title_data,
    }
}

/// Extract Essential Graphics text and styling from a Premiere `AE.ADBE Text` component:
/// - `ParameterID = 1` (`Source Text`, `ArbVideoComponentParam` FlatBuffer)
/// - `ParameterID = 3` (`Position`, `PointComponentParam` normalized `[0..1]`)
fn parse_premiere_text_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
    seq_w: u32,
    seq_h: u32,
) -> Option<(String, TextStyle)> {
    let params_el = find_descendant(component, "Params")?;
    let mut text = String::new();
    let mut style = TextStyle::default();
    let mut box_dims: Option<(f64, f64)> = None;
    let mut raw_pos: Option<(f64, f64)> = None;
    let mut decoded_source = false;

    for pref in params_el.children().filter(|n| n.has_tag_name("Param")) {
        let Some(p) = pref
            .attribute("ObjectRef")
            .and_then(|id| by_id.get(id).copied())
        else {
            continue;
        };
        let pid = find_descendant(p, "ParameterID")
            .and_then(|n| n.text())
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(-1);
        let pname = find_descendant(p, "Name")
            .and_then(|n| n.text())
            .unwrap_or("");
        if pid == 1 || pname.eq_ignore_ascii_case("Source Text") {
            if let Some(skv) = find_descendant(p, "StartKeyframeValue")
                && let Some(decoded) = decode_formatted_text_node_with_box(skv, arb_hash_index)
            {
                text = decoded.text;
                style = decoded.style;
                box_dims = decoded.box_dims;
                decoded_source = true;
            }
        } else if (pid == 3 || pname.eq_ignore_ascii_case("Position"))
            && let Some(sk) = find_descendant(p, "StartKeyframe").and_then(|n| n.text())
        {
            let parts: Vec<&str> = sk.split(',').collect();
            if let Some(val_str) = parts.get(1)
                && let Some((xs, ys)) = val_str.split_once(':')
                && let (Ok(x), Ok(y)) = (xs.trim().parse::<f64>(), ys.trim().parse::<f64>())
                && x.is_finite()
                && y.is_finite()
            {
                raw_pos = Some((x, y));
            }
        }
    }

    if let Some((x, y)) = raw_pos {
        let (cx, cy) = if let Some((bw, bh)) = box_dims {
            (
                x + bw / (2.0 * (seq_w.max(1) as f64)),
                y + bh / (2.0 * (seq_h.max(1) as f64)),
            )
        } else {
            (x, y)
        };
        style.position_x = Some(cx.clamp(0.0, 1.0));
        style.position_y = Some(cy.clamp(0.0, 1.0));
    }

    if !decoded_source {
        let inst = find_descendant(component, "InstanceName")
            .and_then(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        text = inst.to_string();
    }

    Some((text, style))
}

struct PremiereKeyframeCtx {
    start_ticks: i64,
    end_ticks: i64,
    in_ticks: i64,
    out_ticks: i64,
    speed_factor: f64,
    clip_dur_sec: f64,
}

impl PremiereKeyframeCtx {
    /// Returns `(origin_ticks, is_timeline_domain)`.
    fn normalize_ticks(&self, raw_ticks: &[i64]) -> (i64, bool) {
        let Some(&first) = raw_ticks.first() else {
            return (0, false);
        };
        let Some(&last) = raw_ticks.last() else {
            return (0, false);
        };
        let tol = ADOBE_TICKS_PER_SECOND / 2;
        let local_max_ticks = ((self.clip_dur_sec * self.speed_factor.max(1e-4) + 0.5)
            * ADOBE_TICKS_PER_SECOND as f64)
            .round() as i64;
        if self.out_ticks > self.in_ticks
            && first >= self.in_ticks.saturating_sub(tol)
            && last <= self.out_ticks.saturating_add(tol)
        {
            (self.in_ticks, false)
        } else if self.start_ticks > 0
            && first >= self.start_ticks.saturating_sub(tol)
            && last <= self.end_ticks.saturating_add(tol)
        {
            (self.start_ticks, true)
        } else if self.out_ticks > self.in_ticks
            && self.in_ticks > 0
            && last >= self.in_ticks.saturating_sub(tol)
            && first <= self.out_ticks.saturating_add(tol)
            && !(first >= 0 && last <= local_max_ticks)
        {
            (self.in_ticks, false)
        } else if (first as f64 / ADOBE_TICKS_PER_SECOND as f64) > self.clip_dur_sec * 1.05 {
            (first, false)
        } else {
            (0, false)
        }
    }

    fn ticks_to_local_sec(&self, t: i64, origin: i64, is_timeline_domain: bool) -> f64 {
        let dt_ticks = t.saturating_sub(origin) as f64;
        let denom = if is_timeline_domain {
            ADOBE_TICKS_PER_SECOND as f64
        } else {
            (ADOBE_TICKS_PER_SECOND as f64) * self.speed_factor.max(1e-4)
        };
        (dt_ticks / denom).clamp(0.0, self.clip_dur_sec)
    }
}

/// Decode Premiere Pro 2026 Color Matte (`'COLR'` / `1129270354`) `<ImporterPrefs>` 8-byte payload:
/// `[R, G, B, 0x00, 0x01, 0x00, 0x00, 0x00]` (confirmed against live Premiere Pro 2026 `#AD1A1A`).
fn decode_premiere_color_matte(
    media: Node<'_, '_>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> Option<SolidColorData> {
    let prefs = media.children().find(|n| n.has_tag_name("ImporterPrefs"))?;
    let bytes: Vec<u8> = if let Some(text) = prefs.text() {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if !compact.is_empty() {
            base64::engine::general_purpose::STANDARD
                .decode(&compact)
                .ok()?
        } else if let Some(hash) = prefs.attribute("BinaryHash").map(str::trim) {
            arb_hash_index.get(hash)?.clone()
        } else {
            return None;
        }
    } else if let Some(hash) = prefs.attribute("BinaryHash").map(str::trim) {
        arb_hash_index.get(hash)?.clone()
    } else {
        return None;
    };
    if bytes.len() < 3 {
        return None;
    }
    Some(SolidColorData {
        color_rgb: [bytes[0], bytes[1], bytes[2]],
        alpha: 1.0,
    })
}

fn parse_premiere_kf_interp(ktype: Option<&str>) -> KeyframeInterpolation {
    match ktype.map(str::trim) {
        Some("4") => KeyframeInterpolation::Hold,
        Some("5") => KeyframeInterpolation::Bezier,
        _ => KeyframeInterpolation::Linear,
    }
}

fn parse_premiere_scalar_keyframes(raw_kf: &str, ctx: &PremiereKeyframeCtx) -> Vec<ScalarKeyframe> {
    let mut raw: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    for entry in raw_kf.split(';') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let ktype = parts.next();
        let Ok(t_ticks) = t_str.trim().parse::<i64>() else {
            continue;
        };
        let Ok(val) = v_str.trim().parse::<f64>() else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        raw.push((t_ticks, val, parse_premiere_kf_interp(ktype)));
    }
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by_key(|(t, _, _)| *t);
    let ticks_only: Vec<i64> = raw.iter().map(|(t, _, _)| *t).collect();
    let (origin, is_tl) = ctx.normalize_ticks(&ticks_only);
    let mut out: Vec<ScalarKeyframe> = raw
        .into_iter()
        .map(|(t, v, interpolation)| ScalarKeyframe {
            time_sec: ctx.ticks_to_local_sec(t, origin, is_tl),
            value: v,
            interpolation,
        })
        .collect();
    out.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-5 && (a.value - b.value).abs() < 1e-6);
    out
}

fn parse_premiere_point_keyframes(raw_kf: &str, ctx: &PremiereKeyframeCtx) -> Vec<PointKeyframe> {
    let mut raw: Vec<(i64, f64, f64, KeyframeInterpolation)> = Vec::new();
    for entry in raw_kf.split(';') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let ktype = parts.next();
        let Ok(t_ticks) = t_str.trim().parse::<i64>() else {
            continue;
        };
        let coords: Vec<f64> = v_str
            .trim()
            .split(':')
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        if coords.len() < 2 || !coords[0].is_finite() || !coords[1].is_finite() {
            continue;
        }
        raw.push((t_ticks, coords[0], coords[1], parse_premiere_kf_interp(ktype)));
    }
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by_key(|(t, _, _, _)| *t);
    let ticks_only: Vec<i64> = raw.iter().map(|(t, _, _, _)| *t).collect();
    let (origin, is_tl) = ctx.normalize_ticks(&ticks_only);
    let mut out: Vec<PointKeyframe> = raw
        .into_iter()
        .map(|(t, x, y, interpolation)| PointKeyframe {
            time_sec: ctx.ticks_to_local_sec(t, origin, is_tl),
            x,
            y,
            interpolation,
        })
        .collect();
    out.dedup_by(|a, b| {
        (a.time_sec - b.time_sec).abs() < 1e-5
            && (a.x - b.x).abs() < 1e-6
            && (a.y - b.y).abs() < 1e-6
    });
    out
}

fn parse_opacity_keyframes(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
) -> Option<Vec<ScalarKeyframe>> {
    let params_sec = find_descendant(component, "Params")?;
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name").unwrap_or_default();
        if pid != "1" && !pname.eq_ignore_ascii_case("opacity") {
            continue;
        }
        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        if raw_kf.trim().is_empty() {
            return None;
        }
        let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
        for kf in &mut kfs {
            kf.value = kf.value.clamp(0.0, 100.0);
        }
        if !kfs.is_empty() {
            return Some(kfs);
        }
    }
    None
}

/// Convert Premiere Pro clip `AudioComponentParam` (`Internal Volume Stereo` / `Mono` `Level`)
/// normalized amplitude into canonical dB.
///
/// Verified against live Premiere Pro 2026 (`Keyframe_Test.prproj`) and Adobe ExtendScript:
/// Premiere's clip `Level` maps `0.0 dB` to `10^(-15/20) ≈ 0.177827941` and `+15.0 dB` to `1.0`.
fn premiere_clip_level_to_db(amp: f64) -> f64 {
    if !amp.is_finite() || amp <= 1e-6 {
        AUDIO_SILENCE_DB
    } else {
        (20.0 * amp.log10() + 15.0).max(AUDIO_SILENCE_DB)
    }
}

fn parse_volume_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    volume_db: &mut f64,
    volume_keyframes: &mut Vec<ScalarKeyframe>,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let is_track_fader = component.tag_name().name() == "AudioFader";
    let mut muted = false;
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if pname == "mute" {
            let is_muted = child_text(p, "StartKeyframe")
                .and_then(|s| parse_keyframe_bool(&s))
                .or_else(|| {
                    child_text(p, "CurrentValue").map(|s| s.trim().eq_ignore_ascii_case("true"))
                })
                .unwrap_or(false);
            if is_muted {
                muted = true;
            }
            continue;
        }
        let is_level = pid == "1" || pname == "level" || pname == "volume";
        if !is_level {
            continue;
        }
        // Track `AudioFader` sets `<UpperBound>5.623413</UpperBound>` (`1.0 = 0 dB`).
        // Clip `Internal Volume Stereo/Mono` omits `UpperBound` (`1.0 = +15 dB`, `0.177828 = 0 dB`).
        let uses_unity_one = is_track_fader
            || child_text(p, "UpperBound")
                .and_then(|s| s.trim().parse::<f64>().ok())
                .is_some_and(|ub| ub > 2.0);
        let to_db = |amp: f64| -> f64 {
            if uses_unity_one {
                linear_to_db(amp)
            } else {
                premiere_clip_level_to_db(amp)
            }
        };

        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        if !raw_kf.trim().is_empty() {
            let kfs: Vec<ScalarKeyframe> = parse_premiere_scalar_keyframes(&raw_kf, ctx)
                .into_iter()
                .map(|kf| ScalarKeyframe {
                    time_sec: kf.time_sec,
                    value: to_db(kf.value),
                    interpolation: kf.interpolation,
                })
                .collect();
            if let Some(first) = kfs.first() {
                *volume_db = first.value;
                if kfs.len() > 1 {
                    *volume_keyframes = kfs;
                }
                continue;
            }
        }
        if let Some(start_raw) = child_text(p, "StartKeyframe")
            && let Some(amp) = parse_keyframe_scalar(&start_raw)
        {
            *volume_db = to_db(amp);
        } else if let Some(cur_raw) = child_text(p, "CurrentValue")
            && let Ok(amp) = cur_raw.trim().parse::<f64>()
        {
            *volume_db = to_db(amp);
        }
    }
    if muted {
        *volume_db = AUDIO_SILENCE_DB;
        volume_keyframes.clear();
    }
}

fn parse_first_keyframe_list_scalar(raw_kf: &str) -> Option<f64> {
    let mut best: Option<(i64, f64)> = None;
    for entry in raw_kf.split(';') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let Ok(t_ticks) = t_str.trim().parse::<i64>() else {
            continue;
        };
        let Ok(val) = v_str.trim().parse::<f64>() else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        if best.is_none_or(|(bt, _)| t_ticks < bt) {
            best = Some((t_ticks, val));
        }
    }
    best.map(|(_, v)| v)
}

fn premiere_pan_decoder(p: Node<'_, '_>, is_pan_processor: bool) -> impl Fn(f64) -> f64 {
    let is_percent = child_text(p, "UnitsString")
        .as_deref()
        .is_some_and(|u| u.contains('%'));
    let lower_bound = child_text(p, "LowerBound").and_then(|s| s.trim().parse::<f64>().ok());
    let upper_bound = child_text(p, "UpperBound").and_then(|s| s.trim().parse::<f64>().ok());
    let is_inverted = child_text(p, "IsInverted")
        .map(|s| s.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    move |raw: f64| -> f64 {
        let pct = if is_percent
            || upper_bound.is_some_and(|u| u >= 50.0)
            || lower_bound.is_some_and(|l| l <= -50.0)
        {
            raw
        } else if lower_bound.is_some_and(|l| l < -0.5) && upper_bound.is_some_and(|u| u > 0.5) {
            raw * 100.0
        } else if is_pan_processor
            || (lower_bound.is_some_and(|l| l >= -1e-6)
                && upper_bound.is_some_and(|u| (u - 1.0).abs() < 1e-3))
        {
            if is_inverted {
                (0.5 - raw) * 200.0
            } else {
                (raw - 0.5) * 200.0
            }
        } else if raw.abs() > 1.5 {
            raw
        } else {
            raw * 100.0
        };
        pct.clamp(-100.0, 100.0)
    }
}

fn parse_panner_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    pan: &mut f64,
    pan_keyframes: &mut Vec<ScalarKeyframe>,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let is_pan_processor = component.tag_name().name().ends_with("PanProcessor");
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_pan_param = pid == "1"
            || pname == "balance"
            || pname == "pan"
            || pname.contains("balance")
            || pname.contains("pan");
        if !is_pan_param {
            continue;
        }
        let to_canonical_pan = premiere_pan_decoder(p, is_pan_processor);

        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        if !raw_kf.trim().is_empty() {
            let kfs: Vec<ScalarKeyframe> = parse_premiere_scalar_keyframes(&raw_kf, ctx)
                .into_iter()
                .map(|kf| ScalarKeyframe {
                    time_sec: kf.time_sec,
                    value: to_canonical_pan(kf.value),
                    interpolation: kf.interpolation,
                })
                .collect();
            if let Some(first) = kfs.first() {
                *pan = first.value;
                if kfs.len() > 1 {
                    *pan_keyframes = kfs;
                }
                return;
            }
        }
        if let Some(start_raw) = child_text(p, "StartKeyframe")
            && let Some(val) = parse_keyframe_scalar(&start_raw)
        {
            *pan = to_canonical_pan(val);
            return;
        }
        if let Some(cur_raw) = child_text(p, "CurrentValue")
            && let Ok(val) = cur_raw.trim().parse::<f64>()
            && val.is_finite()
        {
            *pan = to_canonical_pan(val);
            return;
        }
    }
}

fn parse_pitch_shifter_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    pitch_semitones: &mut f64,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let mut semi: Option<f64> = None;
    let mut cents: f64 = 0.0;
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let val = child_text(p, "StartKeyframe")
            .and_then(|s| parse_keyframe_scalar(&s))
            .or_else(|| {
                child_text(p, "CurrentValue")
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite())
            });
        let Some(val) = val else {
            continue;
        };
        if pname.contains("cent") || pid == "2" && pname.is_empty() {
            cents = val;
        } else if pname.contains("semi")
            || pname.contains("transpose")
            || pname.contains("pitch")
            || pid == "1"
        {
            semi = Some(val);
        }
    }
    if let Some(s) = semi {
        *pitch_semitones = (s + cents / 100.0).clamp(-24.0, 24.0);
    } else if cents.abs() > 1e-4 {
        *pitch_semitones = (cents / 100.0).clamp(-24.0, 24.0);
    }
}

fn parse_motion_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    motion: &mut MotionTransform,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let mut scale_h: Option<f64> = None;
    let mut scale_w: Option<f64> = None;
    let mut uniform_scale: Option<bool> = None;
    let mut scale_h_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut scale_w_kfs: Vec<ScalarKeyframe> = Vec::new();

    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        let is_tv = child_text(p, "IsTimeVarying")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if is_tv || !raw_kf.trim().is_empty() {
            motion.has_keyframes = true;
        }

        // Parse animated keyframes for Position, Scale, Scale Width, Rotation, Anchor Point, Crop
        let mut parsed_from_kf = false;
        if !raw_kf.trim().is_empty() {
            match pid.as_str() {
                "1" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: -(kf.y - 0.5),
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.position_x = first.x;
                        motion.position_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.position_keyframes = kfs;
                    }
                }
                "2" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_h = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_h_kfs = kfs;
                    }
                }
                "3" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_w = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_w_kfs = kfs;
                    }
                }
                "5" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        motion.rotation = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.rotation_keyframes = kfs;
                    }
                }
                "6" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: kf.y - 0.5,
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.anchor_x = first.x;
                        motion.anchor_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.anchor_keyframes = kfs;
                    }
                }
                "8" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_left = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_left_keyframes = kfs;
                    }
                }
                "9" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_top = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_top_keyframes = kfs;
                    }
                }
                "10" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_right = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_right_keyframes = kfs;
                    }
                }
                "11" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_bottom = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_bottom_keyframes = kfs;
                    }
                }
                _ => {}
            }
        }
        if parsed_from_kf {
            continue;
        }

        let Some(start_raw) = child_text(p, "StartKeyframe") else {
            continue;
        };
        let val_part = start_raw.split(',').nth(1).unwrap_or("").trim();
        match pid.as_str() {
            "1" => {
                if motion.position_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.position_x = coords[0] - 0.5;
                        motion.position_y = -(coords[1] - 0.5);
                    }
                }
            }
            "2" => {
                if scale_h.is_none()
                    && let Some(s) = parse_keyframe_scalar(&start_raw)
                {
                    scale_h = Some(s);
                }
            }
            "3" => {
                if scale_w.is_none()
                    && let Some(sw) = parse_keyframe_scalar(&start_raw)
                {
                    scale_w = Some(sw);
                }
            }
            "4" => {
                if let Some(u) = parse_keyframe_bool(&start_raw) {
                    uniform_scale = Some(u);
                }
            }
            "5" => {
                if motion.rotation_keyframes.is_empty()
                    && let Some(r) = parse_keyframe_scalar(&start_raw)
                {
                    motion.rotation = r;
                }
            }
            "6" => {
                if motion.anchor_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.anchor_x = coords[0] - 0.5;
                        motion.anchor_y = coords[1] - 0.5;
                    }
                }
            }
            "8" => {
                if motion.crop_left_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_left = v;
                }
            }
            "9" => {
                if motion.crop_top_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_top = v;
                }
            }
            "10" => {
                if motion.crop_right_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_right = v;
                }
            }
            "11" => {
                if motion.crop_bottom_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_bottom = v;
                }
            }
            _ => {}
        }
    }

    if uniform_scale == Some(false) {
        let sx = scale_w.or(scale_h).unwrap_or(motion.scale);
        let sy = scale_h.unwrap_or(sx);
        motion.scale = sx;
        if (sx - sy).abs() > 1e-4 {
            motion.scale_y = Some(sy);
        } else {
            motion.scale_y = None;
        }
        if !scale_w_kfs.is_empty() {
            motion.scale_keyframes = scale_w_kfs;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_y_keyframes = scale_h_kfs;
        }
    } else {
        if let Some(s) = scale_h {
            motion.scale = s;
            motion.scale_y = None;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_keyframes = scale_h_kfs;
        }
    }
}

/// Parse Premiere Pro's Crop effect (`AE.ADBE AECrop` / `AE.ADBE Crop`) into `MotionTransform`:
/// `1` = Left (%), `2` = Top (%), `3` = Right (%), `4` = Bottom (%), `5` = Zoom (bool),
/// `6` = Edge Feather. Returns `false` if `Zoom` is enabled so it falls back to effect mapping.
fn parse_ae_crop_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    motion: &mut MotionTransform,
) -> bool {
    let Some(params) = find_descendant(component, "Params") else {
        return true;
    };
    let mut left_val: Option<f64> = None;
    let mut top_val: Option<f64> = None;
    let mut right_val: Option<f64> = None;
    let mut bottom_val: Option<f64> = None;
    let mut feather_val: Option<f64> = None;
    let mut left_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut top_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut right_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut bottom_kfs: Vec<ScalarKeyframe> = Vec::new();

    for pref in params.children().filter(|n| n.has_tag_name("Param")) {
        let Some(p) = pref.attribute("ObjectRef").and_then(|id| by_id.get(id)).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        if pid == "5" {
            if let Some(raw) = child_text(p, "StartKeyframe")
                && parse_keyframe_bool(&raw) == Some(true)
            {
                return false;
            }
            continue;
        }
        if pid == "6" {
            if let Some(start_raw) = child_text(p, "StartKeyframe")
                && let Some(v) = parse_keyframe_scalar(&start_raw)
                && v.is_finite()
                && v > 1e-4
            {
                feather_val = Some(v);
            }
            continue;
        }
        if !matches!(pid.as_str(), "1" | "2" | "3" | "4") {
            continue;
        }
        if let Some(raw_kf) = child_text(p, "Keyframes").filter(|s| !s.trim().is_empty()) {
            let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
            for kf in &mut kfs {
                kf.value = kf.value.clamp(0.0, 100.0);
            }
            if let Some(first) = kfs.first() {
                match pid.as_str() {
                    "1" => {
                        left_val = Some(first.value);
                        if kfs.len() > 1 {
                            left_kfs = kfs;
                        }
                    }
                    "2" => {
                        top_val = Some(first.value);
                        if kfs.len() > 1 {
                            top_kfs = kfs;
                        }
                    }
                    "3" => {
                        right_val = Some(first.value);
                        if kfs.len() > 1 {
                            right_kfs = kfs;
                        }
                    }
                    "4" => {
                        bottom_val = Some(first.value);
                        if kfs.len() > 1 {
                            bottom_kfs = kfs;
                        }
                    }
                    _ => {}
                }
                continue;
            }
        }
        if let Some(start_raw) = child_text(p, "StartKeyframe")
            && let Some(v) = parse_keyframe_scalar(&start_raw)
        {
            let v = v.clamp(0.0, 100.0);
            match pid.as_str() {
                "1" => left_val = Some(v),
                "2" => top_val = Some(v),
                "3" => right_val = Some(v),
                "4" => bottom_val = Some(v),
                _ => {}
            }
        }
    }

    if let Some(v) = left_val.filter(|v| *v > 1e-4) {
        motion.crop_left = motion.crop_left.max(v);
    }
    if let Some(v) = top_val.filter(|v| *v > 1e-4) {
        motion.crop_top = motion.crop_top.max(v);
    }
    if let Some(v) = right_val.filter(|v| *v > 1e-4) {
        motion.crop_right = motion.crop_right.max(v);
    }
    if let Some(v) = bottom_val.filter(|v| *v > 1e-4) {
        motion.crop_bottom = motion.crop_bottom.max(v);
    }
    if let Some(v) = feather_val.filter(|v| v.is_finite() && *v > 0.0) {
        motion.crop_softness = -(v.clamp(0.0, 100.0));
    }
    if !left_kfs.is_empty() {
        motion.crop_left_keyframes = left_kfs;
        motion.has_keyframes = true;
    }
    if !top_kfs.is_empty() {
        motion.crop_top_keyframes = top_kfs;
        motion.has_keyframes = true;
    }
    if !right_kfs.is_empty() {
        motion.crop_right_keyframes = right_kfs;
        motion.has_keyframes = true;
    }
    if !bottom_kfs.is_empty() {
        motion.crop_bottom_keyframes = bottom_kfs;
        motion.has_keyframes = true;
    }
    true
}

/// Parse Premiere Pro's Distort -> Transform effect (`AE.ADBE Geometry2`) on Adjustment Layers
/// into `MotionTransform` (plus optional non-100% / animated Opacity):
/// `1` = Anchor Point, `2` = Position, `11` = Uniform Scale (displayed at Index 2),
/// `3` = Scale / Scale Height, `4` = Scale Width, `5` = Skew, `6` = Skew Axis,
/// `7` = Rotation, `8` = Opacity, `9` = Use Composition's Shutter Angle,
/// `10` = Shutter Angle, `12` = Sampling.
fn parse_geometry2_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    motion: &mut MotionTransform,
) -> Option<(f64, Vec<ScalarKeyframe>)> {
    let params_sec = find_descendant(component, "Params")?;
    let mut scale_h: Option<f64> = None;
    let mut scale_w: Option<f64> = None;
    let mut uniform_scale: Option<bool> = None;
    let mut scale_h_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut scale_w_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut geom_opacity: Option<f64> = None;
    let mut geom_opacity_kfs: Vec<ScalarKeyframe> = Vec::new();

    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        let is_tv = child_text(p, "IsTimeVarying")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if is_tv || !raw_kf.trim().is_empty() {
            motion.has_keyframes = true;
        }

        let mut parsed_from_kf = false;
        if !raw_kf.trim().is_empty() {
            match pid.as_str() {
                "1" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: kf.y - 0.5,
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.anchor_x = first.x;
                        motion.anchor_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.anchor_keyframes = kfs;
                    }
                }
                "2" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: -(kf.y - 0.5),
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.position_x = first.x;
                        motion.position_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.position_keyframes = kfs;
                    }
                }
                "3" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_h = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_h_kfs = kfs;
                    }
                }
                "4" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_w = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_w_kfs = kfs;
                    }
                }
                "7" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        motion.rotation = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.rotation_keyframes = kfs;
                    }
                }
                "8" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        geom_opacity = Some(first.value.clamp(0.0, 100.0));
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        geom_opacity_kfs = kfs;
                    }
                }
                _ => {}
            }
        }
        if parsed_from_kf {
            continue;
        }
        let Some(start_raw) = child_text(p, "StartKeyframe") else {
            continue;
        };
        let val_part = start_raw.split(',').nth(1).unwrap_or("").trim();
        match pid.as_str() {
            "1" => {
                if motion.anchor_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.anchor_x = coords[0] - 0.5;
                        motion.anchor_y = coords[1] - 0.5;
                    }
                }
            }
            "2" => {
                if motion.position_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.position_x = coords[0] - 0.5;
                        motion.position_y = -(coords[1] - 0.5);
                    }
                }
            }
            "11" => {
                if let Some(u) = parse_keyframe_bool(&start_raw) {
                    uniform_scale = Some(u);
                }
            }
            "3" => {
                if scale_h.is_none()
                    && let Some(s) = parse_keyframe_scalar(&start_raw)
                {
                    scale_h = Some(s);
                }
            }
            "4" => {
                if scale_w.is_none()
                    && let Some(sw) = parse_keyframe_scalar(&start_raw)
                {
                    scale_w = Some(sw);
                }
            }
            "7" => {
                if motion.rotation_keyframes.is_empty()
                    && let Some(r) = parse_keyframe_scalar(&start_raw)
                {
                    motion.rotation = r;
                }
            }
            "8" => {
                if geom_opacity.is_none()
                    && let Some(op) = parse_keyframe_scalar(&start_raw)
                {
                    geom_opacity = Some(op.clamp(0.0, 100.0));
                }
            }
            _ => {}
        }
    }

    if uniform_scale == Some(false) {
        let sx = scale_w.or(scale_h).unwrap_or(motion.scale);
        let sy = scale_h.unwrap_or(sx);
        motion.scale = sx;
        motion.scale_y = ((sx - sy).abs() > 1e-4).then_some(sy);
        if !scale_w_kfs.is_empty() {
            motion.scale_keyframes = scale_w_kfs;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_y_keyframes = scale_h_kfs;
        }
    } else {
        if let Some(s) = scale_h {
            motion.scale = s;
            motion.scale_y = None;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_keyframes = scale_h_kfs;
        }
    }

    if !geom_opacity_kfs.is_empty() || geom_opacity.is_some_and(|op| op < 99.999) {
        Some((geom_opacity.unwrap_or(100.0), geom_opacity_kfs))
    } else {
        None
    }
}

struct NativePremiereTimeRemap {
    speed_percent: f64,
    reversed: bool,
    speed_keyframes: Vec<SpeedKeyframe>,
    source_min_sec: f64,
    source_max_sec: f64,
    media_dur_sec: f64,
}

/// Parse Premiere Pro's native `<Clip><TimeRemapping ObjectRef="..."/>` (`<TimeRemapping>` ->
/// `<TimeComponentParam><Keyframes>`) and compose it with `<Clip><InPoint>`, `<OutPoint>`,
/// `<PlaybackSpeed>`, and `<PlayBackwards>`.
///
/// Premiere's `<TimeComponentParam><Keyframes>` stores `u_ticks,source_sec,ktype,0,0,0,0,0` where:
/// - `u_ticks / 254_016_000_000` is the remap-domain time `u` (seconds) spanning `[0, U_max]`
/// - `source_sec` is the source media timestamp (seconds) spanning `[0, UpperBound]`
/// - `ktype == 6` is a sharp linear corner knot
/// - `ktype == 7` followed by `ktype == 8` is a split speed-ramp ease transition `[u_a, u_b]`
///   whose incoming/outgoing tangent lines intersect at the exact midpoint `u_mid = (u_a + u_b) / 2`
///   with symmetric ease duration `half = (u_b - u_a) / 2`.
///
/// `<Clip><InPoint>` and `<OutPoint>` trim the curve in `u`-space, and static `<PlaybackSpeed>` /
/// `<PlayBackwards>` step through `[InPoint, OutPoint]` forward (`u(t) = u_in + t * s`) or
/// backward (`u(t) = u_out - t * s`).
#[allow(clippy::too_many_arguments)]
fn parse_native_clip_time_remapping(
    tr_node: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    raw_in_ticks: Option<i64>,
    raw_out_ticks: Option<i64>,
    source_in_frame: i64,
    source_fps: Rational,
    clip_dur_sec: f64,
    static_speed: f64,
    static_reversed: bool,
) -> Option<NativePremiereTimeRemap> {
    let kf_param = tr_node
        .children()
        .find(|n| n.has_tag_name("Keyframes"))
        .and_then(|r| resolve_node(r, by_id, by_uid))?;

    let media_dur_sec = child_text(kf_param, "UpperBound")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);

    let raw_kfs = child_text(kf_param, "Keyframes")?;
    let mut raw_pts: Vec<(f64, f64, i32)> = Vec::new();
    for seg in raw_kfs.split(';') {
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let ktype = parts
            .next()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(6);
        if let (Ok(u_ticks), Ok(src_sec)) =
            (t_str.trim().parse::<i64>(), v_str.trim().parse::<f64>())
            && src_sec.is_finite()
        {
            let u_sec = (u_ticks as f64) / (ADOBE_TICKS_PER_SECOND as f64);
            raw_pts.push((u_sec, src_sec, ktype));
        }
    }
    if raw_pts.len() < 2 {
        return None;
    }
    raw_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Reconstruct canonical corner knots from sharp (type 6) and split-ease (type 7 -> 8) keyframes.
    let mut knots: Vec<SpeedKeyframe> = Vec::with_capacity(raw_pts.len());
    let mut i = 0usize;
    while i < raw_pts.len() {
        let (u_a, s_a, kt_a) = raw_pts[i];
        if kt_a == 7 && i + 1 < raw_pts.len() && raw_pts[i + 1].2 == 8 {
            let (u_b, _s_b, _) = raw_pts[i + 1];
            let dt_ease = (u_b - u_a).max(0.0);
            let half = 0.5 * dt_ease;
            // Incoming segment slope before type-7 keyframe
            let s_in = if i > 0 {
                let (u_prev, s_prev, _) = raw_pts[i - 1];
                let du = u_a - u_prev;
                if du.abs() > 1e-6 {
                    (s_a - s_prev) / du
                } else {
                    1.0
                }
            } else {
                1.0
            };
            let u_mid = u_a + half;
            let s_mid = s_a + s_in * half;
            knots.push(SpeedKeyframe::eased(u_mid, s_mid, half, half));
            i += 2;
        } else {
            knots.push(SpeedKeyframe::linear(u_a, s_a));
            i += 1;
        }
    }
    if knots.len() < 2 {
        return None;
    }

    let ps = if static_speed.is_finite() && static_speed > 1e-5 {
        static_speed
    } else {
        1.0
    };
    let u_in = raw_in_ticks
        .map(|t| (t.max(0) as f64) / (ADOBE_TICKS_PER_SECOND as f64))
        .unwrap_or_else(|| (source_in_frame.max(0) as f64) / source_fps.as_f64().max(1.0));
    let u_span_from_clip = raw_out_ticks
        .zip(raw_in_ticks)
        .map(|(o, i_t)| (o.saturating_sub(i_t) as f64) / (ADOBE_TICKS_PER_SECOND as f64))
        .filter(|d| d.is_finite() && *d > 1e-4);
    let effective_u_dur = u_span_from_clip.unwrap_or(clip_dur_sec * ps);
    if effective_u_dur <= 1e-6 {
        return None;
    }

    let sliced = slice_speed_curve(&knots, u_in, effective_u_dur)?;
    let time_scale = clip_dur_sec / effective_u_dur;

    let (speed_percent, reversed, speed_keyframes) = if !static_reversed {
        let avg_spd = sliced.speed_percent / time_scale;
        let kfs: Vec<SpeedKeyframe> = sliced
            .speed_keyframes
            .into_iter()
            .map(|k| {
                SpeedKeyframe::eased(
                    k.timeline_sec * time_scale,
                    k.source_sec,
                    k.ease_in_sec * time_scale,
                    k.ease_out_sec * time_scale,
                )
            })
            .collect();
        (avg_spd, avg_spd < 0.0, kfs)
    } else {
        // Static PlayBackwards traverses u from u_out down to u_in as timeline tau goes 0 -> clip_dur_sec.
        let avg_spd = -sliced.speed_percent / time_scale;
        let kfs: Vec<SpeedKeyframe> = sliced
            .speed_keyframes
            .into_iter()
            .rev()
            .map(|k| {
                SpeedKeyframe::eased(
                    ((effective_u_dur - k.timeline_sec) * time_scale).clamp(0.0, clip_dur_sec),
                    k.source_sec,
                    k.ease_out_sec * time_scale,
                    k.ease_in_sec * time_scale,
                )
            })
            .collect();
        (avg_spd, avg_spd < 0.0, kfs)
    };

    Some(NativePremiereTimeRemap {
        speed_percent,
        reversed,
        speed_keyframes,
        source_min_sec: sliced.source_min_sec,
        source_max_sec: sliced.source_max_sec,
        media_dur_sec,
    })
}

/// Parse legacy/synthetic `AE.ADBE Time Remapping` component `Speed` keyframe curve into
/// canonical `(average_speed_percent, reversed, speed_keyframes)` mapping clip-local timeline seconds
/// to source media seconds.
#[allow(clippy::too_many_arguments)]
fn parse_time_remapping_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    clip_start_frame: i64,
    clip_end_frame: i64,
    source_in_frame: i64,
    source_in_ticks: Option<i64>,
    source_fps: Rational,
    seq_fps: Rational,
) -> Option<(f64, bool, Vec<SpeedKeyframe>)> {
    let params_sec = find_descendant(component, "Params")?;
    let fps_f = seq_fps.as_f64().max(1.0);
    let src_fps_f = if source_fps.num > 0 && source_fps.den > 0 {
        source_fps.as_f64()
    } else {
        fps_f
    };
    let clip_dur_sec = (clip_end_frame.saturating_sub(clip_start_frame).max(1) as f64) / fps_f;
    let start_ticks = seq_fps.frames_to_adobe_ticks(clip_start_frame.max(0));
    let end_ticks =
        seq_fps.frames_to_adobe_ticks(clip_end_frame.max(clip_start_frame.saturating_add(1)));
    let dur_ticks = end_ticks.saturating_sub(start_ticks).max(1);
    let in_ticks =
        source_in_ticks.unwrap_or_else(|| source_fps.frames_to_adobe_ticks(source_in_frame.max(0)));

    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name").unwrap_or_default();
        if pid != "1" && !pname.eq_ignore_ascii_case("speed") {
            continue;
        }

        let raw_kfs = child_text(p, "Keyframes").unwrap_or_default();
        let mut raw_points: Vec<(i64, f64)> = Vec::new();
        for seg in raw_kfs.split(';') {
            let trimmed = seg.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.split(',');
            let Some(t_str) = parts.next() else { continue };
            let Some(v_str) = parts.next() else { continue };
            if let (Ok(t_ticks), Ok(val)) =
                (t_str.trim().parse::<i64>(), v_str.trim().parse::<f64>())
                && val.is_finite()
            {
                raw_points.push((t_ticks, val));
            }
        }
        if raw_points.len() < 2 {
            continue;
        }
        raw_points.sort_by_key(|(t, _)| *t);
        raw_points.dedup_by_key(|(t, _)| *t);
        if raw_points.len() < 2 {
            continue;
        }

        // Determine whether values are stored as percentage (100 = 1x) or speed ratio (1.0 = 1x).
        let units = child_text(p, "UnitsString").unwrap_or_default();
        let upper_bound = child_text(p, "UpperBound")
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let values_are_percent = units.contains('%')
            || upper_bound >= 100.0
            || raw_points.iter().any(|(_, v)| v.abs() > 10.0);

        // Normalize timestamps to clip-local seconds (supporting 0-based clip-local,
        // timeline-domain [start_ticks, end_ticks], or source-domain [in_ticks, in_ticks+dur_ticks]).
        let first_t = raw_points[0].0;
        let last_t = raw_points.last().unwrap().0;
        let tol = ADOBE_TICKS_PER_SECOND / 2;
        let shift_ticks = if first_t >= 0 && last_t <= dur_ticks.saturating_add(tol) {
            0
        } else if start_ticks > 0
            && first_t >= start_ticks.saturating_sub(tol)
            && last_t <= end_ticks.saturating_add(tol)
        {
            start_ticks
        } else if in_ticks > 0
            && first_t >= in_ticks.saturating_sub(tol)
            && last_t <= in_ticks.saturating_add(dur_ticks).saturating_add(tol)
        {
            in_ticks
        } else if (first_t as f64 / ADOBE_TICKS_PER_SECOND as f64) > clip_dur_sec * 0.99 {
            first_t
        } else {
            0
        };

        let mut speed_pts: Vec<(f64, f64)> = raw_points
            .into_iter()
            .map(|(t, v)| {
                let t_sec = (t.saturating_sub(shift_ticks) as f64 / ADOBE_TICKS_PER_SECOND as f64)
                    .clamp(0.0, clip_dur_sec);
                let spd_pct = if values_are_percent { v } else { v * 100.0 };
                (t_sec, spd_pct)
            })
            .collect();

        // Ensure endpoints cover [0.0, clip_dur_sec].
        if speed_pts[0].0 > 1e-4 {
            let first_spd = speed_pts[0].1;
            speed_pts.insert(0, (0.0, first_spd));
        }
        if let Some(&(last_sec, last_spd)) = speed_pts.last()
            && clip_dur_sec - last_sec > 1e-4
        {
            speed_pts.push((clip_dur_sec, last_spd));
        }

        // Integrate piecewise-linear speed(t) -> source_sec(t) starting at clip source in-point.
        let mut cur_src_sec = if let Some(in_t) = source_in_ticks {
            (in_t.max(0) as f64) / (ADOBE_TICKS_PER_SECOND as f64)
        } else {
            (source_in_frame.max(0) as f64) / src_fps_f
        };
        let mut curve: Vec<SpeedKeyframe> = Vec::with_capacity(speed_pts.len());
        curve.push(SpeedKeyframe::linear(speed_pts[0].0, cur_src_sec));

        for win in speed_pts.windows(2) {
            let (t0, s0) = win[0];
            let (t1, s1) = win[1];
            let dt = (t1 - t0).max(0.0);
            // Step speed transitions (e.g. 1-tick hold pairs) switch speed instantaneously
            // without emitting a duplicate timestamp into the canonical curve.
            if dt < 1e-6 {
                continue;
            }
            if (s1 - s0).abs() > 1.0 {
                // Subdivide sloped speed ramps parabolically so acceleration/deceleration curves
                // don't collapse to flat constant-speed chords.
                let steps = 4usize;
                for step in 1..=steps {
                    let u = (step as f64) / (steps as f64);
                    let seg_t = t0 + u * dt;
                    let seg_src = cur_src_sec + (u * dt) * (s0 + 0.5 * u * (s1 - s0)) / 100.0;
                    curve.push(SpeedKeyframe::linear(seg_t, seg_src));
                }
                cur_src_sec += dt * 0.5 * (s0 + s1) / 100.0;
            } else {
                let avg_ratio = 0.5 * (s0 + s1) / 100.0;
                cur_src_sec += dt * avg_ratio;
                curve.push(SpeedKeyframe::linear(t1, cur_src_sec));
            }
        }

        let total_dt = (curve.last().unwrap().timeline_sec - curve[0].timeline_sec).max(1e-6);
        let total_dv = curve.last().unwrap().source_sec - curve[0].source_sec;
        let avg_speed = (total_dv / total_dt) * 100.0;
        let reversed = avg_speed < 0.0;
        let kfs = if curve.len() > 2 { curve } else { Vec::new() };
        return Some((avg_speed, reversed, kfs));
    }

    None
}

fn extract_effect_params(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
) -> Vec<EffectParameter> {
    let mut out = Vec::new();
    let Some(params_sec) = find_descendant(component, "Params") else {
        return out;
    };
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let id = child_text(p, "ParameterID").unwrap_or_default();
        let name = child_text(p, "Name").unwrap_or_else(|| format!("Param {id}"));
        let value = child_text(p, "StartKeyframe")
            .and_then(|raw| raw.split(',').nth(1).map(|v| v.trim().to_string()))
            .unwrap_or_default();
        let is_animated = child_text(p, "IsTimeVarying")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
            || child_text(p, "Keyframes")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
        out.push(EffectParameter {
            id,
            name,
            value,
            is_animated,
        });
    }
    out
}

fn classify_effect_category(lower_match: &str, kind: TrackKind) -> EffectCategory {
    if kind == TrackKind::Audio {
        return EffectCategory::Audio;
    }
    if lower_match.contains("blur") {
        EffectCategory::Blur
    } else if lower_match.contains("stabiliz") {
        EffectCategory::Stabilization
    } else if lower_match.contains("key") {
        EffectCategory::Keying
    } else if lower_match.contains("crop")
        || lower_match.contains("transform")
        || lower_match.contains("flip")
    {
        EffectCategory::Transform
    } else if lower_match.contains("color")
        || lower_match.contains("tint")
        || lower_match.contains("lumetri")
    {
        EffectCategory::Color
    } else if lower_match.contains("sharpen")
        || lower_match.contains("noise")
        || lower_match.contains("grain")
    {
        EffectCategory::Stylize
    } else if lower_match.contains("pin")
        || lower_match.contains("warp")
        || lower_match.contains("distort")
    {
        EffectCategory::Distort
    } else if lower_match.contains("text")
        || lower_match.contains("graphic")
        || lower_match.contains("mogrt")
    {
        EffectCategory::Title
    } else if lower_match.contains("dissolve") || lower_match.contains("morph") {
        EffectCategory::Transition
    } else {
        EffectCategory::Plugin
    }
}

fn parse_marker_owner(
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

fn extract_premiere_marker_color(details: &serde_json::Value) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ticks_handles_trimmed_clips_with_off_clip_keyframes() {
        let t = ADOBE_TICKS_PER_SECOND;
        // Tail-trimmed: timeline [0..10s], source [5..15s], keyframes at source [5s, 10s, 16s]
        let ctx_tail = PremiereKeyframeCtx {
            start_ticks: 0,
            end_ticks: 10 * t,
            in_ticks: 5 * t,
            out_ticks: 15 * t,
            speed_factor: 1.0,
            clip_dur_sec: 10.0,
        };
        let (origin, is_tl) = ctx_tail.normalize_ticks(&[5 * t, 10 * t, 16 * t]);
        assert_eq!((origin, is_tl), (5 * t, false));
        assert!((ctx_tail.ticks_to_local_sec(5 * t, origin, is_tl) - 0.0).abs() < 1e-6);
        assert!((ctx_tail.ticks_to_local_sec(10 * t, origin, is_tl) - 5.0).abs() < 1e-6);

        // Head-trimmed: timeline [0..10s], source [20..30s], keyframes at source [18s, 25s, 28s]
        let ctx_head = PremiereKeyframeCtx {
            start_ticks: 0,
            end_ticks: 10 * t,
            in_ticks: 20 * t,
            out_ticks: 30 * t,
            speed_factor: 1.0,
            clip_dur_sec: 10.0,
        };
        let (origin_h, is_tl_h) = ctx_head.normalize_ticks(&[18 * t, 25 * t, 28 * t]);
        assert_eq!((origin_h, is_tl_h), (20 * t, false));
        assert!((ctx_head.ticks_to_local_sec(25 * t, origin_h, is_tl_h) - 5.0).abs() < 1e-6);
        assert!((ctx_head.ticks_to_local_sec(28 * t, origin_h, is_tl_h) - 8.0).abs() < 1e-6);

        // 0-based local keyframes [0s, 5s, 10s] must still remain 0-based
        let (origin_local, is_tl_local) = ctx_tail.normalize_ticks(&[0, 5 * t, 10 * t]);
        assert_eq!((origin_local, is_tl_local), (0, false));
    }
}
