pub(crate) mod filters;
pub(crate) mod keyframes;
pub(crate) mod producers;
pub(crate) mod profile;
mod subtitles;
pub(crate) mod timeline;

#[cfg(test)]
#[cfg(test)]
pub(super) use subtitles::parse_ass_subtitles;

use keyframes::{default_guide_colors, parse_guide_categories, parse_markers_json};
use nle_core::{
    ColorConfig, Marker, MarkerScope, MediaAsset, NleError, NleFormat, NleResult, Project,
    ProjectBin, ProjectReader, Sequence,
};
use producers::{ProducerInfo, parse_producer_node, register_media_asset};
use profile::{get_prop, parse_profile};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use timeline::{identify_sequence_tractors, parse_sequence_tractor};

pub struct KdenliveReader;

impl ProjectReader for KdenliveReader {
    fn format(&self) -> NleFormat {
        NleFormat::Kdenlive
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_kdenlive_file(path)
    }
}

/// Read a Kdenlive (`.kdenlive` MLT XML) project file from disk into the canonical `Project` IR.
/// Also resolves companion `.ass` / `.srt` subtitle sidecar files when referenced.
pub fn read_kdenlive_file(path: &Path) -> NleResult<Project> {
    let xml = crate::read_file_string_bounded(path, ".kdenlive file")?;
    let default_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Kdenlive Project");
    let mut project = parse_kdenlive_str_with_base(&xml, default_name, Some(path))?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

/// Parse a Kdenlive MLT XML document string into the canonical `Project` IR.
pub fn parse_kdenlive_str(xml: &str, default_name: &str) -> NleResult<Project> {
    parse_kdenlive_str_with_base(xml, default_name, None)
}

pub(crate) fn parse_kdenlive_str_with_base(
    xml: &str,
    default_name: &str,
    project_file_path: Option<&Path>,
) -> NleResult<Project> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml)?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
        .map_err(|e| NleError::Xml(format!("Invalid Kdenlive MLT XML document: {e}")))?;

    let root = doc.root_element();
    if root.tag_name().name() != "mlt" {
        return Err(NleError::InvalidFormat(format!(
            "Expected root <mlt> element for Kdenlive project, found <{}>",
            root.tag_name().name()
        )));
    }

    let mlt_root_dir = root
        .attribute("root")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mlt_version = root.attribute("version").unwrap_or("").to_string();

    // ── 1. Parse <profile> ───────────────────────────────────────────────────
    let profile = parse_profile(root);

    // ── 2. Index top-level <producer>, <chain>, <playlist>, <tractor> ────────
    let mut producers: HashMap<String, ProducerInfo> = HashMap::new();
    let mut playlists: HashMap<String, Node<'_, '_>> = HashMap::new();
    let mut tractors: HashMap<String, Node<'_, '_>> = HashMap::new();
    let mut tractor_order: Vec<String> = Vec::new();

    for child in root.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "producer" | "chain" => {
                if let Some(id) = child.attribute("id") {
                    let info = parse_producer_node(
                        child,
                        profile.frame_rate,
                        mlt_root_dir.as_deref(),
                        project_file_path.and_then(Path::parent),
                    );
                    producers.insert(id.to_string(), info);
                }
            }
            "playlist" => {
                if let Some(id) = child.attribute("id") {
                    playlists.insert(id.to_string(), child);
                }
            }
            "tractor" => {
                if let Some(id) = child.attribute("id") {
                    tractors.insert(id.to_string(), child);
                    tractor_order.push(id.to_string());
                }
            }
            _ => {}
        }
    }

    // ── 3. Parse main_bin properties, folders, guide categories, bin entries ─
    let main_bin = playlists.get("main_bin").copied().or_else(|| {
        root.attribute("producer")
            .and_then(|p| playlists.get(p).copied())
    });

    let mut project_metadata: BTreeMap<String, String> = BTreeMap::new();
    if !mlt_version.is_empty() {
        project_metadata.insert("mlt_version".into(), mlt_version);
    }
    if !profile.description.is_empty() {
        project_metadata.insert("kdenlive_profile".into(), profile.description.clone());
    }

    let mut guide_colors: HashMap<i64, String> = default_guide_colors();
    let mut bins_map: BTreeMap<String, ProjectBin> = BTreeMap::new();
    let mut sequence_folder_id: Option<String> = None;
    let mut active_timeline_uuid: Option<String> = None;
    let mut open_sequence_uuids: Vec<String> = Vec::new();
    let mut main_bin_entry_ids: Vec<String> = Vec::new();
    let mut doc_guides_json: Option<String> = None;
    let mut doc_audio_channels: u32 = 2;

    if let Some(bin_node) = main_bin {
        for prop in bin_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("property"))
        {
            let Some(name) = prop.attribute("name") else {
                continue;
            };
            let val = prop.text().unwrap_or("").trim();
            if name == "kdenlive:docproperties.kdenliveversion" && !val.is_empty() {
                project_metadata.insert("kdenlive_version".into(), val.to_string());
            } else if name == "kdenlive:docproperties.version" && !val.is_empty() {
                project_metadata.insert("kdenlive_doc_version".into(), val.to_string());
            } else if name == "kdenlive:docproperties.patchversion" && !val.is_empty() {
                project_metadata.insert("kdenlive_doc_patchversion".into(), val.to_string());
            } else if name == "kdenlive:docproperties.audioChannels" {
                if let Ok(ch) = val.parse::<u32>()
                    && ch > 0
                {
                    doc_audio_channels = ch;
                }
            } else if name == "kdenlive:sequenceFolder" && !val.is_empty() {
                sequence_folder_id = Some(val.to_string());
            } else if name == "kdenlive:docproperties.activetimeline" && !val.is_empty() {
                active_timeline_uuid = Some(val.to_string());
            } else if name == "kdenlive:docproperties.opensequences" && !val.is_empty() {
                open_sequence_uuids = val
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            } else if name == "kdenlive:docproperties.guides" && !val.is_empty() {
                doc_guides_json = Some(val.to_string());
            } else if name == "kdenlive:docproperties.guidesCategories" && !val.is_empty() {
                parse_guide_categories(val, &mut guide_colors);
            } else if let Some(rest) = name.strip_prefix("kdenlive:folder.")
                && let Some((parent_raw, folder_id)) = rest.split_once('.')
            {
                let parent_id = if parent_raw == "-1" || parent_raw.is_empty() {
                    None
                } else {
                    Some(parent_raw.to_string())
                };
                bins_map.insert(
                    folder_id.to_string(),
                    ProjectBin {
                        id: folder_id.to_string(),
                        name: if val.is_empty() {
                            format!("Folder {folder_id}")
                        } else {
                            val.to_string()
                        },
                        parent_id,
                        media_paths: Vec::new(),
                        sequence_ids: Vec::new(),
                        label_name: None,
                        label_preset_index: None,
                        metadata: BTreeMap::new(),
                        custom_metadata: BTreeMap::new(),
                    },
                );
            }
        }

        for entry in bin_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("entry"))
        {
            if let Some(pid) = entry.attribute("producer") {
                main_bin_entry_ids.push(pid.to_string());
            }
        }
    }

    // ── 4. Identify Sequence Tractors (modern multi-seq & legacy single-seq) ─
    let seq_tractor_ids = identify_sequence_tractors(
        &tractors,
        &tractor_order,
        &producers,
        &main_bin_entry_ids,
        active_timeline_uuid.as_deref(),
    );
    let seq_tractor_id_set: HashSet<String> = seq_tractor_ids.iter().cloned().collect();

    // Map tractor id -> canonical sequence id (kdenlive:uuid or tractor id)
    let mut seq_id_by_tractor: HashMap<String, String> = HashMap::new();
    let mut seq_name_by_tractor: HashMap<String, String> = HashMap::new();
    for (idx, tid) in seq_tractor_ids.iter().enumerate() {
        let tnode = tractors[tid];
        let sid = get_prop(tnode, "kdenlive:uuid")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tid.clone());
        let sname = get_prop(tnode, "kdenlive:clipname")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if seq_tractor_ids.len() == 1 {
                    default_name.to_string()
                } else {
                    format!("Sequence {}", idx + 1)
                }
            });
        seq_id_by_tractor.insert(tid.clone(), sid);
        seq_name_by_tractor.insert(tid.clone(), sname);
    }

    // ── 5. Build deduplicated MediaAssets from main_bin first, then timeline ─
    let mut media_assets: Vec<MediaAsset> = Vec::new();
    let mut asset_id_by_kdenlive_id: HashMap<String, String> = HashMap::new();
    let mut asset_id_by_path: HashMap<String, String> = HashMap::new();
    let mut bin_markers_by_kdenlive_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut bin_tags_by_kdenlive_id: HashMap<String, String> = HashMap::new();
    let mut bin_folder_by_kdenlive_id: HashMap<String, String> = HashMap::new();

    for pid in &main_bin_entry_ids {
        let Some(pinfo) = producers.get(pid) else {
            continue;
        };
        if !pinfo.bin_markers_raw.is_empty()
            && let Some(kid) = &pinfo.kdenlive_id
        {
            let parsed_markers =
                parse_markers_json(&pinfo.bin_markers_raw, &guide_colors, MarkerScope::Clip);
            bin_markers_by_kdenlive_id
                .entry(kid.clone())
                .or_default()
                .extend(parsed_markers);
        }
        if let (Some(kid), Some(tag_color)) = (&pinfo.kdenlive_id, &pinfo.tag_color) {
            bin_tags_by_kdenlive_id.insert(kid.clone(), tag_color.clone());
        }
        if let (Some(kid), Some(fid)) = (&pinfo.kdenlive_id, &pinfo.folder_id)
            && fid != "-1"
        {
            bin_folder_by_kdenlive_id.insert(kid.clone(), fid.clone());
        }
        if !pinfo.is_real_media() {
            continue;
        }
        let asset_id = register_media_asset(
            pinfo,
            profile.frame_rate,
            &mut media_assets,
            &mut asset_id_by_kdenlive_id,
            &mut asset_id_by_path,
        );
        let _ = asset_id;
        if let Some(fid) = &pinfo.folder_id
            && let Some(bin) = bins_map.get_mut(fid)
            && !pinfo.resolved_path.is_empty()
            && !bin.media_paths.contains(&pinfo.resolved_path)
        {
            bin.media_paths.push(pinfo.resolved_path.clone());
        }
    }

    // Also harvest clip markers and tag colors from any non-main_bin producer that has them
    for pinfo in producers.values() {
        if !pinfo.bin_markers_raw.is_empty()
            && let Some(kid) = &pinfo.kdenlive_id
            && !bin_markers_by_kdenlive_id.contains_key(kid)
        {
            let parsed_markers =
                parse_markers_json(&pinfo.bin_markers_raw, &guide_colors, MarkerScope::Clip);
            if !parsed_markers.is_empty() {
                bin_markers_by_kdenlive_id.insert(kid.clone(), parsed_markers);
            }
        }
        if let (Some(kid), Some(tag_color)) = (&pinfo.kdenlive_id, &pinfo.tag_color)
            && !bin_tags_by_kdenlive_id.contains_key(kid)
        {
            bin_tags_by_kdenlive_id.insert(kid.clone(), tag_color.clone());
        }
    }

    // ── 6. Parse each Sequence Tractor ───────────────────────────────────────
    let mut sequences: Vec<Sequence> = Vec::new();
    let mut next_clip_uid = 1usize;

    for tid in &seq_tractor_ids {
        let tnode = tractors[tid];
        let seq_id = seq_id_by_tractor[tid].clone();
        let seq_name = seq_name_by_tractor[tid].clone();

        if let Some(fid) = get_prop(tnode, "kdenlive:folderid")
            && let Some(bin) = bins_map.get_mut(&fid)
            && !bin.sequence_ids.contains(&seq_id)
        {
            bin.sequence_ids.push(seq_id.clone());
        }

        let seq = parse_sequence_tractor(
            tnode,
            &seq_id,
            &seq_name,
            &profile,
            doc_audio_channels,
            &producers,
            &playlists,
            &tractors,
            &seq_tractor_id_set,
            &seq_id_by_tractor,
            &seq_name_by_tractor,
            &guide_colors,
            doc_guides_json.as_deref(),
            &bin_markers_by_kdenlive_id,
            &bin_tags_by_kdenlive_id,
            &mut media_assets,
            &mut asset_id_by_kdenlive_id,
            &mut asset_id_by_path,
            mlt_root_dir.as_deref(),
            project_file_path,
            &mut next_clip_uid,
        );
        sequences.push(seq);
    }

    // Drop the default auto-generated empty "Sequences" bin if it contains no media and no user sub-bins
    let bins: Vec<ProjectBin> = bins_map
        .into_values()
        .filter(|b| {
            let is_auto_seq_folder = sequence_folder_id.as_deref() == Some(b.id.as_str());
            !(is_auto_seq_folder && b.media_paths.is_empty() && sequences.len() <= 1)
        })
        .collect();

    let color_config = ColorConfig {
        working_space: profile.color_space.clone(),
        output_space: profile.color_space.clone(),
    };

    let mut project = Project {
        name: default_name.to_string(),
        source_format: NleFormat::Kdenlive,
        source_path: None,
        color_config,
        scale_to_frame_size: true,
        bins,
        media_assets,
        sequences,
        metadata: project_metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };
    if !open_sequence_uuids.is_empty() {
        project.set_open_sequence_ids(&open_sequence_uuids);
    }
    if let Some(active) = active_timeline_uuid.as_deref() {
        project.set_active_sequence_id(Some(active));
    }
    Ok(project)
}

