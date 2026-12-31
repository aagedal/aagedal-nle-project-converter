//! Shared project I/O, sequence selection, effect-policy resolution, `.otioz` bundle media
//! extraction, and end-to-end conversion pipeline used by `nle-cli`, `nle-mcp`, and `nle-gui`.

use nle_core::{
    ConversionMessage, ConversionOptions, ConversionReport, NleFormat, Project, Severity,
    apply_relink_rules, flatten_nested_and_multicam_clips,
};
use nle_effects::{
    EffectMappingPlan, EffectMappingPreset, MappingAction, MappingFidelity, UserEffectDecisions,
    analyze_project_effects, apply_effect_decisions,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub use nle_interchange::{
    CapCutDiscoveryResult, CapCutProjectEntry, default_capcut_draft_roots,
    discover_capcut_projects_in_root, discover_local_capcut_projects, is_capcut_draft_file,
    is_capcut_draft_root, is_capcut_project_dir,
};

/// Supported writable extensions list for consistent user-facing error messages.
pub const SUPPORTED_WRITABLE_EXTS_MSG: &str =
    ".drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz";

/// High-level policy applied to non-native effects when explicit per-effect overrides are absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EffectPolicy {
    /// Use each detected effect's recommended default action (cross-NLE plugin match / built-in equivalent / marker).
    #[default]
    Recommended,
    /// Replace all non-native effects with timeline review markers.
    Markers,
    /// Drop all non-native effects without review markers.
    Skip,
}

impl EffectPolicy {
    /// Parse a policy string (`"recommended"`, `"markers"`, or `"skip"`).
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "recommended" => Ok(Self::Recommended),
            "markers" => Ok(Self::Markers),
            "skip" => Ok(Self::Skip),
            other => Err(format!(
                "Invalid effect_policy '{other}'; expected 'recommended', 'markers', or 'skip'"
            )),
        }
    }
}

/// Map a file extension (with or without leading `.`) to a writable [`NleFormat`].
pub fn writable_format_from_ext(ext: &str) -> Option<NleFormat> {
    match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "prproj" => Some(NleFormat::PremierePro),
        "drp" => Some(NleFormat::DaVinciResolve),
        "fcpxml" => Some(NleFormat::FinalCutPro),
        "kdenlive" => Some(NleFormat::Kdenlive),
        "fcproj" => Some(NleFormat::FilmCraft),
        "osp" => Some(NleFormat::OpenShot),
        "mlt" => Some(NleFormat::Shotcut),
        "otio" => Some(NleFormat::OpenTimelineIo),
        "xml" => Some(NleFormat::Fcp7Xml),
        "edl" => Some(NleFormat::Edl),
        "aaf" => Some(NleFormat::Aaf),
        "nleproject" | "nleprojz" => Some(NleFormat::NleProject),
        _ => None,
    }
}

/// Default target format when converting from `source` without an explicit target override.
pub fn default_target_for_source(source: NleFormat) -> NleFormat {
    match source {
        NleFormat::DaVinciResolve => NleFormat::PremierePro,
        _ => NleFormat::DaVinciResolve,
    }
}

/// Pick an effective target format, avoiding converting a project to the same format by default.
pub fn effective_target_for(source_format: NleFormat, requested_target: NleFormat) -> NleFormat {
    if source_format == requested_target {
        default_target_for_source(source_format)
    } else {
        requested_target
    }
}

/// Return true if `a` and `b` refer to the same file on disk (either literally or after canonicalization).
pub fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Resolve user-supplied sequence selectors (exact ID or case-insensitive name) to canonical sequence IDs.
pub fn resolve_selected_sequences(
    project: &Project,
    selectors: &[String],
) -> Result<Vec<String>, String> {
    if selectors.is_empty() {
        return Ok(Vec::new());
    }
    let mut selected = Vec::new();
    let mut unmatched = Vec::new();
    for q in selectors {
        let mut matched_any = false;
        for s in &project.sequences {
            if q == &s.id || q.eq_ignore_ascii_case(&s.name) {
                if !selected.contains(&s.id) {
                    selected.push(s.id.clone());
                }
                matched_any = true;
            }
        }
        if !matched_any {
            unmatched.push(q.as_str());
        }
    }
    if !unmatched.is_empty() {
        let available: Vec<&str> = project.sequences.iter().map(|s| s.name.as_str()).collect();
        return Err(format!(
            "Sequence(s) not found: {}. Available sequences: {}",
            unmatched.join(", "),
            if available.is_empty() {
                "(none)".to_string()
            } else {
                available.join(", ")
            }
        ));
    }
    Ok(selected)
}

/// Load any supported NLE project file or bundle directory into the canonical [`Project`] IR.
///
/// Timeline coordinates are clamped with [`nle_core::clamp_project_timing`] so corrupt or hostile
/// inputs with saturated frame/tick values cannot overflow writer arithmetic later.
pub fn load_project(path: &Path) -> Result<Project, String> {
    let mut project = read_project(path)?;
    nle_core::clamp_project_timing(&mut project);
    Ok(project)
}

fn read_project(path: &Path) -> Result<Project, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if path.is_dir() && ext.is_empty() && nle_interchange::is_avid_project_dir(path) {
        return nle_interchange::read_avid_project(path).map_err(|e| e.to_string());
    }
    if nle_interchange::is_capcut_project_dir(path) || nle_interchange::is_capcut_draft_file(path) {
        return nle_interchange::read_capcut_project(path).map_err(|e| e.to_string());
    }
    match ext.as_str() {
        "prproj" => nle_premiere::read_prproj_file(path).map_err(|e| e.to_string()),
        "drp" | "drt" => nle_resolve::read_drp_file(path).map_err(|e| e.to_string()),
        "fcpxml" | "fcpxmld" => nle_interchange::read_fcpxml_file(path).map_err(|e| e.to_string()),
        "fcpbundle" => nle_interchange::read_fcpbundle_file(path).map_err(|e| e.to_string()),
        "avp" | "avb" => nle_interchange::read_avid_project(path).map_err(|e| e.to_string()),
        "kdenlive" => nle_interchange::read_kdenlive_file(path).map_err(|e| e.to_string()),
        "fcproj" => nle_interchange::read_filmcraft_file(path).map_err(|e| e.to_string()),
        "osp" => nle_interchange::read_openshot_file(path).map_err(|e| e.to_string()),
        // `.mlt` is shared by Shotcut and Kdenlive/MLT exports; sniff the document to pick a reader.
        "mlt" => nle_interchange::read_xml_interchange_file(path).map_err(|e| e.to_string()),
        "otio" | "otiod" | "otioz" => {
            nle_interchange::read_otio_file(path).map_err(|e| e.to_string())
        }
        "xml" => nle_interchange::read_xml_interchange_file(path).map_err(|e| e.to_string()),
        "edl" => nle_interchange::read_edl_file(path).map_err(|e| e.to_string()),
        "aaf" => nle_interchange::read_aaf_file(path).map_err(|e| e.to_string()),
        "nleproject" | "nleprojz" => {
            nle_interchange::read_nleproject_file(path).map_err(|e| e.to_string())
        }
        _ if path.is_dir() && nle_interchange::is_avid_project_dir(path) => {
            nle_interchange::read_avid_project(path).map_err(|e| e.to_string())
        }
        _ => Err(format!(
            "Unsupported input format '.{ext}'. Supported inputs: .prproj, .drp, .drt, .fcpxml, .fcpxmld, .fcpbundle, Avid project folder/.avp/.avb, CapCut draft folder/draft_info.json, .kdenlive, .fcproj, .osp, .mlt, .otio, .otiod, .otioz, .xml, .edl, .aaf, .nleproject, .nleprojz"
        )),
    }
}

/// Write a canonical [`Project`] to `output` in `target_fmt`, creating parent directories as needed.
pub fn write_project(
    project: &Project,
    target_fmt: NleFormat,
    output: &Path,
    options: &ConversionOptions,
) -> Result<ConversionReport, String> {
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    match target_fmt {
        NleFormat::PremierePro => {
            nle_premiere::write_prproj_file(project, output, options).map_err(|e| e.to_string())
        }
        NleFormat::DaVinciResolve => {
            nle_resolve::write_drp_file(project, output, options).map_err(|e| e.to_string())
        }
        NleFormat::FinalCutPro => {
            nle_interchange::write_fcpxml_file(project, output, options).map_err(|e| e.to_string())
        }
        NleFormat::Kdenlive => {
            nle_interchange::write_kdenlive_file(project, output, options).map_err(|e| e.to_string())
        }
        NleFormat::FilmCraft => nle_interchange::write_filmcraft_file(project, output, options)
            .map_err(|e| e.to_string()),
        NleFormat::OpenShot => nle_interchange::write_openshot_file(project, output, options)
            .map_err(|e| e.to_string()),
        NleFormat::Shotcut => nle_interchange::write_shotcut_file(project, output, options)
            .map_err(|e| e.to_string()),
        NleFormat::OpenTimelineIo => {
            nle_interchange::write_otio_file(project, output, options).map_err(|e| e.to_string())
        }
        NleFormat::Fcp7Xml => nle_interchange::write_fcp7_xml_file(project, output, options)
            .map_err(|e| e.to_string()),
        NleFormat::Edl => {
            nle_interchange::write_edl_file(project, output, options).map_err(|e| e.to_string())
        }
        NleFormat::Aaf => {
            nle_interchange::write_aaf_file(project, output, options).map_err(|e| e.to_string())
        }
        NleFormat::NleProject => nle_interchange::write_nleproject_file(project, output, options)
            .map_err(|e| e.to_string()),
        NleFormat::AvidMediaComposer => Err(
            "Writing native Avid .avp/.avb bins is not supported yet; export to .aaf for Avid Media Composer."
                .to_string(),
        ),
        NleFormat::CapCut => Err(
            "Writing native CapCut draft projects is not supported yet; convert CapCut projects to .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, or .nleproject."
                .to_string(),
        ),
    }
}

/// Load the built-in studio demo Premiere Pro project into the canonical [`Project`] IR.
pub fn load_demo_project() -> Result<Project, String> {
    let xml = nle_premiere::sample_prproj_xml();
    let mut project = nle_premiere::parse_prproj_xml(&xml, "Studio_Demo_Commercial")
        .map_err(|e| e.to_string())?;
    project.source_path = Some("Built-in Demo (.prproj)".to_string());
    Ok(project)
}

/// Write the built-in demo `.prproj` sample file to `output`, creating parent directories as needed.
pub fn write_demo_project(output: &Path) -> Result<(), String> {
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    nle_premiere::write_sample_prproj(output).map_err(|e| e.to_string())
}

/// Atomically persist an [`EffectMappingPreset`] JSON file.
pub fn save_effect_preset(path: &Path, preset: &EffectMappingPreset) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(preset).map_err(|e| e.to_string())?;
    nle_core::atomic_write_bytes(path, &json).map_err(|e| e.to_string())
}

/// Load an [`EffectMappingPreset`] (or bare [`UserEffectDecisions`]) JSON file.
pub fn load_effect_preset(path: &Path) -> Result<EffectMappingPreset, String> {
    const MAX_PRESET_BYTES: usize = 16 * 1024 * 1024;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let raw = nle_core::read_to_string_bounded(&mut f, MAX_PRESET_BYTES, "effect preset")
        .map_err(|e| e.to_string())?;
    if let Ok(preset) = serde_json::from_str::<EffectMappingPreset>(&raw) {
        return Ok(preset);
    }
    let decisions = UserEffectDecisions::from_json_str(&raw).map_err(|e| e.to_string())?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Decisions")
        .to_string();
    Ok(EffectMappingPreset {
        name,
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        decisions,
    })
}

/// Load a preset file for a specific `target_fmt`, returning an optional mismatch warning message.
pub fn load_effect_preset_for_target(
    path: &Path,
    target_fmt: NleFormat,
) -> Result<(UserEffectDecisions, Option<ConversionMessage>), String> {
    const MAX_PRESET_BYTES: usize = 16 * 1024 * 1024;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let text = nle_core::read_to_string_bounded(&mut f, MAX_PRESET_BYTES, "effect preset")
        .map_err(|e| e.to_string())?;
    if let Ok(full_preset) = serde_json::from_str::<EffectMappingPreset>(&text) {
        let mismatch_msg = (full_preset.target_format != target_fmt).then(|| ConversionMessage {
            severity: Severity::Warning,
            code: "PRESET_TARGET_MISMATCH".into(),
            sequence: None,
            clip: None,
            message: format!(
                "Preset '{}' targets {} but output format is {}; applying matching keys.",
                full_preset.name,
                full_preset.target_format.short_name(),
                target_fmt.short_name()
            ),
        });
        Ok((full_preset.decisions, mismatch_msg))
    } else {
        let parsed = UserEffectDecisions::from_json_str(&text).map_err(|e| e.to_string())?;
        Ok((parsed, None))
    }
}

/// Build effective [`UserEffectDecisions`] from a policy plus optional explicit per-effect overrides.
pub fn build_effect_decisions(
    plan: &EffectMappingPlan,
    policy: EffectPolicy,
    overrides: Option<&UserEffectDecisions>,
) -> UserEffectDecisions {
    let mut decisions = UserEffectDecisions::default();
    if policy != EffectPolicy::Recommended {
        for fx in &plan.effects {
            // Skip/Markers policies target non-native effects only; preserve NativeAutomatic (Motion, Lumetri).
            if fx.fidelity == MappingFidelity::NativeAutomatic {
                continue;
            }
            let action = match policy {
                EffectPolicy::Recommended => fx.default_action.clone(),
                EffectPolicy::Markers => MappingAction::PlaceMarkerOnly,
                EffectPolicy::Skip => MappingAction::Skip,
            };
            decisions.actions.insert(fx.key.clone(), action);
        }
    }
    if let Some(ov) = overrides {
        for (k, v) in &ov.actions {
            decisions
                .actions
                .insert(k.trim().to_ascii_lowercase(), v.clone());
        }
    }
    decisions
}

/// Extract embedded media files from a `.otioz` archive into `<output_stem>_bundle` alongside `output_path`
/// and rewrite matching asset/clip/bin paths in `project`.
pub fn extract_otioz_bundle_media(
    project: &mut Project,
    source_archive_path: &Path,
    output_path: &Path,
) -> Result<Option<(usize, PathBuf)>, String> {
    if !source_archive_path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("otioz"))
        || !project.metadata.contains_key("otioz_embedded_media_count")
    {
        return Ok(None);
    }

    let abs_output = if output_path.is_absolute() {
        output_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(output_path)
    };
    let out_parent = abs_output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let out_stem = abs_output
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("otioz");
    let media_dest = out_parent.join(format!("{out_stem}_bundle"));
    let extracted = nle_interchange::extract_otioz_media(source_archive_path, &media_dest)
        .map_err(|e| e.to_string())?;
    if extracted.is_empty() {
        return Ok(None);
    }

    let mut path_remap = HashMap::new();
    for asset in &mut project.media_assets {
        if let Some(entry_key) = asset.metadata.get("otioz_archive_entry")
            && let Some(new_path) = extracted.get(entry_key)
        {
            let new_str = new_path.to_string_lossy().into_owned();
            path_remap.insert(asset.path.clone(), new_str.clone());
            asset.path = new_str;
        }
    }
    for seq in &mut project.sequences {
        for track in seq
            .video_tracks
            .iter_mut()
            .chain(seq.audio_tracks.iter_mut())
        {
            for clip in &mut track.clips {
                if let Some(new_str) = path_remap.get(&clip.media_path) {
                    clip.media_path = new_str.clone();
                }
            }
        }
    }
    for bin in &mut project.bins {
        for p in &mut bin.media_paths {
            if let Some(new_str) = path_remap.get(p) {
                *p = new_str.clone();
            }
        }
    }
    Ok(Some((extracted.len(), media_dest)))
}

/// Parameters controlling the unified conversion pipeline [`convert_project_owned`].
pub struct ConversionPipelineParams<'a> {
    pub output_path: &'a Path,
    pub options: ConversionOptions,
    pub effect_policy: EffectPolicy,
    pub decision_overrides: Option<&'a UserEffectDecisions>,
    pub pre_messages: Vec<ConversionMessage>,
    pub source_archive_path: Option<&'a Path>,
    pub extract_bundle_media: bool,
}

/// Run the full canonical project conversion pipeline on an owned [`Project`]:
/// 1. Optional `.otioz` embedded media extraction & path remapping
/// 2. Media path relink rules
/// 3. Optional nested/compound/multicam flattening
/// 4. Source marker vs. injected effect review marker decoupling
/// 5. Effect analysis, policy/override resolution, and decision application
/// 6. Target format serialization and unified report assembly
pub fn convert_project_owned(
    mut project: Project,
    params: ConversionPipelineParams<'_>,
) -> Result<ConversionReport, String> {
    let ConversionPipelineParams {
        output_path,
        mut options,
        effect_policy,
        decision_overrides,
        mut pre_messages,
        source_archive_path,
        extract_bundle_media,
    } = params;

    if extract_bundle_media
        && let Some(src_archive) = source_archive_path
        && let Some((count, media_dest)) =
            extract_otioz_bundle_media(&mut project, src_archive, output_path)?
    {
        pre_messages.push(ConversionMessage {
            severity: Severity::Info,
            code: "OTIOZ_MEDIA_EXTRACTED".into(),
            sequence: None,
            clip: None,
            message: format!(
                "Extracted {count} embedded .otioz media file(s) to {}",
                media_dest.display()
            ),
        });
    }

    apply_relink_rules(&mut project, &options.relink_rules);

    if project.source_format == NleFormat::FinalCutPro
        && options.fcp_note_mapping != nle_core::FcpNoteMapping::Description
    {
        for asset in &mut project.media_assets {
            options.fcp_note_mapping.apply_from_fcp(&mut asset.metadata);
        }
    }

    if options.flatten_nested_and_multicam {
        let flat = flatten_nested_and_multicam_clips(&mut project);
        pre_messages.extend(flat.messages);
        options.flatten_nested_and_multicam = false;
    }

    // Decouple original project markers (`include_markers`) from effect review markers
    // (`inject_effect_review_markers`) so disabling timeline markers never silently drops review markers.
    let preserve_source_markers = options.include_markers;
    if !preserve_source_markers && options.inject_effect_review_markers {
        for asset in &mut project.media_assets {
            asset.markers.clear();
        }
        for seq in &mut project.sequences {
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

    // Strip Lumetri/color grades up front when explicitly disabled so writers that emit
    // `clip.lumetri_effects` unconditionally (e.g. FCPXML) and effect analysis/AI-mask
    // review markers honor `include_lumetri_grades = false`.
    if !options.include_lumetri_grades {
        for seq in &mut project.sequences {
            for tr in &mut seq.video_tracks {
                for clip in &mut tr.clips {
                    clip.lumetri_effects.clear();
                }
            }
        }
    }

    let plan = analyze_project_effects(
        &project,
        &options.selected_sequence_ids,
        options.target_format,
    );
    let decisions = build_effect_decisions(&plan, effect_policy, decision_overrides);
    let fx_summary = apply_effect_decisions(
        &mut project,
        &plan,
        &decisions,
        options.inject_effect_review_markers,
    );
    if !preserve_source_markers && fx_summary.markers_injected > 0 {
        options.include_markers = true;
    }
    if fx_summary.disable_lumetri_native {
        options.include_lumetri_grades = false;
    }

    let mut report = write_project(&project, options.target_format, output_path, &options)?;
    report.effect_markers_injected = fx_summary.markers_injected;
    pre_messages.append(&mut report.messages);
    pre_messages.extend(fx_summary.messages);
    report.messages = pre_messages;
    Ok(report)
}

// ── Direct Adobe Premiere Pro Project & Production Downgrading ─────────

pub use nle_premiere::{
    DEFAULT_WRITER_PROJECT_VERSION as PREMIERE_DEFAULT_PROJECT_VERSION, DowngradeCompatibilityItem,
    DowngradeImpact, FIRST_PRODUCTION_PROJECT_VERSION as PREMIERE_FIRST_PRODUCTION_VERSION,
    LAST_DENSE_SERIALIZATION_VERSION as PREMIERE_LAST_DENSE_VERSION, PremiereDowngradePreview,
    PremiereRelease, PremiereVersionInfo, ProdsetDowngradeReport, ProductionDowngradeReport,
    PrprojDowngradeReport, default_downgraded_prodset_path, default_downgraded_production_dir,
    default_downgraded_prproj_path, format_premiere_version, inspect_premiere_version,
    is_premiere_production_dir, known_release_names as known_premiere_release_names,
    needs_field_reinsertion as premiere_needs_field_reinsertion, premiere_releases,
    preview_project_premiere_compatibility, previous_premiere_release, release_for_project_version,
    resolve_premiere_release,
};

/// Result of downgrading a Premiere Pro `.prproj`, `.prodset`, or Production folder.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PremiereDowngradeOutcome {
    Project(PrprojDowngradeReport),
    Prodset(ProdsetDowngradeReport),
    Production(ProductionDowngradeReport),
}

impl PremiereDowngradeOutcome {
    pub fn output_path(&self) -> &str {
        match self {
            Self::Project(r) => &r.output_path,
            Self::Prodset(r) => &r.output_path,
            Self::Production(r) => &r.output_dir,
        }
    }

    pub fn source_release(&self) -> &str {
        match self {
            Self::Project(r) => &r.source_release,
            Self::Prodset(r) => &r.source_release,
            Self::Production(r) => &r.source_release,
        }
    }

    pub fn target_release(&self) -> &str {
        match self {
            Self::Project(r) => &r.target_release,
            Self::Prodset(r) => &r.target_release,
            Self::Production(r) => &r.target_release,
        }
    }
}

/// Directly downgrade an Adobe Premiere Pro `.prproj`, `.prodset`, or Production folder without
/// canonical IR loss, preserving 100% of native project XML and re-inserting Premiere 2026
/// sparse bounds when crossing the v45 → v43 boundary.
///
/// - When `target_version` is `None`, targets the release one step below the source.
/// - When `output` is `None`, chooses a non-colliding sibling path next to `input`.
/// - When `overwrite` is `false`, refuses to clobber an existing `.prproj` / `.prodset` file.
///   Premiere Production folders are never overwritten in place or clobbered.
pub fn downgrade_premiere_path(
    input: &Path,
    output: Option<&Path>,
    target_version: Option<u32>,
    overwrite: bool,
) -> Result<PremiereDowngradeOutcome, String> {
    if !input.exists() {
        return Err(format!("Input path '{}' does not exist", input.display()));
    }

    if input.is_dir() {
        let dst = match output {
            Some(p) => p.to_path_buf(),
            None => {
                let info = inspect_premiere_version(input).map_err(|e| e.to_string())?;
                let effective_target = target_version.or(info.suggested_downgrade_version);
                default_downgraded_production_dir(input, effective_target)
            }
        };
        let rep = nle_premiere::downgrade_production_dir(input, &dst, target_version)
            .map_err(|e| e.to_string())?;
        return Ok(PremiereDowngradeOutcome::Production(rep));
    }

    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "prodset" {
        let dst = match output {
            Some(p) => p.to_path_buf(),
            None => {
                let info = inspect_premiere_version(input).map_err(|e| e.to_string())?;
                let effective_target = target_version.or(info.suggested_downgrade_version);
                default_downgraded_prodset_path(input, effective_target)
            }
        };
        let rep = nle_premiere::downgrade_prodset_file(input, &dst, target_version, overwrite)
            .map_err(|e| e.to_string())?;
        return Ok(PremiereDowngradeOutcome::Prodset(rep));
    }

    let dst = match output {
        Some(p) => p.to_path_buf(),
        None => {
            let info = inspect_premiere_version(input).map_err(|e| e.to_string())?;
            let effective_target = target_version.or(info.suggested_downgrade_version);
            default_downgraded_prproj_path(input, effective_target)
        }
    };
    let rep = nle_premiere::downgrade_prproj_file(input, &dst, target_version, overwrite)
        .map_err(|e| e.to_string())?;
    Ok(PremiereDowngradeOutcome::Project(rep))
}

/// Preview what features may be lost, degraded, or automatically reconstructed when downgrading a
/// `.prproj` file, `.prodset` file, or Premiere Pro Production folder to `target_version`.
pub fn preview_premiere_downgrade_path(
    input: &Path,
    target_version: Option<u32>,
) -> Result<PremiereDowngradePreview, String> {
    if !input.exists() {
        return Err(format!("Input path '{}' does not exist", input.display()));
    }
    if input.is_dir() {
        return nle_premiere::preview_production_downgrade_dir(input, target_version)
            .map_err(|e| e.to_string());
    }
    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "prodset" {
        return nle_premiere::preview_prodset_downgrade_file(input, target_version)
            .map_err(|e| e.to_string());
    }
    nle_premiere::preview_prproj_downgrade_file(input, target_version).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writable_format_and_default_targets_cover_all_extensions() {
        assert_eq!(writable_format_from_ext(".prproj"), Some(NleFormat::PremierePro));
        assert_eq!(writable_format_from_ext("DRP"), Some(NleFormat::DaVinciResolve));
        assert_eq!(writable_format_from_ext("fcpxml"), Some(NleFormat::FinalCutPro));
        assert_eq!(writable_format_from_ext("kdenlive"), Some(NleFormat::Kdenlive));
        assert_eq!(writable_format_from_ext("fcproj"), Some(NleFormat::FilmCraft));
        assert_eq!(writable_format_from_ext("osp"), Some(NleFormat::OpenShot));
        assert_eq!(writable_format_from_ext("mlt"), Some(NleFormat::Shotcut));
        assert_eq!(writable_format_from_ext("otio"), Some(NleFormat::OpenTimelineIo));
        assert_eq!(writable_format_from_ext("xml"), Some(NleFormat::Fcp7Xml));
        assert_eq!(writable_format_from_ext("edl"), Some(NleFormat::Edl));
        assert_eq!(writable_format_from_ext("aaf"), Some(NleFormat::Aaf));
        assert_eq!(writable_format_from_ext("nleproject"), Some(NleFormat::NleProject));
        assert_eq!(writable_format_from_ext("nleprojz"), Some(NleFormat::NleProject));
        assert_eq!(writable_format_from_ext("avp"), None);

        assert_eq!(
            effective_target_for(NleFormat::PremierePro, NleFormat::PremierePro),
            NleFormat::DaVinciResolve
        );
        assert_eq!(
            effective_target_for(NleFormat::DaVinciResolve, NleFormat::DaVinciResolve),
            NleFormat::PremierePro
        );
        assert_eq!(
            effective_target_for(NleFormat::PremierePro, NleFormat::FinalCutPro),
            NleFormat::FinalCutPro
        );
    }

    #[test]
    fn load_project_clamps_saturated_timing_so_every_writer_survives() {
        let dir = std::env::temp_dir().join(format!("nle_pipeline_clamp_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut project = load_demo_project().unwrap();
        let seq = &mut project.sequences[0];
        seq.start_tc_frame = i64::MAX;
        let clip = seq
            .video_tracks
            .iter_mut()
            .flat_map(|t| t.clips.iter_mut())
            .next()
            .expect("demo project has a video clip");
        clip.start_frame = i64::MAX - 10;
        clip.end_frame = i64::MAX;
        clip.source_fps = nle_core::Rational {
            num: i64::MAX,
            den: 1,
        };
        let src = dir.join("hostile.nleproject");
        write_project(&project, NleFormat::NleProject, &src, &ConversionOptions::default())
            .unwrap();

        let loaded = load_project(&src).unwrap();
        let seq = &loaded.sequences[0];
        assert_eq!(seq.start_tc_frame, nle_core::sanitize::MAX_TIMELINE_FRAMES);
        let clip = seq.video_tracks.iter().flat_map(|t| &t.clips).next().unwrap();
        assert_eq!(clip.end_frame, nle_core::sanitize::MAX_TIMELINE_FRAMES);
        assert_eq!(clip.source_fps, nle_core::Rational::default());

        for ext in [
            "prproj", "drp", "fcpxml", "kdenlive", "fcproj", "osp", "mlt", "otio", "xml", "edl",
            "aaf", "nleprojz",
        ] {
            let fmt = writable_format_from_ext(ext).unwrap();
            let out = dir.join(format!("out.{ext}"));
            // Must not panic (debug overflow checks); an Err for unrepresentable input is fine.
            let _ = write_project(&loaded, fmt, &out, &ConversionOptions::default());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn effect_policy_parse_and_pipeline_decouples_markers() {
        assert_eq!(EffectPolicy::parse("recommended").unwrap(), EffectPolicy::Recommended);
        assert_eq!(EffectPolicy::parse("MARKERS").unwrap(), EffectPolicy::Markers);
        assert_eq!(EffectPolicy::parse("skip").unwrap(), EffectPolicy::Skip);
        assert!(EffectPolicy::parse("bogus").is_err());

        let xml = nle_premiere::sample_prproj_xml();
        let project = nle_premiere::parse_prproj_xml(&xml, "Pipeline_Test").unwrap();
        let dir = std::env::temp_dir().join(format!("nle_pipeline_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("out.drp");

        let report = convert_project_owned(
            project,
            ConversionPipelineParams {
                output_path: &out,
                options: ConversionOptions {
                    target_format: NleFormat::DaVinciResolve,
                    include_markers: false,
                    inject_effect_review_markers: true,
                    ..Default::default()
                },
                effect_policy: EffectPolicy::Markers,
                decision_overrides: None,
                pre_messages: Vec::new(),
                source_archive_path: None,
                extract_bundle_media: false,
            },
        )
        .expect("convert via shared pipeline");

        assert!(out.exists());
        assert!(report.effect_markers_injected > 0);
        assert_eq!(report.markers_written, report.effect_markers_injected);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_effect_decisions_normalizes_mixed_case_overrides() {
        let xml = nle_premiere::sample_prproj_xml();
        let project = nle_premiere::parse_prproj_xml(&xml, "Override_Case_Test").unwrap();
        let plan = nle_effects::analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        let target_fx = plan
            .effects
            .iter()
            .find(|fx| fx.fidelity != nle_effects::MappingFidelity::NativeAutomatic)
            .expect("sample project should have at least one non-native effect");
        let mixed_key = target_fx.key.to_ascii_uppercase();
        let mut overrides = UserEffectDecisions::default();
        overrides.actions.insert(
            mixed_key,
            nle_effects::MappingAction::MapToEquivalent {
                target_effect_id: "resolve.custom".into(),
                target_display_name: "Custom Equivalent".into(),
                add_review_marker: false,
            },
        );
        let decisions = build_effect_decisions(&plan, EffectPolicy::Skip, Some(&overrides));
        assert!(
            matches!(
                decisions.actions.get(&target_fx.key),
                Some(nle_effects::MappingAction::MapToEquivalent { target_effect_id, .. })
                    if target_effect_id == "resolve.custom"
            ),
            "mixed-case override must replace lowercase policy entry under EffectPolicy::Skip"
        );
    }

    #[test]
    fn include_lumetri_grades_false_strips_grades_for_fcpxml_and_edl() {
        let dir =
            std::env::temp_dir().join(format!("nle_pipeline_no_grades_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xml = nle_premiere::sample_prproj_xml();

        // FCPXML output must not include color correction filters when grades are disabled
        let project_fcpxml = nle_premiere::parse_prproj_xml(&xml, "NoGrades_FCPXML").unwrap();
        let out_fcpxml = dir.join("out.fcpxml");
        convert_project_owned(
            project_fcpxml,
            ConversionPipelineParams {
                output_path: &out_fcpxml,
                options: ConversionOptions {
                    target_format: NleFormat::FinalCutPro,
                    include_lumetri_grades: false,
                    include_markers: false,
                    inject_effect_review_markers: false,
                    ..ConversionOptions::default()
                },
                effect_policy: EffectPolicy::Recommended,
                decision_overrides: None,
                pre_messages: Vec::new(),
                source_archive_path: None,
                extract_bundle_media: false,
            },
        )
        .expect("convert to fcpxml without grades");
        let fcpxml_text = std::fs::read_to_string(&out_fcpxml).unwrap();
        assert!(
            !fcpxml_text.contains("Color Board") && !fcpxml_text.contains("Color Adjustments"),
            "FCPXML output should not contain Lumetri grade filters when include_lumetri_grades=false"
        );

        // EDL output with include_lumetri_grades=false should not inject Skipped FX: Lumetri Color markers
        let mut project_edl = nle_premiere::parse_prproj_xml(&xml, "NoGrades_EDL").unwrap();
        for seq in &mut project_edl.sequences {
            for tr in seq
                .video_tracks
                .iter_mut()
                .chain(seq.audio_tracks.iter_mut())
            {
                for clip in &mut tr.clips {
                    clip.effects.clear();
                    clip.motion = nle_core::MotionTransform::default();
                }
                tr.transitions.clear();
            }
        }
        let out_edl = dir.join("out.edl");
        let report_edl = convert_project_owned(
            project_edl,
            ConversionPipelineParams {
                output_path: &out_edl,
                options: ConversionOptions {
                    target_format: NleFormat::Edl,
                    include_lumetri_grades: false,
                    include_markers: false,
                    inject_effect_review_markers: true,
                    ..ConversionOptions::default()
                },
                effect_policy: EffectPolicy::Markers,
                decision_overrides: None,
                pre_messages: Vec::new(),
                source_archive_path: None,
                extract_bundle_media: false,
            },
        )
        .expect("convert to edl without grades");
        assert_eq!(
            report_edl.effect_markers_injected, 0,
            "disabling include_lumetri_grades must not inject Lumetri skipped-FX markers"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
