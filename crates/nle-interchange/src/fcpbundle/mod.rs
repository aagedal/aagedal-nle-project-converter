pub mod bplist;
pub mod sqlite;

mod assets;
mod audio;
mod clips;
mod color;
mod effects;
mod graph;
mod masks;
mod multicam;
mod retiming;
mod timeline;
mod titles;

#[cfg(test)]
mod tests;

use assets::{
    read_event_assets_and_containers, read_library_role_map, read_standalone_subdir_containers,
};
use graph::{BundleAsset, BundleContainerDef};
use nle_core::{
    ColorConfig, Marker, MediaAsset, NleError, NleFormat, NleResult, Project, ProjectBin,
    ProjectReader, Sequence,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use timeline::read_project_sequence;
use uuid::Uuid;

pub struct FcpBundleReader;

impl ProjectReader for FcpBundleReader {
    fn format(&self) -> NleFormat {
        NleFormat::FinalCutPro
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_fcpbundle_file(path)
    }
}

/// Read a native Final Cut Pro library package (`.fcpbundle`) directly in pure Rust
/// by parsing its CoreData SQLite `CurrentVersion.fcpevent` databases and embedded
/// `NSKeyedArchiver` binary plists — without needing Final Cut Pro or FCPXML export.
pub fn read_fcpbundle_file(path: &Path) -> NleResult<Project> {
    if !path.is_dir() {
        return Err(NleError::InvalidFormat(format!(
            "Expected .fcpbundle package directory at '{}'",
            path.display()
        )));
    }

    let library_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Final Cut Pro Library")
        .to_string();

    let mut assets_by_id: HashMap<String, BundleAsset> = HashMap::new();
    let mut asset_order: Vec<String> = Vec::new();
    let mut containers_by_id: HashMap<String, BundleContainerDef> = HashMap::new();
    let mut container_seq_order: Vec<String> = Vec::new();
    let mut bins: Vec<ProjectBin> = Vec::new();
    let mut sequences: Vec<Sequence> = Vec::new();
    if !nle_core::local_media_probe_allowed(path) {
        return Err(NleError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Path '{}' is outside allowed media roots", path.display()),
        )));
    }
    let canon_bundle_root = fs::canonicalize(path)?;
    let within_bundle = |p: &Path| -> bool {
        fs::canonicalize(p).is_ok_and(|cp| cp.starts_with(&canon_bundle_root))
    };

    let mut primary_color_space: Option<String> = None;
    let role_map = read_library_role_map(path, &canon_bundle_root);

    // Discover Event folders inside the .fcpbundle (directories containing `CurrentVersion.fcpevent`,
    // skipping internal `__Trash`, `__Temp`, `.fcpcache`, `Motion Templates.localized`, etc.)
    let mut event_dirs: Vec<PathBuf> = fs::read_dir(path)?
        .filter_map(|e| e.ok().map(|de| de.path()))
        .filter(|p| {
            let db_path = p.join("CurrentVersion.fcpevent");
            p.is_dir()
                && !p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.starts_with('.') || n.starts_with("__") || n.ends_with(".localized"))
                    .unwrap_or(true)
                && db_path.is_file()
                && within_bundle(p)
                && within_bundle(&db_path)
        })
        .collect();
    event_dirs.sort();

    if event_dirs.is_empty() {
        return Err(NleError::InvalidFormat(format!(
            "No Final Cut Pro events (CurrentVersion.fcpevent) found in '{}'",
            path.display()
        )));
    }

    struct EventContext {
        event_name: String,
        bin_media_paths: Vec<String>,
        referenced_media_ids: Vec<String>,
        bin_seq_ids: Vec<String>,
        project_dirs: Vec<PathBuf>,
    }

    // Pass A: discover all Event assets + Event/subdir Compound & Multicam definitions
    // across every Event first so cross-event references resolve regardless of Event order.
    let mut event_contexts: Vec<EventContext> = Vec::with_capacity(event_dirs.len());
    let mut all_event_meta_by_id: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    let mut all_event_markers_by_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut all_event_marks_by_id: HashMap<String, (Option<i64>, Option<i64>)> = HashMap::new();
    for event_dir in &event_dirs {
        let event_name = event_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Event")
            .to_string();

        let event_db_path = event_dir.join("CurrentVersion.fcpevent");
        let ev_read = read_event_assets_and_containers(&event_db_path, event_dir, &role_map)?;
        for (mid, meta) in ev_read.meta_by_media_id {
            let entry = all_event_meta_by_id.entry(mid).or_default();
            for (k, v) in meta {
                if k == "Keywords" {
                    let existing = entry.entry(k).or_default();
                    for kw in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        if !existing
                            .split(',')
                            .any(|e| e.trim().eq_ignore_ascii_case(kw))
                        {
                            if !existing.is_empty() {
                                existing.push_str(", ");
                            }
                            existing.push_str(kw);
                        }
                    }
                } else {
                    entry.entry(k).or_insert(v);
                }
            }
        }
        for (mid, markers) in ev_read.markers_by_media_id {
            let entry = all_event_markers_by_id.entry(mid).or_default();
            for m in markers {
                let dup = entry
                    .iter()
                    .any(|e| e.frame == m.frame && e.name == m.name && e.comment == m.comment);
                if !dup {
                    entry.push(m);
                }
            }
        }
        for (mid, marks) in ev_read.marks_by_media_id {
            all_event_marks_by_id.entry(mid).or_insert(marks);
        }
        let mut bin_media_paths = Vec::new();
        for a in ev_read.assets {
            if !a.path.is_empty() && !bin_media_paths.contains(&a.path) {
                bin_media_paths.push(a.path.clone());
            }
            if !assets_by_id.contains_key(&a.id) {
                asset_order.push(a.id.clone());
            }
            assets_by_id.insert(a.id.clone(), a);
        }
        let mut bin_seq_ids = Vec::new();
        for (keys, def) in ev_read.containers {
            let sid = def.sequence().id.clone();
            if !bin_seq_ids.contains(&sid) {
                bin_seq_ids.push(sid.clone());
            }
            if !container_seq_order.contains(&sid) {
                container_seq_order.push(sid.clone());
            }
            for k in keys {
                if !k.is_empty() {
                    containers_by_id.insert(k, def.clone());
                }
            }
            containers_by_id.insert(sid, def);
        }

        // Discover Project / Compound / Multicam subdirectories inside this Event
        let mut project_dirs: Vec<PathBuf> = fs::read_dir(event_dir)?
            .filter_map(|e| e.ok().map(|de| de.path()))
            .filter(|p| {
                let db_path = p.join("CurrentVersion.fcpevent");
                p.is_dir()
                    && !p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(|n| {
                            n.starts_with('.')
                                || n.starts_with("__")
                                || matches!(
                                    n,
                                    "Original Media"
                                        | "Transcoded Media"
                                        | "Render Files"
                                        | "Analysis Files"
                                        | "Shared Items"
                                )
                        })
                        .unwrap_or(true)
                    && db_path.is_file()
                    && within_bundle(p)
                    && within_bundle(&db_path)
            })
            .collect();
        project_dirs.sort();

        // Register any standalone compound/multicam subdirectories before parsing project timelines.
        for proj_dir in &project_dirs {
            let fallback_name = proj_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled");
            let proj_db_path = proj_dir.join("CurrentVersion.fcpevent");
            if let Ok(extra_defs) = read_standalone_subdir_containers(
                &proj_db_path,
                fallback_name,
                &assets_by_id,
                &role_map,
            ) {
                for (keys, def) in extra_defs {
                    let sid = def.sequence().id.clone();
                    if !bin_seq_ids.contains(&sid) {
                        bin_seq_ids.push(sid.clone());
                    }
                    if !container_seq_order.contains(&sid) {
                        container_seq_order.push(sid.clone());
                    }
                    for k in keys {
                        if !k.is_empty() {
                            containers_by_id.insert(k, def.clone());
                        }
                    }
                    containers_by_id.insert(sid, def);
                }
            }
        }

        event_contexts.push(EventContext {
            event_name,
            bin_media_paths,
            referenced_media_ids: ev_read.referenced_media_ids,
            bin_seq_ids,
            project_dirs,
        });
    }

    // Merge FFAnchoredCollection & FFMediaRep metadata, source clip markers, and selection marks
    // collected across all events onto their resolved FFAsset entries, and include cross-event
    // referenced media in each event's bin.
    for (mid, meta) in all_event_meta_by_id {
        if let Some(asset) = assets_by_id.get_mut(&mid) {
            for (k, v) in meta {
                if k == "Keywords" {
                    let existing = asset.metadata.entry(k).or_default();
                    for kw in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        if !existing
                            .split(',')
                            .any(|e| e.trim().eq_ignore_ascii_case(kw))
                        {
                            if !existing.is_empty() {
                                existing.push_str(", ");
                            }
                            existing.push_str(kw);
                        }
                    }
                } else {
                    asset.metadata.entry(k).or_insert(v);
                }
            }
        }
    }
    for (mid, mut markers) in all_event_markers_by_id {
        if let Some(asset) = assets_by_id.get_mut(&mid) {
            markers.sort_by_key(|m| m.frame);
            for m in markers {
                let dup = asset
                    .markers
                    .iter()
                    .any(|e| e.frame == m.frame && e.name == m.name && e.comment == m.comment);
                if !dup {
                    asset.markers.push(m);
                }
            }
            asset.markers.sort_by_key(|m| m.frame);
        }
    }
    for (mid, (mi, mo)) in all_event_marks_by_id {
        if let Some(asset) = assets_by_id.get_mut(&mid) {
            if asset.mark_in.is_none() {
                asset.mark_in = mi;
            }
            if asset.mark_out.is_none() {
                asset.mark_out = mo;
            }
        }
    }
    for ctx in &mut event_contexts {
        for mid in &ctx.referenced_media_ids {
            if let Some(asset) = assets_by_id.get(mid)
                && !asset.path.is_empty()
                && !ctx.bin_media_paths.contains(&asset.path)
            {
                ctx.bin_media_paths.push(asset.path.clone());
            }
        }
    }

    // Pass B: read project timelines across all Events (resolving compound & multicam references).
    let mut seen_seq_ids: HashSet<String> = HashSet::new();
    for mut ctx in event_contexts {
        for proj_dir in &ctx.project_dirs {
            let proj_fallback_name = proj_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled Project");
            let proj_db_path = proj_dir.join("CurrentVersion.fcpevent");
            let mut inline_compounds = Vec::new();
            if let Ok(Some((mut seq, color_space))) = read_project_sequence(
                &proj_db_path,
                proj_fallback_name,
                &assets_by_id,
                &containers_by_id,
                &role_map,
                &mut inline_compounds,
            ) {
                if primary_color_space.is_none() {
                    primary_color_space = color_space;
                }
                // Duplicated projects inside an FCP event can share the same internal
                // FFAnchoredSequence identifier; guarantee a unique ID per timeline.
                if !seen_seq_ids.insert(seq.id.clone()) {
                    seq.id = Uuid::new_v4().to_string();
                    seen_seq_ids.insert(seq.id.clone());
                }
                ctx.bin_seq_ids.push(seq.id.clone());
                sequences.push(seq);
                for comp in inline_compounds {
                    if !ctx.bin_seq_ids.contains(&comp.id) {
                        ctx.bin_seq_ids.push(comp.id.clone());
                    }
                    seen_seq_ids.insert(comp.id.clone());
                    sequences.push(comp);
                }
            }
        }

        bins.push(ProjectBin {
            id: Uuid::new_v4().to_string(),
            name: ctx.event_name,
            parent_id: None,
            media_paths: ctx.bin_media_paths,
            sequence_ids: ctx.bin_seq_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }

    // Append Event-level Compound & Multicam sequences so Resolve/Premiere/FCPXML writers
    // can resolve every CompoundClip / MulticamClip reference.
    let mut existing_seq_ids: HashSet<String> = sequences.iter().map(|s| s.id.clone()).collect();
    for sid in &container_seq_order {
        if let Some(def) = containers_by_id.get(sid)
            && existing_seq_ids.insert(def.sequence().id.clone())
        {
            sequences.push(def.sequence().clone());
        }
    }

    let media_assets: Vec<MediaAsset> = asset_order
        .iter()
        .filter_map(|id| assets_by_id.get(id))
        .map(BundleAsset::to_media_asset)
        .collect();

    let color_config = ColorConfig {
        working_space: primary_color_space.clone(),
        output_space: primary_color_space,
    };

    let mut metadata = BTreeMap::new();
    metadata.insert("fcp_source".to_string(), "fcpbundle".to_string());

    Ok(Project {
        name: library_name,
        source_format: NleFormat::FinalCutPro,
        source_path: Some(path.to_string_lossy().into_owned()),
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
