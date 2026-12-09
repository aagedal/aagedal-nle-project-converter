use nle_core::{
    ConversionMessage, ConversionOptions, ConversionReport, NleFormat, Project, ProjectInspection,
    RelinkTarget, Severity, detect_common_media_prefix_from_inspection,
    detect_common_proxy_prefix_from_inspection, preview_relink_path,
    preview_relink_path_for_target,
};
use nle_effects::{
    EffectMappingPlan, EffectMappingPreset, UserEffectDecisions, analyze_project_effects,
};
use nle_pipeline::{
    ConversionPipelineParams, EffectPolicy, PremiereDowngradeOutcome, PremiereDowngradePreview,
    PremiereVersionInfo,
};
pub use nle_pipeline::{CapCutDiscoveryResult, CapCutProjectEntry};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const SUPPORTED_TARGETS: &[(NleFormat, &str)] = &[
    (NleFormat::DaVinciResolve, "DaVinci Resolve Native (.drp)"),
    (
        NleFormat::PremierePro,
        "Adobe Premiere Pro Native (.prproj)",
    ),
    (NleFormat::FinalCutPro, "Final Cut Pro (.fcpxml)"),
    (NleFormat::Kdenlive, "Kdenlive (.kdenlive)"),
    (NleFormat::FilmCraft, "FilmCraft (.fcproj)"),
    (NleFormat::OpenShot, "OpenShot (.osp)"),
    (NleFormat::OpenTimelineIo, "OpenTimelineIO (.otio)"),
    (NleFormat::Fcp7Xml, "FCP7 XML (.xml — Premiere / Resolve)"),
    (NleFormat::Edl, "CMX 3600 EDL (.edl)"),
    (NleFormat::Aaf, "AAF (.aaf — Avid / Pro Tools / Resolve)"),
    (NleFormat::NleProject, "Universal NLE Project (.nleproject)"),
];

#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub project: Project,
    pub inspection: ProjectInspection,
    pub effect_plan: EffectMappingPlan,
    /// Cached common HiRes media prefix computed off-thread from `inspection` (avoids UI-thread `stat()` calls).
    pub detected_prefix: Option<String>,
    /// Cached common proxy media prefix computed off-thread from `inspection`.
    pub detected_proxy_prefix: Option<String>,
    /// Original disk path (when loaded from disk rather than built-in demo), used for `.otioz` media extraction and direct Premiere downgrades.
    pub source_path_buf: Option<PathBuf>,
    /// Number of embedded media files inside a `.otioz` bundle, if applicable.
    pub otioz_embedded_media_count: usize,
    /// Internal Adobe Premiere Pro `<Project Version="N">` when the loaded project is a `.prproj`.
    pub premiere_source_version: Option<u32>,
    /// Maps each sequence ID to the set of `media_asset.id`s referenced directly or transitively (via nested/compound/multicam clips).
    pub sequence_media_ids: HashMap<String, HashSet<String>>,
    /// Maps each `media_asset.id` to the ordered list of sequence names referencing it.
    pub media_sequence_names: HashMap<String, Vec<String>>,
}

/// Metadata for a loaded Premiere Pro Production folder or standalone `.prodset` file.
#[derive(Debug, Clone)]
pub struct LoadedPremiereProduction {
    pub name: String,
    pub source_path: PathBuf,
    pub is_folder: bool,
    pub version_info: PremiereVersionInfo,
    pub prproj_count: usize,
}

/// Result of opening a path in the GUI (either a standard NLE project or a Premiere Production).
#[derive(Debug, Clone)]
pub enum LoadedInput {
    Project(Box<LoadedProject>),
    PremiereProduction(LoadedPremiereProduction),
}

pub fn load_project_from_disk(path: &Path) -> Result<Project, String> {
    nle_pipeline::load_project(path)
}

pub fn discover_local_capcut_projects() -> CapCutDiscoveryResult {
    nle_pipeline::discover_local_capcut_projects()
}

pub fn discover_capcut_projects_in_root(root: &Path) -> Vec<CapCutProjectEntry> {
    nle_pipeline::discover_capcut_projects_in_root(root)
}

pub fn is_capcut_project_dir(path: &Path) -> bool {
    nle_pipeline::is_capcut_project_dir(path)
}

pub fn effective_target_for(source_format: NleFormat, requested_target: NleFormat) -> NleFormat {
    nle_pipeline::effective_target_for(source_format, requested_target)
}

fn count_prproj_files_recursive(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0usize;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            total += count_prproj_files_recursive(&path);
        } else if ft.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("prproj"))
        {
            total += 1;
        }
    }
    total
}

/// Load either a Premiere Pro Production folder / `.prodset` or any supported NLE project file.
pub fn load_and_inspect_input(
    path: &Path,
    requested_target: NleFormat,
) -> Result<LoadedInput, String> {
    let is_prodset = path.is_file()
        && path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("prodset"));
    let is_production_dir = path.is_dir() && nle_pipeline::is_premiere_production_dir(path);
    if is_prodset || is_production_dir {
        let version_info =
            nle_pipeline::inspect_premiere_version(path).map_err(|e| e.to_string())?;
        let prproj_count = if is_production_dir {
            count_prproj_files_recursive(path)
        } else {
            0
        };
        let name = if is_production_dir {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Premiere Production")
                .to_string()
        } else {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Production Settings")
                .to_string()
        };
        return Ok(LoadedInput::PremiereProduction(LoadedPremiereProduction {
            name,
            source_path: path.to_path_buf(),
            is_folder: is_production_dir,
            version_info,
            prproj_count,
        }));
    }

    load_and_inspect_project(path, requested_target).map(|p| LoadedInput::Project(Box::new(p)))
}

pub fn load_and_inspect_project(
    path: &Path,
    requested_target: NleFormat,
) -> Result<LoadedProject, String> {
    let project = load_project_from_disk(path)?;
    let target = effective_target_for(project.source_format, requested_target);
    let inspection = ProjectInspection::from_project(&project);
    let detected_prefix = detect_common_media_prefix_from_inspection(&inspection);
    let detected_proxy_prefix = detect_common_proxy_prefix_from_inspection(&inspection);
    let otioz_embedded_media_count = project
        .metadata
        .get("otioz_embedded_media_count")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let premiere_source_version = project
        .metadata
        .get("premiere_project_version")
        .and_then(|s| s.parse::<u32>().ok());
    let effect_plan = analyze_project_effects(&project, &[], target);
    let (sequence_media_ids, media_sequence_names) = build_sequence_media_index(&project);
    Ok(LoadedProject {
        project,
        inspection,
        effect_plan,
        detected_prefix,
        detected_proxy_prefix,
        source_path_buf: Some(path.to_path_buf()),
        otioz_embedded_media_count,
        premiere_source_version,
        sequence_media_ids,
        media_sequence_names,
    })
}

pub fn load_demo_project(requested_target: NleFormat) -> Result<LoadedProject, String> {
    let project = nle_pipeline::load_demo_project()?;
    let target = effective_target_for(project.source_format, requested_target);
    let inspection = ProjectInspection::from_project(&project);
    let detected_prefix = detect_common_media_prefix_from_inspection(&inspection);
    let detected_proxy_prefix = detect_common_proxy_prefix_from_inspection(&inspection);
    let premiere_source_version = project
        .metadata
        .get("premiere_project_version")
        .and_then(|s| s.parse::<u32>().ok());
    let effect_plan = analyze_project_effects(&project, &[], target);
    let (sequence_media_ids, media_sequence_names) = build_sequence_media_index(&project);
    Ok(LoadedProject {
        project,
        inspection,
        effect_plan,
        detected_prefix,
        detected_proxy_prefix,
        source_path_buf: None,
        otioz_embedded_media_count: 0,
        premiere_source_version,
        sequence_media_ids,
        media_sequence_names,
    })
}

/// Run a lossless XML-preserving Adobe Premiere Pro downgrade on a `.prproj`, `.prodset`, or
/// Production folder and summarize the result as a [`ConversionReport`] for the GUI report panel.
pub fn run_direct_premiere_downgrade(
    input_path: &Path,
    output_path: &Path,
    target_version: u32,
    overwrite: bool,
    inspection: Option<&ProjectInspection>,
) -> Result<ConversionReport, String> {
    let outcome = nle_pipeline::downgrade_premiere_path(
        input_path,
        Some(output_path),
        Some(target_version),
        overwrite,
    )?;

    let mut messages = Vec::new();
    let out_str = outcome.output_path().to_string();
    match outcome {
        PremiereDowngradeOutcome::Project(rep) => {
            messages.push(ConversionMessage {
                severity: Severity::Info,
                code: "PREMIERE_DOWNGRADE".into(),
                sequence: None,
                clip: None,
                message: format!(
                    "Losslessly downgraded {} → {} (native XML preserved verbatim).",
                    rep.source_release, rep.target_release
                ),
            });
            if rep.sparse_reconstruction_applied {
                let total: usize = rep.fields_reinserted.values().sum();
                messages.push(ConversionMessage {
                    severity: Severity::Info,
                    code: "PREMIERE_SPARSE_RECONSTRUCT".into(),
                    sequence: None,
                    clip: None,
                    message: format!(
                        "Re-inserted {total} sparse VideoComponentParam bound field(s) (LowerBound/UpperBound) for dense legacy compatibility and verified fixpoint round-trip."
                    ),
                });
            }
            for w in rep.warnings {
                messages.push(ConversionMessage {
                    severity: Severity::Warning,
                    code: "PREMIERE_DOWNGRADE_WARNING".into(),
                    sequence: None,
                    clip: None,
                    message: w,
                });
            }
        }
        PremiereDowngradeOutcome::Prodset(rep) => {
            messages.push(ConversionMessage {
                severity: Severity::Info,
                code: "PREMIERE_PRODSET_DOWNGRADE".into(),
                sequence: None,
                clip: None,
                message: format!(
                    "Downgraded Production settings {} → {} (encoded as {}).",
                    rep.source_release,
                    rep.target_release,
                    if rep.encoded_as_utf16_le {
                        "UTF-16LE"
                    } else {
                        "UTF-8"
                    }
                ),
            });
            for w in rep.warnings {
                messages.push(ConversionMessage {
                    severity: Severity::Warning,
                    code: "PREMIERE_DOWNGRADE_WARNING".into(),
                    sequence: None,
                    clip: None,
                    message: w,
                });
            }
        }
        PremiereDowngradeOutcome::Production(rep) => {
            messages.push(ConversionMessage {
                severity: Severity::Info,
                code: "PREMIERE_PRODUCTION_DOWNGRADE".into(),
                sequence: None,
                clip: None,
                message: format!(
                    "Downgraded Premiere Production {} → {} ({} project(s) downgraded, {} already-compatible copied, {} other file(s) copied, settings '{}').",
                    rep.source_release,
                    rep.target_release,
                    rep.projects_downgraded,
                    rep.projects_copied_unchanged,
                    rep.other_files_copied,
                    rep.prodset_renamed_to
                ),
            });
            let total: usize = rep.fields_reinserted.values().sum();
            if total > 0 {
                messages.push(ConversionMessage {
                    severity: Severity::Info,
                    code: "PREMIERE_SPARSE_RECONSTRUCT".into(),
                    sequence: None,
                    clip: None,
                    message: format!(
                        "Re-inserted {total} sparse VideoComponentParam bound field(s) across downgraded projects."
                    ),
                });
            }
            for w in rep.warnings {
                messages.push(ConversionMessage {
                    severity: Severity::Warning,
                    code: "PREMIERE_DOWNGRADE_WARNING".into(),
                    sequence: None,
                    clip: None,
                    message: w,
                });
            }
        }
    }

    let (seqs, vclips, aclips, media, bins, markers) = inspection
        .map(|i| {
            let v = i.sequences.iter().map(|s| s.video_clip_count).sum();
            let a = i.sequences.iter().map(|s| s.audio_clip_count).sum();
            let mk = i.sequences.iter().map(|s| s.marker_count).sum();
            (i.sequences.len(), v, a, i.media_count, i.bin_count, mk)
        })
        .unwrap_or((0, 0, 0, 0, 0, 0));

    Ok(ConversionReport {
        output_path: out_str,
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::PremierePro,
        sequences_converted: seqs,
        video_clips_converted: vclips,
        audio_clips_converted: aclips,
        media_assets_linked: media,
        bins_created: bins,
        markers_written: markers,
        grades_attached: 0,
        effect_markers_injected: 0,
        messages,
    })
}

/// Preview what features may be lost, degraded, or auto-reconstructed when downgrading a
/// `.prproj`, `.prodset`, or Premiere Production folder on disk.
pub fn preview_premiere_downgrade_path(
    input_path: &Path,
    target_version: u32,
) -> Result<PremiereDowngradePreview, String> {
    nle_pipeline::preview_premiere_downgrade_path(input_path, Some(target_version))
}

/// Preview Premiere Pro version compatibility when exporting a loaded canonical [`Project`] IR
/// to an older Premiere Pro version.
pub fn preview_project_premiere_compatibility(
    project: &Project,
    target_version: u32,
) -> PremiereDowngradePreview {
    nle_pipeline::preview_project_premiere_compatibility(project, target_version)
}

#[cfg(test)]
pub fn run_conversion(
    source_project: &Project,
    output_path: &Path,
    options: ConversionOptions,
    decisions: &UserEffectDecisions,
) -> Result<ConversionReport, String> {
    run_conversion_owned(source_project.clone(), output_path, options, decisions, None, false)
}

pub fn run_conversion_owned(
    project: Project,
    output_path: &Path,
    options: ConversionOptions,
    decisions: &UserEffectDecisions,
    source_archive_path: Option<&Path>,
    extract_bundle_media: bool,
) -> Result<ConversionReport, String> {
    nle_pipeline::convert_project_owned(
        project,
        ConversionPipelineParams {
            output_path,
            options,
            effect_policy: EffectPolicy::Recommended,
            decision_overrides: Some(decisions),
            pre_messages: Vec::new(),
            source_archive_path,
            extract_bundle_media,
        },
    )
}

pub fn save_effect_preset(path: &Path, preset: &EffectMappingPreset) -> Result<(), String> {
    nle_pipeline::save_effect_preset(path, preset)
}

pub fn load_effect_preset(path: &Path) -> Result<EffectMappingPreset, String> {
    nle_pipeline::load_effect_preset(path)
}

/// Count how many primary/HiRes media assets in `project` match at least one active relink rule.
#[allow(dead_code)]
pub fn count_matching_relink_rules(
    project: &Project,
    rules: &[nle_core::PathRelinkRule],
) -> (usize, usize) {
    nle_core::count_matching_relink_rules(project, rules)
}

/// Count how many HiRes (`is_proxy = false`) or Proxy (`is_proxy = true`) paths match active rules.
pub fn count_matching_relink_rules_for_target(
    project: &Project,
    rules: &[nle_core::PathRelinkRule],
    is_proxy: bool,
) -> (usize, usize) {
    nle_core::count_matching_relink_rules_for_target(project, rules, is_proxy)
}

/// Suggest the longest common media directory prefix for relinking missing paths.
#[allow(dead_code)]
pub fn detect_common_media_prefix(project: &Project) -> Option<String> {
    nle_core::detect_common_media_prefix(project)
}

/// Return a sample `(before, after)` path pair showing how the active relink rules rewrite a real media path.
#[allow(dead_code)]
pub fn preview_relink_sample(
    project: &Project,
    rules: &[nle_core::PathRelinkRule],
) -> Option<(String, String)> {
    if rules.is_empty() {
        return None;
    }
    for asset in &project.media_assets {
        if let Some(after) = preview_relink_path(&asset.path, rules) {
            return Some((asset.path.clone(), after));
        }
    }
    None
}

/// Build maps relating each sequence to all `media_asset.id`s it uses (including transitively
/// through nested sequences, compound clips, and multicam clips) and vice versa.
pub fn build_sequence_media_index(
    project: &Project,
) -> (HashMap<String, HashSet<String>>, HashMap<String, Vec<String>>) {
    let media_ids: HashSet<&str> = project
        .media_assets
        .iter()
        .map(|m| m.id.as_str())
        .collect();
    let seq_by_id: HashMap<&str, &nle_core::Sequence> = project
        .sequences
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();

    fn collect_seq_media<'a>(
        seq: &'a nle_core::Sequence,
        media_ids: &HashSet<&str>,
        seq_by_id: &HashMap<&str, &'a nle_core::Sequence>,
        visited: &mut HashSet<&'a str>,
        out: &mut HashSet<String>,
    ) {
        if !visited.insert(seq.id.as_str()) {
            return;
        }
        for clip in seq
            .video_tracks
            .iter()
            .chain(seq.audio_tracks.iter())
            .flat_map(|t| t.clips.iter())
        {
            if clip.media_id.is_empty() {
                continue;
            }
            if media_ids.contains(clip.media_id.as_str()) {
                out.insert(clip.media_id.clone());
            } else if let Some(nested) = seq_by_id.get(clip.media_id.as_str()) {
                collect_seq_media(nested, media_ids, seq_by_id, visited, out);
            }
        }
    }

    let mut sequence_media_ids: HashMap<String, HashSet<String>> = HashMap::new();
    let mut media_sequence_names: HashMap<String, Vec<String>> = HashMap::new();

    for seq in &project.sequences {
        let mut used = HashSet::new();
        let mut visited = HashSet::new();
        collect_seq_media(seq, &media_ids, &seq_by_id, &mut visited, &mut used);
        for mid in &used {
            media_sequence_names
                .entry(mid.clone())
                .or_default()
                .push(seq.name.clone());
        }
        sequence_media_ids.insert(seq.id.clone(), used);
    }

    (sequence_media_ids, media_sequence_names)
}

/// Per-row evaluation counts against the project's media assets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelinkRuleStats {
    /// Total number of project media paths (HiRes + Proxy) rewritten by this rule (first-match-wins).
    pub matched_paths: usize,
    /// Total number of those rewritten paths that exist on disk.
    pub verified_on_disk: usize,
    /// Number of HiRes media paths rewritten by this rule.
    pub hires_matched: usize,
    /// Number of rewritten HiRes media paths verified on disk.
    pub hires_verified: usize,
    /// Number of proxy media paths rewritten by this rule.
    pub proxy_matched: usize,
    /// Number of rewritten proxy media paths verified on disk.
    pub proxy_verified: usize,
}

impl RelinkRuleStats {
    /// Return `(matched, verified)` scoped to either the Proxy or HiRes tab.
    pub fn for_tab(&self, is_proxy: bool) -> (usize, usize) {
        if is_proxy {
            (self.proxy_matched, self.proxy_verified)
        } else {
            (self.hires_matched, self.hires_verified)
        }
    }
}

/// Full off-thread verification result for all relink rule rows, HiRes media, and attached proxies.
#[derive(Debug, Clone, Default)]
pub struct RelinkVerificationResult {
    /// Maps `media_id -> (rewritten_hires_path_if_matched, effective_hires_exists_on_disk)`.
    pub media_status: HashMap<String, (Option<String>, bool)>,
    /// Maps `media_id -> (rewritten_proxy_path_if_matched, effective_proxy_exists_on_disk)`.
    pub proxy_status: HashMap<String, (Option<String>, bool)>,
    /// Per-row stats aligned 1:1 with the caller's `row_rules` slice.
    pub row_stats: Vec<RelinkRuleStats>,
}

/// Outcome of recursively searching a folder on disk for missing media files.
#[derive(Debug, Clone)]
pub struct FolderRelinkSearchResult {
    /// Number of missing media items searched for.
    pub searched_missing_count: usize,
    /// Number of missing media items for which a matching file was found on disk.
    pub matched_count: usize,
    /// Number of missing media items still not found.
    pub unmatched_count: usize,
    /// Number of files inspected under `search_root`.
    pub scanned_files: usize,
    /// True if the recursive walk hit the safety entry limit.
    pub hit_scan_limit: bool,
    /// Minimal compacted rules inferred from the matched files (ordered specific-before-broad
    /// so first-match-wins resolves every matched file accurately).
    pub inferred_rules: Vec<nle_core::PathRelinkRule>,
}

/// Evaluate active relink rules against both HiRes and Proxy `(media_id, original_path, orig_exists)`
/// entries off the UI thread, respecting each rule's [`RelinkTarget`] (`All`, `HiRes`, `Proxy`).
pub fn verify_relinked_media_paths_with_proxies(
    hires_items: &[(String, String, bool)],
    proxy_items: &[(String, String, bool)],
    row_rules: &[Option<nle_core::PathRelinkRule>],
) -> RelinkVerificationResult {
    let mut media_status = HashMap::with_capacity(hires_items.len());
    let mut proxy_status = HashMap::with_capacity(proxy_items.len());
    let mut row_stats = vec![RelinkRuleStats::default(); row_rules.len()];

    for (id, orig_path, orig_exists) in hires_items {
        let mut matched = false;
        for (idx, maybe_rule) in row_rules.iter().enumerate() {
            let Some(rule) = maybe_rule else {
                continue;
            };
            if let Some(rewritten) =
                preview_relink_path_for_target(orig_path, std::slice::from_ref(rule), false)
            {
                let exists = !rewritten.is_empty() && Path::new(&rewritten).exists();
                row_stats[idx].matched_paths += 1;
                row_stats[idx].hires_matched += 1;
                if exists {
                    row_stats[idx].verified_on_disk += 1;
                    row_stats[idx].hires_verified += 1;
                }
                media_status.insert(id.clone(), (Some(rewritten), exists));
                matched = true;
                break;
            }
        }
        if !matched {
            media_status.insert(id.clone(), (None, *orig_exists));
        }
    }

    for (id, orig_proxy, orig_exists) in proxy_items {
        let mut matched = false;
        for (idx, maybe_rule) in row_rules.iter().enumerate() {
            let Some(rule) = maybe_rule else {
                continue;
            };
            if let Some(rewritten) =
                preview_relink_path_for_target(orig_proxy, std::slice::from_ref(rule), true)
            {
                let exists = !rewritten.is_empty() && Path::new(&rewritten).exists();
                row_stats[idx].matched_paths += 1;
                row_stats[idx].proxy_matched += 1;
                if exists {
                    row_stats[idx].verified_on_disk += 1;
                    row_stats[idx].proxy_verified += 1;
                }
                proxy_status.insert(id.clone(), (Some(rewritten), exists));
                matched = true;
                break;
            }
        }
        if !matched {
            proxy_status.insert(id.clone(), (None, *orig_exists));
        }
    }

    RelinkVerificationResult {
        media_status,
        proxy_status,
        row_stats,
    }
}

/// Evaluate active relink rules against each `(media_id, original_path, orig_exists)` entry off the
/// UI thread, checking on disk whether any rewritten path exists and collecting per-row match stats.
#[allow(dead_code)]
pub fn verify_relinked_media_paths_detailed(
    items: &[(String, String, bool)],
    row_rules: &[Option<nle_core::PathRelinkRule>],
) -> RelinkVerificationResult {
    verify_relinked_media_paths_with_proxies(items, &[], row_rules)
}

/// Evaluate active relink rules against each `(media_id, original_path, orig_exists)` entry off the
/// UI thread, checking on disk whether any rewritten path exists.
#[allow(dead_code)]
pub fn verify_relinked_media_paths(
    items: &[(String, String, bool)],
    rules: &[nle_core::PathRelinkRule],
) -> HashMap<String, (Option<String>, bool)> {
    let row_rules: Vec<Option<nle_core::PathRelinkRule>> =
        rules.iter().cloned().map(Some).collect();
    verify_relinked_media_paths_detailed(items, &row_rules).media_status
}

fn normalized_filename_lower(path: &str) -> Option<String> {
    let norm = path.trim().replace('\\', "/");
    let fname = norm.rsplit('/').next()?.trim();
    if fname.is_empty() {
        None
    } else {
        Some(fname.to_ascii_lowercase())
    }
}

fn path_segment_depth(path: &str) -> usize {
    path.trim()
        .replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty())
        .count()
}

fn matching_trailing_segments(old_path: &str, candidate_path: &str) -> usize {
    let old_norm = old_path.trim().replace('\\', "/");
    let cand_norm = candidate_path.trim().replace('\\', "/");
    let old_parts: Vec<&str> = old_norm.split('/').filter(|s| !s.is_empty()).collect();
    let cand_parts: Vec<&str> = cand_norm.split('/').filter(|s| !s.is_empty()).collect();
    let mut matched = 0usize;
    let max_len = old_parts.len().min(cand_parts.len());
    while matched < max_len {
        let a = old_parts[old_parts.len() - 1 - matched];
        let b = cand_parts[cand_parts.len() - 1 - matched];
        if !a.eq_ignore_ascii_case(b) {
            break;
        }
        matched += 1;
    }
    matched
}

fn is_skipped_search_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".Trash"
            | ".Trashes"
            | ".Spotlight-V100"
            | ".fseventsd"
            | ".TemporaryItems"
            | "$RECYCLE.BIN"
            | "System Volume Information"
            | "node_modules"
    )
}

/// Recursively scan `search_root` on disk to locate missing media files by filename (using each
/// asset's original file path rather than custom display name), disambiguating duplicates by
/// matching trailing folder hierarchy, and compacting the matches into a minimal, safely ordered
/// set of [`nle_core::PathRelinkRule`]s scoped to `target`.
pub fn search_folder_for_missing_media(
    search_root: &Path,
    missing_items: &[(String, String)],
    already_linked_paths: &[String],
    target: RelinkTarget,
) -> FolderRelinkSearchResult {
    const MAX_SCANNED_ENTRIES: usize = 250_000;
    const MAX_DEPTH: usize = 32;

    let mut target_filenames: HashSet<String> = HashSet::new();
    for (_, orig_path) in missing_items {
        if let Some(fname) = normalized_filename_lower(orig_path) {
            target_filenames.insert(fname);
        }
    }

    if target_filenames.is_empty() || !search_root.is_dir() {
        return FolderRelinkSearchResult {
            searched_missing_count: missing_items.len(),
            matched_count: 0,
            unmatched_count: missing_items.len(),
            scanned_files: 0,
            hit_scan_limit: false,
            inferred_rules: Vec::new(),
        };
    }

    let mut candidates_by_name: HashMap<String, Vec<String>> = HashMap::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(search_root.to_path_buf(), 0)];
    let mut scanned_entries = 0usize;
    let mut scanned_files = 0usize;
    let mut hit_scan_limit = false;

    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            scanned_entries += 1;
            if scanned_entries > MAX_SCANNED_ENTRIES {
                hit_scan_limit = true;
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let os_name = entry.file_name();
            let Some(name_str) = os_name.to_str() else {
                continue;
            };
            if ft.is_dir() {
                if depth < MAX_DEPTH && !is_skipped_search_dir(name_str) {
                    stack.push((entry.path(), depth + 1));
                }
            } else if ft.is_file() {
                if name_str == ".DS_Store" || name_str.starts_with("._") {
                    continue;
                }
                scanned_files += 1;
                let lower = name_str.to_ascii_lowercase();
                if target_filenames.contains(&lower) {
                    candidates_by_name
                        .entry(lower)
                        .or_default()
                        .push(entry.path().to_string_lossy().into_owned());
                }
            }
        }
        if hit_scan_limit {
            break;
        }
    }

    // Match each missing item to the best candidate path on disk (longest shared folder suffix).
    let mut matched_count = 0usize;
    let mut unique_pairs: Vec<(String, String)> = Vec::new();
    let mut seen_old_lower: HashSet<String> = HashSet::new();

    for (_, orig_path) in missing_items {
        let Some(fname) = normalized_filename_lower(orig_path) else {
            continue;
        };
        let Some(cands) = candidates_by_name.get(&fname) else {
            continue;
        };
        let best = cands.iter().max_by(|a, b| {
            let sa = matching_trailing_segments(orig_path, a);
            let sb = matching_trailing_segments(orig_path, b);
            sa.cmp(&sb)
                .then_with(|| path_segment_depth(b).cmp(&path_segment_depth(a)))
                .then_with(|| b.cmp(a))
        });
        if let Some(found_path) = best {
            matched_count += 1;
            let key = orig_path.trim().replace('\\', "/").to_ascii_lowercase();
            if seen_old_lower.insert(key) {
                unique_pairs.push((orig_path.clone(), found_path.clone()));
            }
        }
    }

    let mut inferred_rules = compact_inferred_rules(&unique_pairs, already_linked_paths);
    for r in &mut inferred_rules {
        r.target = target;
    }
    let searched_missing_count = missing_items.len();
    let unmatched_count = searched_missing_count.saturating_sub(matched_count);

    FolderRelinkSearchResult {
        searched_missing_count,
        matched_count,
        unmatched_count,
        scanned_files,
        hit_scan_limit,
        inferred_rules,
    }
}

fn compact_inferred_rules(
    matched_pairs: &[(String, String)],
    already_linked_paths: &[String],
) -> Vec<nle_core::PathRelinkRule> {
    if matched_pairs.is_empty() {
        return Vec::new();
    }

    let norm_key = |s: &str| s.trim().replace('\\', "/").to_ascii_lowercase();
    let same_norm = |a: &str, b: &str| norm_key(a) == norm_key(b);

    // Collect candidate directory-prefix rules inferred from matched pairs, deduplicated.
    let mut candidate_rules: Vec<nle_core::PathRelinkRule> = Vec::new();
    let mut seen_rule_keys: HashSet<(String, String)> = HashSet::new();

    for (old_path, found_path) in matched_pairs {
        let rule = infer_relink_rule(old_path, found_path);
        // Only consider non-exact directory prefix rules in the broad pool.
        if same_norm(&rule.from_prefix, old_path) {
            continue;
        }
        let key = (
            rule.from_prefix.trim().replace('\\', "/").to_ascii_lowercase(),
            rule.to_prefix.trim().replace('\\', "/").to_ascii_lowercase(),
        );
        if !seen_rule_keys.insert(key) {
            continue;
        }
        // Reject broad rules that would redirect an already-linked file to a nonexistent path.
        let safe_for_linked = already_linked_paths.iter().all(|linked| {
            match preview_relink_path(linked, std::slice::from_ref(&rule)) {
                None => true,
                Some(rewritten) => !rewritten.is_empty() && Path::new(&rewritten).exists(),
            }
        });
        if safe_for_linked {
            candidate_rules.push(rule);
        }
    }

    // Greedily pick broad directory rules that cover the most uncovered pairs accurately,
    // never picking two broad rules with the same normalized `from_prefix` (remaining files
    // from the same original folder fall through cleanly to exact-file rules).
    let mut covered = vec![false; matched_pairs.len()];
    let mut selected: Vec<nle_core::PathRelinkRule> = Vec::new();
    let mut used_from_prefixes: HashSet<String> = HashSet::new();

    loop {
        let mut best_idx: Option<usize> = None;
        let mut best_cover: Vec<usize> = Vec::new();

        for (r_idx, rule) in candidate_rules.iter().enumerate() {
            let from_key = norm_key(&rule.from_prefix);
            if used_from_prefixes.contains(&from_key) {
                continue;
            }
            let mut covers = Vec::new();
            for (p_idx, (old_path, found_path)) in matched_pairs.iter().enumerate() {
                if covered[p_idx] {
                    continue;
                }
                if let Some(rewritten) = preview_relink_path(old_path, std::slice::from_ref(rule))
                    && same_norm(&rewritten, found_path)
                {
                    covers.push(p_idx);
                }
            }
            if covers.is_empty() {
                continue;
            }
            let better = match best_idx {
                None => true,
                Some(prev_idx) => {
                    covers.len() > best_cover.len()
                        || (covers.len() == best_cover.len()
                            && path_segment_depth(&rule.from_prefix)
                                < path_segment_depth(&candidate_rules[prev_idx].from_prefix))
                }
            };
            if better {
                best_idx = Some(r_idx);
                best_cover = covers;
            }
        }

        let Some(chosen_idx) = best_idx else {
            break;
        };
        for p_idx in best_cover {
            covered[p_idx] = true;
        }
        let chosen = candidate_rules.swap_remove(chosen_idx);
        used_from_prefixes.insert(norm_key(&chosen.from_prefix));
        selected.push(chosen);
    }

    // Emit exact-file rules for any matched pair not covered by a safe directory rule.
    for (p_idx, (old_path, found_path)) in matched_pairs.iter().enumerate() {
        if !covered[p_idx] {
            selected.push(nle_core::PathRelinkRule::new(
                old_path.trim(),
                found_path.trim(),
            ));
        }
    }

    // Order more-specific rules (deeper `from_prefix`) before broader rules so first-match-wins
    // handles per-file or subfolder exceptions cleanly without shadowing.
    selected.sort_by(|a, b| {
        path_segment_depth(&b.from_prefix)
            .cmp(&path_segment_depth(&a.from_prefix))
            .then_with(|| b.from_prefix.len().cmp(&a.from_prefix.len()))
            .then_with(|| a.from_prefix.cmp(&b.from_prefix))
    });

    // Final guarantee: if any matched pair is shadowed by a broader rule into a wrong/missing path,
    // prepend an exact-file rule for that pair.
    let mut exceptions: Vec<nle_core::PathRelinkRule> = Vec::new();
    for (old_path, found_path) in matched_pairs {
        let resolves_ok = preview_relink_path(old_path, &selected)
            .is_some_and(|rewritten| !rewritten.is_empty() && same_norm(&rewritten, found_path));
        if !resolves_ok {
            exceptions.push(nle_core::PathRelinkRule::new(
                old_path.trim(),
                found_path.trim(),
            ));
        }
    }
    if !exceptions.is_empty() {
        exceptions.extend(selected);
        selected = exceptions;
    }

    selected
}

/// Infer the broadest useful [`nle_core::PathRelinkRule`] when a user manually locates a single
/// missing media file on disk, scoped to `target` (`HiRes`, `Proxy`, or `All`).
pub fn infer_relink_rule_for_target(
    old_path: &str,
    new_path: &str,
    target: RelinkTarget,
) -> nle_core::PathRelinkRule {
    let mut rule = infer_relink_rule(old_path, new_path);
    rule.target = target;
    rule
}

/// Infer the broadest useful [`nle_core::PathRelinkRule`] when a user manually locates a single
/// missing media file on disk.
///
/// If the filename (and any shared trailing subdirectories) match case-insensitively, returns a
/// folder-prefix rule so sibling clips in the same folder tree relink automatically. Otherwise
/// falls back to an exact file-path rule.
pub fn infer_relink_rule(old_path: &str, new_path: &str) -> nle_core::PathRelinkRule {
    let old_norm = old_path.trim().replace('\\', "/");
    let new_norm = new_path.trim().replace('\\', "/");

    let old_parts: Vec<&str> = old_norm.split('/').collect();
    let new_parts: Vec<&str> = new_norm.split('/').collect();

    let old_file = old_parts.last().copied().unwrap_or("");
    let new_file = new_parts.last().copied().unwrap_or("");

    if !old_file.is_empty() && old_file.eq_ignore_ascii_case(new_file) {
        let mut matched_tail = 0usize;
        let max_tail = old_parts.len().min(new_parts.len());
        while matched_tail < max_tail {
            let a = old_parts[old_parts.len() - 1 - matched_tail];
            let b = new_parts[new_parts.len() - 1 - matched_tail];
            if a.is_empty() || b.is_empty() || !a.eq_ignore_ascii_case(b) {
                break;
            }
            matched_tail += 1;
        }
        if matched_tail > 0 {
            let old_prefix_parts = &old_parts[..old_parts.len() - matched_tail];
            let new_prefix_parts = &new_parts[..new_parts.len() - matched_tail];
            let old_prefix = old_prefix_parts.join("/");
            let new_prefix = new_prefix_parts.join("/");
            let old_nonempty = !old_prefix.trim_matches('/').is_empty();
            let new_nonempty = !new_prefix.trim_matches('/').is_empty();
            if old_nonempty && new_nonempty && !old_prefix.eq_ignore_ascii_case(&new_prefix) {
                return nle_core::PathRelinkRule::new(old_prefix, new_prefix);
            }
        }
    }

    nle_core::PathRelinkRule::new(old_path.trim(), new_path.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_effects::MappingAction;

    #[test]
    fn effective_target_avoids_same_format() {
        assert_eq!(
            effective_target_for(NleFormat::PremierePro, NleFormat::PremierePro),
            NleFormat::DaVinciResolve
        );
        assert_eq!(
            effective_target_for(NleFormat::DaVinciResolve, NleFormat::DaVinciResolve),
            NleFormat::PremierePro
        );
        assert_eq!(
            effective_target_for(NleFormat::PremierePro, NleFormat::OpenTimelineIo),
            NleFormat::OpenTimelineIo
        );
    }

    #[test]
    fn demo_load_convert_and_preset_roundtrip() {
        let loaded = load_demo_project(NleFormat::DaVinciResolve).expect("load demo project");
        assert_eq!(loaded.inspection.sequences.len(), 1);
        assert!(!loaded.effect_plan.effects.is_empty());

        let dir = std::env::temp_dir().join("aagedal_nle_gui_backend_test");
        let _ = std::fs::create_dir_all(&dir);

        let drp_path = dir.join("gui_demo.drp");
        let opts = ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            project_name: Some(loaded.inspection.name.clone()),
            selected_sequence_ids: loaded
                .inspection
                .sequences
                .iter()
                .map(|s| s.id.clone())
                .collect(),
            ..Default::default()
        };
        let mut decisions = UserEffectDecisions::default();
        for fx in &loaded.effect_plan.effects {
            decisions
                .actions
                .insert(fx.key.clone(), fx.default_action.clone());
        }
        let report =
            run_conversion(&loaded.project, &drp_path, opts, &decisions).expect("convert to drp");
        assert_eq!(report.sequences_converted, 1);
        assert!(drp_path.exists());

        // Reload the written .drp through the same disk loader
        let reloaded = load_and_inspect_project(&drp_path, NleFormat::DaVinciResolve)
            .expect("reload written drp");
        assert_eq!(reloaded.inspection.source_format, NleFormat::DaVinciResolve);
        assert_eq!(reloaded.effect_plan.target_format, NleFormat::PremierePro);

        // Save and reload an effect mapping preset
        let preset_path = dir.join("preset.json");
        let mut preset_decisions = UserEffectDecisions::default();
        preset_decisions
            .actions
            .insert("ae.adbe subspacestabilizer".into(), MappingAction::Skip);
        let preset = EffectMappingPreset {
            name: "Studio Preset".into(),
            source_format: NleFormat::PremierePro,
            target_format: NleFormat::DaVinciResolve,
            decisions: preset_decisions,
        };
        save_effect_preset(&preset_path, &preset).expect("save preset");
        let loaded_preset = load_effect_preset(&preset_path).expect("load preset");
        assert_eq!(loaded_preset.name, "Studio Preset");
        assert_eq!(
            loaded_preset
                .decisions
                .actions
                .get("ae.adbe subspacestabilizer"),
            Some(&MappingAction::Skip)
        );

        // Also verify raw UserEffectDecisions JSON loads cleanly and relink prefix matching works
        let raw_path = dir.join("raw_decisions.json");
        std::fs::write(
            &raw_path,
            serde_json::to_string_pretty(&loaded_preset.decisions).unwrap(),
        )
        .expect("write raw decisions");
        let loaded_raw = load_effect_preset(&raw_path).expect("load raw decisions");
        assert_eq!(
            loaded_raw
                .decisions
                .actions
                .get("ae.adbe subspacestabilizer"),
            Some(&MappingAction::Skip)
        );

        let (matched, total) = count_matching_relink_rules(
            &loaded.project,
            &[nle_core::PathRelinkRule::new("/Media", "/Volumes/RAID")],
        );
        assert!(total > 0);
        assert!(matched > 0);
        let (zero_matched, _) = count_matching_relink_rules(
            &loaded.project,
            &[nle_core::PathRelinkRule::new(
                "/NonExistentDrive",
                "/Volumes/RAID",
            )],
        );
        assert_eq!(zero_matched, 0);

        let multi_rules = vec![
            nle_core::PathRelinkRule::new("/NonExistentDrive", "/Volumes/A"),
            nle_core::PathRelinkRule::new("/Media", "/Volumes/B"),
        ];
        let (multi_matched, multi_total) =
            count_matching_relink_rules(&loaded.project, &multi_rules);
        assert_eq!(multi_total, total);
        assert_eq!(multi_matched, matched);

        let suggested_prefix = detect_common_media_prefix(&loaded.project);
        assert_eq!(suggested_prefix.as_deref(), Some("/Media"));

        // Export to OTIO and FCP7 XML, then reload both through load_and_inspect_project!
        let otio_path = dir.join("gui_demo.otio");
        let otio_opts = ConversionOptions {
            target_format: NleFormat::OpenTimelineIo,
            ..Default::default()
        };
        run_conversion(&loaded.project, &otio_path, otio_opts, &decisions)
            .expect("convert to otio");
        let reloaded_otio = load_and_inspect_project(&otio_path, NleFormat::OpenTimelineIo)
            .expect("reload written otio");
        assert_eq!(
            reloaded_otio.inspection.source_format,
            NleFormat::OpenTimelineIo
        );
        assert_eq!(
            reloaded_otio.effect_plan.target_format,
            NleFormat::DaVinciResolve
        );
        assert_eq!(reloaded_otio.inspection.sequences.len(), 1);

        let fcp7_path = dir.join("gui_demo.xml");
        let fcp7_opts = ConversionOptions {
            target_format: NleFormat::Fcp7Xml,
            ..Default::default()
        };
        run_conversion(&loaded.project, &fcp7_path, fcp7_opts, &decisions)
            .expect("convert to fcp7 xml");
        let reloaded_fcp7 = load_and_inspect_project(&fcp7_path, NleFormat::Fcp7Xml)
            .expect("reload written fcp7 xml");
        assert_eq!(reloaded_fcp7.inspection.source_format, NleFormat::Fcp7Xml);
        assert_eq!(
            reloaded_fcp7.effect_plan.target_format,
            NleFormat::DaVinciResolve
        );
        assert_eq!(reloaded_fcp7.inspection.sequences.len(), 1);

        let edl_path = dir.join("gui_demo.edl");
        let edl_opts = ConversionOptions {
            target_format: NleFormat::Edl,
            ..Default::default()
        };
        run_conversion(&loaded.project, &edl_path, edl_opts, &decisions).expect("convert to edl");
        let reloaded_edl =
            load_and_inspect_project(&edl_path, NleFormat::Edl).expect("reload written edl");
        assert_eq!(reloaded_edl.inspection.source_format, NleFormat::Edl);
        assert_eq!(reloaded_edl.inspection.sequences.len(), 1);

        let aaf_path = dir.join("gui_demo.aaf");
        let aaf_opts = ConversionOptions {
            target_format: NleFormat::Aaf,
            ..Default::default()
        };
        run_conversion(&loaded.project, &aaf_path, aaf_opts, &decisions).expect("convert to aaf");
        let reloaded_aaf =
            load_and_inspect_project(&aaf_path, NleFormat::Aaf).expect("reload written aaf");
        assert_eq!(reloaded_aaf.inspection.source_format, NleFormat::Aaf);
        assert_eq!(reloaded_aaf.inspection.sequences.len(), 1);

        let kdenlive_path = dir.join("gui_demo.kdenlive");
        let kdenlive_opts = ConversionOptions {
            target_format: NleFormat::Kdenlive,
            ..Default::default()
        };
        run_conversion(&loaded.project, &kdenlive_path, kdenlive_opts, &decisions)
            .expect("convert to kdenlive");
        let reloaded_kdenlive = load_and_inspect_project(&kdenlive_path, NleFormat::Kdenlive)
            .expect("reload written kdenlive");
        assert_eq!(
            reloaded_kdenlive.inspection.source_format,
            NleFormat::Kdenlive
        );
        assert_eq!(reloaded_kdenlive.inspection.sequences.len(), 1);

        let osp_path = dir.join("gui_demo.osp");
        let osp_opts = ConversionOptions {
            target_format: NleFormat::OpenShot,
            ..Default::default()
        };
        run_conversion(&loaded.project, &osp_path, osp_opts, &decisions)
            .expect("convert to openshot");
        let reloaded_osp = load_and_inspect_project(&osp_path, NleFormat::OpenShot)
            .expect("reload written openshot");
        assert_eq!(
            reloaded_osp.inspection.source_format,
            NleFormat::OpenShot
        );
        assert_eq!(reloaded_osp.inspection.sequences.len(), 1);

        // Verify direct Premiere Pro .prproj & Production downgrade helpers
        let demo_pr = dir.join("gui_demo_2026.prproj");
        nle_pipeline::write_demo_project(&demo_pr).expect("write demo prproj");
        let loaded_pr = match load_and_inspect_input(&demo_pr, NleFormat::DaVinciResolve)
            .expect("load demo prproj")
        {
            LoadedInput::Project(p) => p,
            LoadedInput::PremiereProduction(_) => panic!("expected Project"),
        };
        assert_eq!(loaded_pr.premiere_source_version, Some(45));
        let preview_pr =
            preview_premiere_downgrade_path(&demo_pr, 27).expect("preview downgrade prproj");
        assert!(preview_pr.loss_count >= 1);
        let ir_preview = preview_project_premiere_compatibility(&loaded_pr.project, 27);
        assert!(ir_preview.loss_count >= 1);
        let dg_pr = dir.join("gui_demo_2025.prproj");
        let dg_rep = run_direct_premiere_downgrade(
            &demo_pr,
            &dg_pr,
            43,
            true,
            Some(&loaded_pr.inspection),
        )
        .expect("direct downgrade prproj");
        assert_eq!(dg_rep.target_format, NleFormat::PremierePro);
        assert_eq!(
            nle_pipeline::inspect_premiere_version(&dg_pr)
                .unwrap()
                .project_version,
            43
        );

        let prod_dir = dir.join("GuiProd");
        let prod_out = dir.join("GuiProd_2025");
        let _ = std::fs::remove_dir_all(&prod_dir);
        let _ = std::fs::remove_dir_all(&prod_out);
        std::fs::create_dir_all(&prod_dir).unwrap();
        std::fs::write(
            prod_dir.join("GuiProd.prodset"),
            r#"{"mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#,
        )
        .unwrap();
        std::fs::copy(&demo_pr, prod_dir.join("Cut.prproj")).unwrap();
        let loaded_prod = match load_and_inspect_input(&prod_dir, NleFormat::DaVinciResolve)
            .expect("load premiere production")
        {
            LoadedInput::PremiereProduction(p) => p,
            LoadedInput::Project(_) => panic!("expected PremiereProduction"),
        };
        assert!(loaded_prod.is_folder);
        assert_eq!(loaded_prod.prproj_count, 1);
        assert_eq!(loaded_prod.version_info.project_version, 45);
        let prod_rep = run_direct_premiere_downgrade(&prod_dir, &prod_out, 43, false, None)
            .expect("downgrade production");
        assert!(
            Path::new(&prod_rep.output_path)
                .join("GuiProd_2025.prodset")
                .exists()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn infer_relink_rule_extracts_folder_prefix_and_falls_back_to_exact_file() {
        let r1 = infer_relink_rule(
            "/Volumes/OldRAID/ShootA/Day1/A001C001.MXF",
            "/Users/editor/Media/Day1/A001C001.MXF",
        );
        assert_eq!(r1.from_prefix, "/Volumes/OldRAID/ShootA");
        assert_eq!(r1.to_prefix, "/Users/editor/Media");

        let r2 = infer_relink_rule(
            r"D:\Footage\Interview\Clip01.mov",
            "/Volumes/SSD/Interview/Clip01.mov",
        );
        assert_eq!(r2.from_prefix, "D:/Footage");
        assert_eq!(r2.to_prefix, "/Volumes/SSD");

        let r3 = infer_relink_rule(
            "/Volumes/Old/Clip01.mov",
            "/Volumes/New/Clip01_renamed.mov",
        );
        assert_eq!(r3.from_prefix, "/Volumes/Old/Clip01.mov");
        assert_eq!(r3.to_prefix, "/Volumes/New/Clip01_renamed.mov");
    }

    #[test]
    fn sequence_media_index_maps_demo_project_timelines() {
        let loaded = load_demo_project(NleFormat::DaVinciResolve).expect("load demo");
        assert!(!loaded.inspection.sequences.is_empty());
        let first_seq = &loaded.inspection.sequences[0];
        let used = loaded
            .sequence_media_ids
            .get(&first_seq.id)
            .expect("sequence entry exists");
        assert!(!used.is_empty());
        for mid in used {
            let names = loaded
                .media_sequence_names
                .get(mid)
                .expect("reverse mapping exists");
            assert!(names.contains(&first_seq.name));
        }
    }

    #[test]
    fn folder_search_finds_moved_reorganized_and_disambiguated_media() {
        let root = std::env::temp_dir().join(format!(
            "aagedal_nle_folder_search_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let cam_a = root.join("CamA");
        let cam_b = root.join("CamB");
        let scattered = root.join("Extras");
        std::fs::create_dir_all(&cam_a).unwrap();
        std::fs::create_dir_all(&cam_b).unwrap();
        std::fs::create_dir_all(&scattered).unwrap();

        let file_a1 = cam_a.join("A001.mov");
        let file_a2 = cam_a.join("A002.mov");
        let file_b1 = cam_b.join("A001.mov"); // duplicate filename in different parent folder
        let file_extra = scattered.join("Audio01.wav");
        let apple_double = cam_a.join("._A001.mov");
        for p in [&file_a1, &file_a2, &file_b1, &file_extra, &apple_double] {
            std::fs::write(p, b"test").unwrap();
        }

        let missing = vec![
            ("m1".to_string(), r"D:\OldProject\CamA\A001.mov".to_string()),
            ("m2".to_string(), r"D:\OldProject\CamA\A002.mov".to_string()),
            ("m3".to_string(), r"D:\OldProject\CamB\A001.mov".to_string()),
            (
                "m4".to_string(),
                "/Volumes/OldDrive/Sound/Audio01.wav".to_string(),
            ),
            (
                "m5".to_string(),
                "/Volumes/OldDrive/Missing/NeverFound.mov".to_string(),
            ),
        ];

        let res = search_folder_for_missing_media(&root, &missing, &[], RelinkTarget::HiRes);
        assert_eq!(res.searched_missing_count, 5);
        assert_eq!(res.matched_count, 4);
        assert_eq!(res.unmatched_count, 1);
        assert!(
            res.inferred_rules
                .iter()
                .all(|r| r.target == RelinkTarget::HiRes)
        );
        // CamA/A001, CamA/A002, CamB/A001 all collapse into a single root prefix rule + 1 rule for Audio01.wav
        assert!(
            res.inferred_rules.len() <= 2,
            "expected compacted rules (<=2), got {:?}",
            res.inferred_rules
        );

        let items: Vec<(String, String, bool)> = missing
            .iter()
            .map(|(id, p)| (id.clone(), p.clone(), false))
            .collect();
        let row_rules: Vec<Option<nle_core::PathRelinkRule>> =
            res.inferred_rules.iter().cloned().map(Some).collect();
        let verified = verify_relinked_media_paths_detailed(&items, &row_rules);

        // Verify duplicate filename A001.mov disambiguated to CamA vs CamB accurately
        let (p1, ok1) = verified.media_status.get("m1").unwrap();
        assert!(*ok1);
        assert_eq!(
            p1.as_deref(),
            Some(file_a1.to_string_lossy().as_ref())
        );
        let (p3, ok3) = verified.media_status.get("m3").unwrap();
        assert!(*ok3);
        assert_eq!(
            p3.as_deref(),
            Some(file_b1.to_string_lossy().as_ref())
        );
        let (p4, ok4) = verified.media_status.get("m4").unwrap();
        assert!(*ok4);
        assert_eq!(
            p4.as_deref(),
            Some(file_extra.to_string_lossy().as_ref())
        );
        let (p5, ok5) = verified.media_status.get("m5").unwrap();
        assert!(!*ok5);
        assert!(p5.is_none());

        // Per-row stats sum to the 4 verified matches
        let total_verified: usize = verified.row_stats.iter().map(|s| s.verified_on_disk).sum();
        assert_eq!(total_verified, 4);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detailed_relink_verification_distinguishes_matched_vs_not_found_on_disk() {
        let items = vec![
            ("m1".to_string(), "/Old/Shoot/A.mov".to_string(), false),
            ("m2".to_string(), "/Other/B.mov".to_string(), false),
        ];
        let row_rules = vec![
            Some(nle_core::PathRelinkRule::new(
                "/Old/Shoot",
                "/DefinitelyDoesNotExist_XYZ",
            )),
            Some(nle_core::PathRelinkRule::new("/NoPrefixMatch", "/Target")),
        ];
        let res = verify_relinked_media_paths_detailed(&items, &row_rules);
        assert_eq!(
            res.row_stats[0],
            RelinkRuleStats {
                matched_paths: 1,
                verified_on_disk: 0,
                hires_matched: 1,
                hires_verified: 0,
                proxy_matched: 0,
                proxy_verified: 0,
            }
        );
        assert_eq!(res.row_stats[1], RelinkRuleStats::default());
        assert_eq!(
            res.media_status.get("m1"),
            Some(&(Some("/DefinitelyDoesNotExist_XYZ/A.mov".to_string()), false))
        );
    }

    #[test]
    fn proxy_only_relink_verification_does_not_touch_hires_media() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "aagedal_nle_gui_proxy_relink_{}_{}",
            std::process::id(),
            nanos
        ));
        let proxy_dir = root.join("LocalProxies");
        std::fs::create_dir_all(&proxy_dir).unwrap();
        let proxy_file = proxy_dir.join("Clip01.mp4");
        std::fs::write(&proxy_file, b"proxy").unwrap();

        let hires_items = vec![(
            "m1".to_string(),
            "/Volumes/NAS/Media/Clip01.mp4".to_string(),
            false,
        )];
        let proxy_items = vec![(
            "m1".to_string(),
            "/Volumes/NAS/Media/Clip01.mp4".to_string(),
            false,
        )];
        let proxy_rule = nle_core::PathRelinkRule::with_target(
            "/Volumes/NAS/Media",
            proxy_dir.to_string_lossy().as_ref(),
            RelinkTarget::Proxy,
        );
        let res = verify_relinked_media_paths_with_proxies(
            &hires_items,
            &proxy_items,
            &[Some(proxy_rule)],
        );

        // HiRes remains untouched & missing; Proxy is relinked & verified on disk
        assert_eq!(res.media_status.get("m1"), Some(&(None, false)));
        assert_eq!(
            res.proxy_status.get("m1"),
            Some(&(Some(proxy_file.to_string_lossy().into_owned()), true))
        );
        assert_eq!(
            res.row_stats[0],
            RelinkRuleStats {
                matched_paths: 1,
                verified_on_disk: 1,
                hires_matched: 0,
                hires_verified: 0,
                proxy_matched: 1,
                proxy_verified: 1,
            }
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn compact_inferred_rules_never_emits_duplicate_from_prefix_for_split_destinations() {
        let pairs = vec![
            (
                "/Old/Shoot/A001.mov".to_string(),
                "/New/Disk1/A001.mov".to_string(),
            ),
            (
                "/Old/Shoot/A002.mov".to_string(),
                "/New/Disk2/A002.mov".to_string(),
            ),
        ];
        let rules = compact_inferred_rules(&pairs, &[]);
        // Every pair must resolve to its exact destination, and no two rules may share the same from_prefix
        let mut froms = std::collections::HashSet::new();
        for r in &rules {
            assert!(
                froms.insert(r.from_prefix.to_ascii_lowercase()),
                "duplicate from_prefix emitted: {rules:?}"
            );
        }
        for (old, expected) in &pairs {
            assert_eq!(
                nle_core::preview_relink_path(old, &rules).as_deref(),
                Some(expected.as_str())
            );
        }
    }
}
