use nle_core::{
    ConversionMessage, ConversionOptions, ConversionReport, NleError, NleFormat, NleResult,
    Project, ProjectReader, ProjectWriter, Severity, collect_target_sequences,
    flatten_nested_and_multicam_clips,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub const NLEPROJECT_FORMAT_ID: &str = "nleproject";
pub const NLEPROJECT_SCHEMA_VERSION: &str = "1.0.0";
pub const NLEPROJZ_MAIN_ENTRY: &str = "project.json";

/// Portable path and fingerprint metadata stored alongside a `MediaAsset` inside `.nleproject`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableMediaRef {
    /// Forward-slash relative path from the `.nleproject` file's parent directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    /// Original absolute path on disk when the `.nleproject` was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_path: Option<String>,
    /// File size in bytes when readable on disk at write time (for smart auto-relink).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size_bytes: Option<u64>,
    /// Relative path inside a `.nleprojz` archive if bundled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_entry: Option<String>,
}

/// Versioned envelope for the Universal NLE Project format (`.nleproject` JSON / `.nleprojz` ZIP bundle).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NleProjectDocument {
    pub format: String,
    pub schema_version: String,
    pub generator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_format: Option<NleFormat>,
    /// Portable media location metadata keyed by `MediaAsset.id`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub media_index: BTreeMap<String, PortableMediaRef>,
    /// Namespaced third-party / agent / NLE passthrough extensions (e.g. `"aagedal.draft"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
    /// Lossless canonical `nle_core::Project` IR payload.
    pub project: Project,
}

pub struct NleProjectReader;

impl ProjectReader for NleProjectReader {
    fn format(&self) -> NleFormat {
        NleFormat::NleProject
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_nleproject_file(path)
    }
}

pub struct NleProjectWriter;

impl ProjectWriter for NleProjectWriter {
    fn format(&self) -> NleFormat {
        NleFormat::NleProject
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_nleproject_file(project, output_path, options)
    }
}

/// Parse an `.nleproject` JSON document string into an `NleProjectDocument`.
pub fn parse_nleproject_document_str(input: &str) -> NleResult<NleProjectDocument> {
    let cleaned = input.trim_start_matches('\u{feff}');
    let doc: NleProjectDocument = serde_json::from_str(cleaned)?;

    if !doc.format.eq_ignore_ascii_case(NLEPROJECT_FORMAT_ID) {
        return Err(NleError::InvalidFormat(format!(
            "Unsupported .nleproject format identifier '{}' (expected '{}')",
            doc.format, NLEPROJECT_FORMAT_ID
        )));
    }
    let major = doc
        .schema_version
        .split('.')
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or_else(|| {
            NleError::InvalidFormat(format!(
                "Invalid .nleproject schema_version '{}'",
                doc.schema_version
            ))
        })?;
    if major != 1 {
        return Err(NleError::Unsupported(format!(
            "Unsupported .nleproject major schema_version {} ('{}'); this build supports 1.x",
            major, doc.schema_version
        )));
    }
    Ok(doc)
}

/// Parse an `.nleproject` JSON string directly into a canonical `Project`.
pub fn parse_nleproject_str(input: &str) -> NleResult<Project> {
    let mut doc = parse_nleproject_document_str(input)?;
    finalize_loaded_project(&mut doc, None);
    Ok(doc.project)
}

/// Read an `.nleproject` (plain JSON) or `.nleprojz` (ZIP bundle) file into an `NleProjectDocument`.
pub fn read_nleproject_document(path: &Path) -> NleResult<NleProjectDocument> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    const MAX_NLEPROJECT_JSON_BYTES: usize = 256 * 1024 * 1024;
    if !nle_core::local_media_probe_allowed(path) {
        return Err(NleError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Path '{}' is outside allowed root directories", path.display()),
        )));
    }
    let mut file = std::fs::File::open(path)?;
    let mut magic = [0u8; 4];
    let n = file.read(&mut magic)?;
    let is_zip = n == 4 && &magic == b"PK\x03\x04";
    file.seek(SeekFrom::Start(0))?;

    let mut doc = if is_zip {
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| NleError::Archive(format!("Invalid .nleprojz archive: {e}")))?;
        let mut entry = archive.by_name(NLEPROJZ_MAIN_ENTRY).map_err(|_| {
            NleError::Archive(format!(
                ".nleprojz archive '{}' is missing required '{}' entry",
                path.display(),
                NLEPROJZ_MAIN_ENTRY
            ))
        })?;
        let text = nle_core::read_to_string_bounded(
            &mut entry,
            MAX_NLEPROJECT_JSON_BYTES,
            ".nleprojz project.json",
        )?;
        parse_nleproject_document_str(&text)?
    } else {
        let raw_bytes = nle_core::read_to_end_bounded(
            &mut file,
            MAX_NLEPROJECT_JSON_BYTES,
            ".nleproject file",
        )?;
        let text = String::from_utf8(raw_bytes)
            .map_err(|e| NleError::InvalidFormat(format!("Invalid UTF-8 in .nleproject: {e}")))?;
        parse_nleproject_document_str(&text)?
    };

    finalize_loaded_project(&mut doc, Some(path));
    Ok(doc)
}

/// Read an `.nleproject` or `.nleprojz` file directly into a canonical `Project`.
pub fn read_nleproject_file(path: &Path) -> NleResult<Project> {
    Ok(read_nleproject_document(path)?.project)
}

/// Extract any non-main sidecar entries from an `.nleprojz` ZIP bundle with bounded reads.
/// Returns an empty vector if `path` is not a ZIP bundle or cannot be opened.
pub fn read_nleprojz_sidecars(path: &Path) -> Vec<(String, Vec<u8>)> {
    const MAX_SIDECAR_ENTRY_BYTES: usize = 32 * 1024 * 1024;
    const MAX_SIDECAR_TOTAL_BYTES: usize = 128 * 1024 * 1024;
    const MAX_SIDECAR_ENTRIES: usize = 4096;

    if !nle_core::local_media_probe_allowed(path) {
        return Vec::new();
    }
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut total_bytes = 0usize;
    for i in 0..archive.len() {
        if out.len() >= MAX_SIDECAR_ENTRIES {
            break;
        }
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let Some(safe_name) = sanitize_nleprojz_sidecar_name(entry.name()) else {
            continue;
        };
        if safe_name == NLEPROJZ_MAIN_ENTRY {
            continue;
        }
        let remaining = MAX_SIDECAR_TOTAL_BYTES.saturating_sub(total_bytes);
        if remaining == 0 {
            break;
        }
        let limit = remaining.min(MAX_SIDECAR_ENTRY_BYTES);
        if let Ok(bytes) = nle_core::read_to_end_bounded(&mut entry, limit, &safe_name) {
            total_bytes = total_bytes.saturating_add(bytes.len().saturating_add(safe_name.len() + 64));
            out.push((safe_name, bytes));
        }
    }
    out
}

fn sanitize_nleprojz_sidecar_name(raw: &str) -> Option<String> {
    let mut segments = Vec::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() || s.contains('\\') {
                    return None;
                }
                segments.push(s);
            }
            _ => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

fn finalize_loaded_project(doc: &mut NleProjectDocument, source_file: Option<&Path>) {
    if let Some(origin) = doc.origin_format {
        let origin_tag = match origin {
            NleFormat::CapCut => "capcut",
            other => other.default_extension(),
        };
        doc.project
            .metadata
            .entry("nleproject_origin_format".into())
            .or_insert_with(|| origin_tag.to_string());
    }
    doc.project.source_format = NleFormat::NleProject;
    if let Some(path) = source_file {
        doc.project.source_path = Some(path.to_string_lossy().into_owned());
        auto_relink_portable_media(&mut doc.project, &doc.media_index, path);
    }
}

/// Automatically resolve moved media folders using `media_index[asset.id].relative_path`
/// when an asset's recorded absolute path does not exist on the current machine.
fn auto_relink_portable_media(
    project: &mut Project,
    media_index: &BTreeMap<String, PortableMediaRef>,
    project_file: &Path,
) {
    let base_dir_owned = match project_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => p.to_path_buf(),
        None => match std::env::current_dir() {
            Ok(cwd) => cwd,
            Err(_) => return,
        },
    };
    let base_dir = base_dir_owned.as_path();
    let mut remapped: HashMap<String, String> = HashMap::new();
    let mut remapped_by_id: HashMap<String, String> = HashMap::new();
    for asset in &mut project.media_assets {
        if !asset.path.is_empty()
            && nle_core::local_media_probe_allowed(Path::new(&asset.path))
            && Path::new(&asset.path).exists()
        {
            continue;
        }
        let Some(pref) = media_index.get(&asset.id) else {
            continue;
        };
        let Some(rel) = &pref.relative_path else {
            continue;
        };
        if Path::new(rel).is_absolute() {
            continue;
        }
        let candidate = normalize_lexical_path(&base_dir.join(rel));
        if !nle_core::local_media_probe_allowed(&candidate) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&candidate) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Some(expected_size) = pref.file_size_bytes
            && meta.len() != expected_size
        {
            continue;
        }
        let new_path = std::fs::canonicalize(&candidate)
            .unwrap_or(candidate)
            .to_string_lossy()
            .into_owned();
        if !asset.path.is_empty() {
            remapped.insert(asset.path.clone(), new_path.clone());
        }
        remapped_by_id.insert(asset.id.clone(), new_path.clone());
        asset.path = new_path;
    }

    if remapped.is_empty() && remapped_by_id.is_empty() {
        return;
    }

    for seq in &mut project.sequences {
        for tr in seq
            .video_tracks
            .iter_mut()
            .chain(seq.audio_tracks.iter_mut())
        {
            for clip in &mut tr.clips {
                if let Some(new_path) = remapped_by_id
                    .get(&clip.media_id)
                    .or_else(|| remapped.get(&clip.media_path))
                {
                    clip.media_path = new_path.clone();
                }
            }
        }
    }
    for bin in &mut project.bins {
        for p in &mut bin.media_paths {
            if let Some(new_path) = remapped.get(p) {
                *p = new_path.clone();
            }
        }
    }
}

/// Write a canonical `Project` to `.nleproject` (pretty JSON) or `.nleprojz` (ZIP bundle).
pub fn write_nleproject_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    write_nleproject_with_extensions(
        project,
        output_path,
        options,
        BTreeMap::new(),
        &[],
    )
}

/// Write a canonical `Project` to `.nleproject` or `.nleprojz` with optional namespaced
/// `extensions` and (for `.nleprojz`) extra sidecar files `(archive_rel_path, bytes)`.
pub fn write_nleproject_with_extensions(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
    extensions: BTreeMap<String, Value>,
    sidecars: &[(String, Vec<u8>)],
) -> NleResult<ConversionReport> {
    let mut prepared = project.clone();
    let mut messages: Vec<ConversionMessage> = Vec::new();

    if let Some(name) = &options.project_name
        && !name.trim().is_empty()
    {
        prepared.name = name.clone();
    }

    // Scope sequences when selected_sequence_ids is non-empty (keeping referenced multicams/compounds)
    if !options.selected_sequence_ids.is_empty() {
        let selected_refs = collect_target_sequences(&prepared, &options.selected_sequence_ids);
        let kept_ids: HashSet<String> = selected_refs.into_iter().map(|s| s.id.clone()).collect();
        prepared.sequences.retain(|s| kept_ids.contains(&s.id));
        for bin in &mut prepared.bins {
            bin.sequence_ids.retain(|id| kept_ids.contains(id));
        }
    }

    if options.flatten_nested_and_multicam {
        let flat = flatten_nested_and_multicam_clips(&mut prepared);
        messages.extend(flat.messages);
    }

    if !options.include_bins {
        prepared.bins.clear();
    }

    if !options.include_unused_media {
        let mut used_ids: HashSet<String> = HashSet::new();
        let mut used_paths: HashSet<String> = HashSet::new();
        for seq in &prepared.sequences {
            for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                for clip in &tr.clips {
                    if !clip.media_id.is_empty() {
                        used_ids.insert(clip.media_id.clone());
                    }
                    if !clip.media_path.is_empty() {
                        used_paths.insert(clip.media_path.clone());
                    }
                }
            }
        }
        prepared
            .media_assets
            .retain(|a| used_ids.contains(&a.id) || used_paths.contains(&a.path));
        let remaining_paths: HashSet<String> =
            prepared.media_assets.iter().map(|a| a.path.clone()).collect();
        for bin in &mut prepared.bins {
            bin.media_paths.retain(|p| remaining_paths.contains(p));
        }
    }

    if !options.include_markers {
        for seq in &mut prepared.sequences {
            seq.markers.clear();
            for tr in seq
                .video_tracks
                .iter_mut()
                .chain(seq.audio_tracks.iter_mut())
            {
                tr.markers.clear();
                for clip in &mut tr.clips {
                    clip.markers.clear();
                }
            }
        }
    }

    if !options.include_clip_colors {
        for seq in &mut prepared.sequences {
            for tr in seq
                .video_tracks
                .iter_mut()
                .chain(seq.audio_tracks.iter_mut())
            {
                for clip in &mut tr.clips {
                    clip.label_name = None;
                    clip.label_preset_index = None;
                }
            }
        }
    }

    if !options.include_lumetri_grades {
        for seq in &mut prepared.sequences {
            for tr in &mut seq.video_tracks {
                for clip in &mut tr.clips {
                    clip.lumetri_effects.clear();
                }
            }
        }
    }

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    // Build portable media_index relative to output_path's parent directory
    let out_parent = match output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => Some(std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())),
        None => std::env::current_dir()
            .ok()
            .map(|p| std::fs::canonicalize(&p).unwrap_or(p)),
    };

    let mut media_index: BTreeMap<String, PortableMediaRef> = BTreeMap::new();
    for asset in &prepared.media_assets {
        if asset.path.is_empty() {
            continue;
        }
        let asset_path = Path::new(&asset.path);
        let probe_allowed = nle_core::local_media_probe_allowed(asset_path);
        let canon_asset = if probe_allowed {
            std::fs::canonicalize(asset_path).unwrap_or_else(|_| asset_path.to_path_buf())
        } else {
            asset_path.to_path_buf()
        };
        let relative_path = out_parent
            .as_deref()
            .and_then(|base| relative_path_between(base, &canon_asset));
        let file_size_bytes = if probe_allowed {
            std::fs::metadata(asset_path).ok().map(|m| m.len())
        } else {
            None
        };
        media_index.insert(
            asset.id.clone(),
            PortableMediaRef {
                relative_path,
                absolute_path: Some(asset.path.clone()),
                file_size_bytes,
                bundle_entry: None,
            },
        );
    }

    let origin_format = if project.source_format == NleFormat::NleProject {
        project.metadata.get("nleproject_origin_format").and_then(|ext| {
            if ext.eq_ignore_ascii_case("capcut") {
                Some(NleFormat::CapCut)
            } else {
                NleFormat::from_extension(ext)
            }
        })
    } else {
        Some(project.source_format)
    };

    let video_clips_converted: usize = prepared
        .sequences
        .iter()
        .flat_map(|s| s.video_tracks.iter())
        .map(|t| t.clips.len())
        .sum();
    let audio_clips_converted: usize = prepared
        .sequences
        .iter()
        .flat_map(|s| s.audio_tracks.iter())
        .map(|t| t.clips.len())
        .sum();
    let grades_attached: usize = prepared
        .sequences
        .iter()
        .flat_map(|s| s.video_tracks.iter())
        .flat_map(|t| t.clips.iter())
        .map(|c| c.lumetri_effects.len())
        .sum();
    let markers_written: usize = prepared
        .sequences
        .iter()
        .map(|s| {
            s.markers.len()
                + s.video_tracks
                    .iter()
                    .chain(s.audio_tracks.iter())
                    .map(|t| t.markers.len() + t.clips.iter().map(|c| c.markers.len()).sum::<usize>())
                    .sum::<usize>()
        })
        .sum();
    let sequences_converted = prepared.sequences.len();
    let bins_created = prepared.bins.len();
    let media_assets_linked = prepared.media_assets.len();

    let doc = NleProjectDocument {
        format: NLEPROJECT_FORMAT_ID.to_string(),
        schema_version: NLEPROJECT_SCHEMA_VERSION.to_string(),
        generator: format!(
            "aagedal-nle-project-converter {}",
            env!("CARGO_PKG_VERSION")
        ),
        origin_format,
        media_index,
        extensions,
        project: prepared,
    };

    let json_text = serde_json::to_string_pretty(&doc)?;

    let is_zip_bundle = output_path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("nleprojz"));

    if is_zip_bundle {
        let written_sidecars =
            nle_core::atomic_write_with(output_path, |file| -> NleResult<usize> {
                let mut zip = zip::ZipWriter::new(file);
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated);
                zip.start_file(NLEPROJZ_MAIN_ENTRY, opts).map_err(|e| {
                    NleError::Archive(format!("Failed to start .nleprojz entry: {e}"))
                })?;
                zip.write_all(json_text.as_bytes())?;
                let mut written_sidecars = 0usize;
                for (rel_entry, bytes) in sidecars {
                    let Some(safe) = sanitize_nleprojz_sidecar_name(rel_entry) else {
                        continue;
                    };
                    if safe == NLEPROJZ_MAIN_ENTRY {
                        continue;
                    }
                    zip.start_file(&safe, opts).map_err(|e| {
                        NleError::Archive(format!(
                            "Failed to write .nleprojz sidecar '{safe}': {e}"
                        ))
                    })?;
                    zip.write_all(bytes)?;
                    written_sidecars += 1;
                }
                zip.finish().map_err(|e| {
                    NleError::Archive(format!("Failed to finish .nleprojz archive: {e}"))
                })?;
                Ok(written_sidecars)
            })?;
        messages.push(ConversionMessage {
            severity: Severity::Info,
            code: "NLEPROJZ_WRITTEN".into(),
            sequence: None,
            clip: None,
            message: format!(
                "Wrote .nleprojz bundle ({written_sidecars} sidecar file(s) attached)."
            ),
        });
    } else {
        nle_core::atomic_write_bytes(output_path, json_text.as_bytes())?;
    }

    Ok(ConversionReport {
        source_format: project.source_format,
        target_format: NleFormat::NleProject,
        output_path: output_path.to_string_lossy().into_owned(),
        bins_created,
        media_assets_linked,
        sequences_converted,
        video_clips_converted,
        audio_clips_converted,
        grades_attached,
        markers_written,
        effect_markers_injected: 0,
        messages,
    })
}

/// Compute a portable forward-slash relative path from `base` directory to `target` path.
fn relative_path_between(base: &Path, target: &Path) -> Option<String> {
    if !base.is_absolute() || !target.is_absolute() {
        return None;
    }
    let norm_base = normalize_lexical_path(base);
    let norm_target = normalize_lexical_path(target);
    let b_comps: Vec<Component<'_>> = norm_base.components().collect();
    let t_comps: Vec<Component<'_>> = norm_target.components().collect();
    if b_comps.first() != t_comps.first() {
        return None;
    }
    let mut common = 0usize;
    while common < b_comps.len() && common < t_comps.len() && b_comps[common] == t_comps[common] {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..b_comps.len() {
        parts.push("..".to_string());
    }
    for comp in &t_comps[common..] {
        if let Component::Normal(os) = comp {
            parts.push(os.to_string_lossy().into_owned());
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                None | Some(Component::ParentDir) | Some(Component::CurDir) => {
                    out.push(Component::ParentDir.as_os_str());
                }
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Returns the JSON Schema (Draft 2020-12) describing the `.nleproject` universal envelope.
pub fn nleproject_json_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://aagedal.github.io/nle-convert/schemas/nleproject.v1.json",
        "title": "NleProjectDocument",
        "description": "Lossless Universal NLE Project (.nleproject JSON / .nleprojz ZIP bundle) envelope wrapping the canonical nle-core Project IR with portable media references and namespaced extensions.",
        "type": "object",
        "required": ["format", "schema_version", "generator", "project"],
        "properties": {
            "format": { "type": "string", "const": "nleproject" },
            "schema_version": { "type": "string", "pattern": "^1\\.[0-9]+\\.[0-9]+$", "default": "1.0.0" },
            "generator": { "type": "string" },
            "origin_format": {
                "type": "string",
                "enum": [
                    "premiere_pro",
                    "da_vinci_resolve",
                    "final_cut_pro",
                    "avid_media_composer",
                    "cap_cut",
                    "kdenlive",
                    "film_craft",
                    "open_shot",
                    "shotcut",
                    "fcp7_xml",
                    "open_timeline_io",
                    "edl",
                    "aaf",
                    "nle_project"
                ]
            },
            "media_index": {
                "type": "object",
                "description": "Portable relative paths and file fingerprints keyed by MediaAsset.id for automatic relinking across machines.",
                "additionalProperties": {
                    "type": "object",
                    "properties": {
                        "relative_path": { "type": "string" },
                        "absolute_path": { "type": "string" },
                        "file_size_bytes": { "type": "integer", "minimum": 0 },
                        "bundle_entry": { "type": "string" }
                    }
                }
            },
            "extensions": {
                "type": "object",
                "description": "Namespaced extension payloads (e.g. 'aagedal.draft', NLE passthrough state, AI annotations).",
                "additionalProperties": true
            },
            "project": {
                "type": "object",
                "required": ["name", "source_format", "bins", "media_assets", "sequences"],
                "description": "Canonical nle_core::Project IR (sequences, tracks, clips, multicams, compounds, grades, curves, tracked masks, titles, subtitles, audio buses, markers, bins, and metadata)."
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{
        AlphaMode, Clip, DataLevels, MediaAsset, MediaKind, Rational, Sequence, SequenceKind,
        Track, TrackKind,
    };

    fn sample_project(media_path: &str) -> Project {
        Project {
            name: "Universal Test".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![MediaAsset {
                id: "asset-1".into(),
                name: "ClipA.mov".into(),
                path: media_path.into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 90_000,
                source_tc_string: "01:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                color_space: Some("bt709".into()),
                video_codec: Some("apcn".into()),
                audio_codec: Some("Linear PCM".into()),
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: Some(90),
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "seq-1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
                start_tc_frame: 90_000,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Video,
                    name: "V1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 0,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "ClipA.mov".into(),
                        media_id: "asset-1".into(),
                        media_path: media_path.into(),
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 10,
                        source_out_frame: 110,
                        source_fps: Rational::FPS_25,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn roundtrips_nleproject_json_and_nleprojz_bundle_with_portable_relink() {
        let root = std::env::temp_dir().join(format!(
            "nleproject_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let orig_dir = root.join("orig");
        let orig_media_dir = orig_dir.join("Media");
        std::fs::create_dir_all(&orig_media_dir).unwrap();
        let orig_media = orig_media_dir.join("ClipA.mov");
        std::fs::write(&orig_media, b"dummy-video-bytes").unwrap();

        let proj = sample_project(&orig_media.to_string_lossy());
        let opts = ConversionOptions {
            target_format: NleFormat::NleProject,
            ..Default::default()
        };
        let mut exts = BTreeMap::new();
        exts.insert("aagedal.test".into(), json!({ "version": 1 }));

        // 1. Write plain .nleproject + .nleprojz bundle
        let plain_path = orig_dir.join("edit.nleproject");
        let zip_path = orig_dir.join("edit.nleprojz");
        let rep1 =
            write_nleproject_with_extensions(&proj, &plain_path, &opts, exts.clone(), &[]).unwrap();
        assert_eq!(rep1.sequences_converted, 1);
        assert_eq!(rep1.video_clips_converted, 1);

        let sidecars = vec![("sidecars/note.txt".to_string(), b"hello".to_vec())];
        write_nleproject_with_extensions(&proj, &zip_path, &opts, exts, &sidecars).unwrap();

        // Read back .nleprojz and verify extension + rotation_deg + origin_format preserved
        let doc = read_nleproject_document(&zip_path).unwrap();
        assert_eq!(doc.origin_format, Some(NleFormat::DaVinciResolve));
        assert_eq!(doc.extensions["aagedal.test"]["version"], 1);
        assert_eq!(doc.project.media_assets[0].rotation_deg, Some(90));
        assert_eq!(
            doc.media_index["asset-1"].relative_path.as_deref(),
            Some("Media/ClipA.mov")
        );

        // 2. Move entire folder to a new path and verify automatic portable relative-path relinking!
        let moved_dir = root.join("moved_machine");
        std::fs::rename(&orig_dir, &moved_dir).unwrap();
        assert!(!orig_media.exists());
        let moved_proj = read_nleproject_file(&moved_dir.join("edit.nleproject")).unwrap();
        let expected_moved_media = std::fs::canonicalize(moved_dir.join("Media/ClipA.mov")).unwrap();
        assert_eq!(
            PathBuf::from(&moved_proj.media_assets[0].path),
            expected_moved_media
        );
        assert_eq!(
            PathBuf::from(&moved_proj.sequences[0].video_tracks[0].clips[0].media_path),
            expected_moved_media
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nleproject_schema_lists_cap_cut_and_roundtrips_extended_ir_fields() {
        use nle_core::{
            ClipSourceKind, ColorCurvePoint, CornerPin, HueSatCurves, LumetriData, MotionTransform,
            SolidColorData, Transition,
        };

        let schema = nleproject_json_schema();
        let origins = schema
            .pointer("/properties/origin_format/enum")
            .and_then(Value::as_array)
            .expect("origin_format enum");
        assert!(origins.iter().any(|v| v.as_str() == Some("cap_cut")));

        let mut tr_params = BTreeMap::new();
        tr_params.insert("direction".into(), "right".into());
        tr_params.insert("motion_blur".into(), "0.6200".into());

        let proj = Project {
            name: "Extended IR".into(),
            source_format: NleFormat::CapCut,
            sequences: vec![Sequence {
                id: "seq-ext".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 150,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Video,
                    name: "V1".into(),
                    clips: vec![Clip {
                        id: "solid-1".into(),
                        name: "Orange Solid".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(SolidColorData {
                            color_rgb: [255, 128, 32],
                            alpha: 0.75,
                        }),
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        motion: MotionTransform {
                            crop_top: 10.0,
                            crop_softness: -14.5,
                            pitch: 0.126,
                            yaw: -0.057,
                            corner_pin: Some(CornerPin {
                                top_left: (0.1, 0.2),
                                top_right: (0.3, 0.0),
                                bot_left: (-0.1, 0.4),
                                bot_right: (0.2, 0.1),
                            }),
                            ..Default::default()
                        },
                        lumetri_effects: vec![LumetriData {
                            display_name: "Grade".into(),
                            hue_sat_curves: Some(HueSatCurves {
                                sat_vs_luma: vec![
                                    ColorCurvePoint { x: 0.0, y: 0.2 },
                                    ColorCurvePoint { x: 1.0, y: -0.1 },
                                ],
                                ..Default::default()
                            }),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    transitions: vec![Transition {
                        name: "Push".into(),
                        effect_id: "Push".into(),
                        start_frame: 90,
                        end_frame: 110,
                        alignment: "center".into(),
                        parameters: tr_params,
                    }],
                    ..Default::default()
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    audio_channels: 2,
                    volume_db: -4.5,
                    pan: 35.0,
                    clips: vec![Clip {
                        id: "aud-1".into(),
                        name: "Music.wav".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 150,
                        source_in_frame: 0,
                        source_out_frame: 150,
                        source_fps: Rational::FPS_25,
                        fade_in_frames: 25,
                        fade_out_frames: 30,
                        fade_in_curve: Some([50.4, -120.0]),
                        fade_out_curve: Some([58.5, -37.0]),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let path = std::env::temp_dir().join(format!(
            "nleproject_extended_ir_{}.nleproject",
            std::process::id()
        ));
        write_nleproject_file(&proj, &path, &ConversionOptions::default())
            .expect("write extended .nleproject");
        let doc = read_nleproject_document(&path).expect("read extended .nleproject");
        let _ = std::fs::remove_file(&path);

        assert_eq!(doc.schema_version, NLEPROJECT_SCHEMA_VERSION);
        assert_eq!(doc.origin_format, Some(NleFormat::CapCut));

        let seq = &doc.project.sequences[0];
        let vc = &seq.video_tracks[0].clips[0];
        assert_eq!(vc.source_kind, ClipSourceKind::SolidColor);
        assert_eq!(
            vc.solid_color,
            Some(SolidColorData {
                color_rgb: [255, 128, 32],
                alpha: 0.75,
            })
        );
        assert!((vc.motion.crop_softness - (-14.5)).abs() < 1e-6);
        assert!((vc.motion.pitch - 0.126).abs() < 1e-6);
        assert!((vc.motion.yaw - (-0.057)).abs() < 1e-6);
        assert_eq!(
            vc.motion.corner_pin,
            Some(CornerPin {
                top_left: (0.1, 0.2),
                top_right: (0.3, 0.0),
                bot_left: (-0.1, 0.4),
                bot_right: (0.2, 0.1),
            })
        );
        let svl = &vc.lumetri_effects[0]
            .hue_sat_curves
            .as_ref()
            .unwrap()
            .sat_vs_luma;
        assert_eq!(svl.len(), 2);

        let tr = &seq.video_tracks[0].transitions[0];
        assert_eq!(tr.parameters.get("direction").map(String::as_str), Some("right"));
        assert_eq!(
            tr.parameters.get("motion_blur").map(String::as_str),
            Some("0.6200")
        );

        let at = &seq.audio_tracks[0];
        assert!((at.volume_db - (-4.5)).abs() < 1e-6);
        assert!((at.pan - 35.0).abs() < 1e-6);
        assert_eq!(at.clips[0].fade_in_curve, Some([50.4, -120.0]));
        assert_eq!(at.clips[0].fade_out_curve, Some([58.5, -37.0]));
    }

    #[test]
    fn nleproject_relative_path_normalizes_parent_dir_and_rejects_directory_relink() {
        // 1. Offline path containing `..` normalizes before computing relative path
        let base = std::env::temp_dir().join("Projects").join("Edit");
        let target = base.join("..").join("Media").join("Clip.mov");
        assert_eq!(
            relative_path_between(&base, &target).as_deref(),
            Some("../Media/Clip.mov")
        );

        // 2. Portable relink must never accept a directory even when file_size_bytes is set
        let dir = std::env::temp_dir().join(format!(
            "nle_nleproject_dir_relink_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let sub = dir.join("Media");
        std::fs::create_dir_all(&sub).unwrap();
        let proj_path = dir.join("test.nleproject");
        let proj = Project {
            name: "DirRelink".into(),
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Clip.mov".into(),
                path: "/nonexistent/Clip.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        let mut media_index = BTreeMap::new();
        media_index.insert(
            "m1".into(),
            PortableMediaRef {
                relative_path: Some("Media".into()),
                absolute_path: Some("/nonexistent/Clip.mov".into()),
                file_size_bytes: Some(12345),
                bundle_entry: None,
            },
        );
        let env = NleProjectDocument {
            format: NLEPROJECT_FORMAT_ID.into(),
            schema_version: NLEPROJECT_SCHEMA_VERSION.into(),
            generator: "test".into(),
            origin_format: None,
            media_index,
            extensions: BTreeMap::new(),
            project: proj,
        };
        std::fs::write(&proj_path, serde_json::to_string(&env).unwrap()).unwrap();
        let loaded = read_nleproject_file(&proj_path).expect("read nleproject");
        assert_eq!(
            loaded.media_assets[0].path, "/nonexistent/Clip.mov",
            "directory candidate must not overwrite missing file asset path"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
