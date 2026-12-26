mod audio;
mod clips;
mod effects;
mod keyframes;
mod media;
mod retiming;
mod sequences;

use crate::lumetri::child_text;
use flate2::read::GzDecoder;
use nle_core::{
    ClipSourceKind, ColorConfig, MediaAsset, NleError, NleFormat, NleResult, Project,
    ProjectReader, SequenceKind,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::path::Path;

use self::audio::build_premiere_audio_layout_index;
use self::media::{
    extract_bins, extract_clip_project_item_metadata, extract_custom_metadata_schema,
    extract_link_groups, extract_media_asset,
};
use self::sequences::parse_sequence;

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
const SAFE_XML_OPTIONS: ParsingOptions = ParsingOptions {
    allow_dtd: false,
    nodes_limit: 4_000_000,
};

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
        if let Some(maps) = cpi_info.meta_by_id.get(&asset.id) {
            for (k, v) in &maps.std_meta {
                asset.metadata.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &maps.custom_meta {
                asset
                    .custom_metadata
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
        if !asset.path.is_empty()
            && let Some(maps) = cpi_info.meta_by_path.get(&asset.path)
        {
            for (k, v) in &maps.std_meta {
                asset.metadata.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &maps.custom_meta {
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
