mod clips;
mod context;
mod effects;
mod keyframes;
mod resources;
mod spine;
mod tracks;

use context::{MediaDef, ParseContext};
use nle_core::{
    ColorConfig, MediaAsset, NleError, NleFormat, NleResult, Project, ProjectBin, ProjectReader,
    Sequence, file_url_to_path,
};
use roxmltree::Document;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub struct FcpXmlReader;

impl ProjectReader for FcpXmlReader {
    fn format(&self) -> NleFormat {
        NleFormat::FinalCutPro
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_fcpxml_file(path)
    }
}

/// Read a Final Cut Pro `.fcpxml` file or `.fcpxmld` bundle directory into the canonical `Project` IR.
pub fn read_fcpxml_file(path: &Path) -> NleResult<Project> {
    let (xml_path, default_name) = resolve_fcpxml_input(path)?;
    let xml = crate::read_file_string_bounded(&xml_path, ".fcpxml file")?;
    let mut project = parse_fcpxml_str(&xml, &default_name)?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

fn resolve_fcpxml_input(path: &Path) -> NleResult<(PathBuf, String)> {
    if path.is_dir() {
        let default_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Final Cut Pro Project")
            .to_string();

        let info = path.join("Info.fcpxml");
        if info.is_file() {
            return Ok((info, default_name));
        }
        // Fallback: first *.fcpxml inside the bundle directory
        if let Ok(entries) = fs::read_dir(path) {
            let mut candidates: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|de| de.path()))
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("fcpxml"))
                            .unwrap_or(false)
                })
                .collect();
            candidates.sort();
            if let Some(first) = candidates.into_iter().next() {
                return Ok((first, default_name));
            }
        }
        return Err(NleError::InvalidFormat(format!(
            "No Info.fcpxml found inside bundle '{}'",
            path.display()
        )));
    }

    // If pointing directly at `SomeBundle.fcpxmld/Info.fcpxml`, name after the bundle.
    let default_name = if path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|n| n.eq_ignore_ascii_case("Info.fcpxml"))
        .unwrap_or(false)
    {
        path.parent()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Final Cut Pro Project")
            .to_string()
    } else {
        path.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Final Cut Pro Project")
            .to_string()
    };

    Ok((path.to_path_buf(), default_name))
}

/// Parse an FCPXML (1.8–1.13+) document string into the canonical `Project` IR.
pub fn parse_fcpxml_str(xml: &str, default_name: &str) -> NleResult<Project> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml)?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
        .map_err(|e| NleError::Xml(format!("Invalid FCPXML document: {e}")))?;

    let root = doc.root_element();
    if root.tag_name().name() != "fcpxml" {
        return Err(NleError::InvalidFormat(format!(
            "Expected root <fcpxml> element, found <{}>",
            root.tag_name().name()
        )));
    }

    let version = root.attribute("version").unwrap_or("1.11").to_string();

    let mut ctx = ParseContext::new();

    // 1. Parse <resources> (formats, assets, effects, and compound/multicam <media> definitions)
    if let Some(res_node) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("resources"))
    {
        ctx.parse_resources(res_node);
    }

    // 2. Parse <library>, <event>, and/or standalone <project>
    let mut project_name = default_name.to_string();
    let mut bins: Vec<ProjectBin> = Vec::new();
    let mut sequences: Vec<Sequence> = Vec::new();

    if let Some(lib) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("library"))
    {
        if let Some(loc) = lib.attribute("location") {
            let p = file_url_to_path(loc);
            if let Some(stem) = Path::new(&p)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                && (project_name.is_empty() || project_name == "Info")
            {
                project_name = stem.to_string();
            }
        }
        for ev in lib
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("event"))
        {
            ctx.parse_event(ev, &mut bins, &mut sequences);
        }
    }

    // Standalone <event> elements at root
    for ev in root
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("event"))
    {
        ctx.parse_event(ev, &mut bins, &mut sequences);
    }

    // Standalone <project> elements at root
    for proj in root
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("project"))
    {
        if let Some(seq) = ctx.parse_project_node(proj) {
            if project_name.is_empty() || project_name == "Final Cut Pro Project" {
                project_name = seq.name.clone();
            }
            sequences.push(seq);
        }
    }

    // Append compound & multicam sequences from <resources><media> so Resolve/Premiere writers
    // can resolve every CompoundClip / MulticamClip reference.
    let mut existing_seq_ids: HashSet<String> = sequences.iter().map(|s| s.id.clone()).collect();
    for mdef in ctx.media_defs.values() {
        let seq = match mdef {
            MediaDef::Compound(s) => s,
            MediaDef::Multicam { seq, .. } => seq,
        };
        if existing_seq_ids.insert(seq.id.clone()) {
            sequences.push(seq.clone());
        }
    }

    // Build Project.media_assets from parsed <asset> resources (preserving insertion order via sorted key or order vec)
    let mut media_assets: Vec<MediaAsset> = Vec::new();
    for aid in &ctx.asset_order {
        if let Some(a) = ctx.assets.get(aid) {
            media_assets.push(a.to_media_asset(&ctx.formats));
        }
    }

    // Derive ColorConfig from the primary sequence's format (deterministic), falling back to format order
    let mut color_config = ColorConfig::default();
    if let Some(cs) = ctx.primary_color_space.clone() {
        color_config.working_space = Some(cs.clone());
        color_config.output_space = Some(cs);
    } else {
        for fid in &ctx.format_order {
            if let Some(cs) = ctx.formats.get(fid).and_then(|f| f.color_space.clone()) {
                color_config.working_space = Some(cs.clone());
                color_config.output_space = Some(cs);
                break;
            }
        }
    }

    // Backfill source dimensions for nested/compound/multicam clips from their target sequence.
    let seq_dims: HashMap<String, (u32, u32)> = sequences
        .iter()
        .map(|s| (s.id.clone(), (s.width, s.height)))
        .collect();
    for seq in &mut sequences {
        for track in &mut seq.video_tracks {
            for clip in &mut track.clips {
                if clip.source_kind.is_nested_container()
                    && let Some(&(sw, sh)) = seq_dims.get(&clip.media_id)
                    && sw > 0
                    && sh > 0
                {
                    clip.source_width = sw;
                    clip.source_height = sh;
                }
            }
        }
    }

    let mut metadata = BTreeMap::new();
    metadata.insert("fcpxml_version".to_string(), version);

    Ok(Project {
        name: project_name,
        source_format: NleFormat::FinalCutPro,
        source_path: None,
        color_config,
        scale_to_frame_size: true,
        bins,
        media_assets,
        sequences,
        metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    })
}

