mod assets;
mod audio;
mod bins;
mod multicam;
mod sequence;
mod source;
mod spine;
mod styling;
mod subtitles;
mod tracks;

#[cfg(test)]
mod tests;

use crate::error::{Diagnostic, DiagnosticSeverity, DraftError, DraftResult};
use crate::manifest::{AssetEntry, MediaManifest};
use crate::spec::DraftSpec;
use crate::time::ResolvedSpan;
use crate::transcript::Transcript;
use nle_core::{MediaAsset, MediaKind, NleFormat, Project, Rational, Sequence, SequenceKind, Track};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use self::assets::build_asset_catalog;
use self::bins::build_project_bins;
use self::multicam::compile_multicam;
use self::sequence::{compile_sequence, summarize_sequence};

#[derive(Debug, Clone, Copy, Default)]
pub struct CompileOptions {
    /// Clamp out-of-bounds source ranges and short J/L-cut handles with warnings instead of errors.
    pub clamp: bool,
    /// Treat warnings as hard errors.
    pub strict: bool,
    /// Optional project name override.
    pub project_name_override: Option<()>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceSummary {
    pub id: String,
    pub name: String,
    pub kind: SequenceKind,
    pub width: u32,
    pub height: u32,
    pub fps: String,
    pub duration_frames: i64,
    pub duration_sec: f64,
    pub duration_tc: String,
    pub video_tracks: usize,
    pub audio_tracks: usize,
    pub video_clips: usize,
    pub audio_clips: usize,
    pub subtitle_cues: usize,
    pub markers: usize,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resolved_anchors: BTreeMap<String, AnchorSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnchorSummary {
    pub start_frame: i64,
    pub end_frame: i64,
    pub start_sec: f64,
    pub end_sec: f64,
    pub start_tc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DraftReport {
    pub project_name: String,
    pub media_root: String,
    pub assets_included: usize,
    pub bins_created: usize,
    pub multicams_compiled: usize,
    pub compounds_compiled: usize,
    pub sequences: Vec<SequenceSummary>,
    pub error_count: usize,
    pub warning_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone)]
pub struct CompiledDraft {
    pub project: Project,
    pub report: DraftReport,
}

#[derive(Debug, Clone)]
pub(super) struct AssetRecord {
    pub(super) rel_path: String,
    pub(super) abs_path: PathBuf,
    pub(super) entry: AssetEntry,
    pub(super) asset: MediaAsset,
    pub(super) transcript_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub(super) struct CompiledContainer {
    pub(super) seq_id: String,
    pub(super) name: String,
    pub(super) kind: SequenceKind,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps: Rational,
    pub(super) duration_frames: i64,
    pub(super) has_video: bool,
    pub(super) has_audio: bool,
    pub(super) video_angles: Vec<String>,
    pub(super) audio_angles: Vec<String>,
    pub(super) default_audio_angle: Option<String>,
    pub(super) transcript_path: Option<PathBuf>,
    pub(super) transcript_offset_sec: f64,
}


/// Compile a `DraftSpec` + `MediaManifest` into a canonical `nle_core::Project` and `DraftReport`.
pub fn compile_draft(
    spec: &DraftSpec,
    manifest: &MediaManifest,
    media_root: &Path,
    options: CompileOptions,
    project_name_override: Option<&str>,
) -> DraftResult<CompiledDraft> {
    compile_draft_with_context(
        spec,
        manifest,
        media_root,
        options,
        project_name_override,
        &[],
        &[],
        &BTreeMap::new(),
    )
}

/// Internal variant used by `patch.rs` so appended sequences and patched tracks can reference
/// pre-existing multicams/compounds in the target project and auto-duck under existing audio tracks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_draft_with_context(
    spec: &DraftSpec,
    manifest: &MediaManifest,
    media_root: &Path,
    options: CompileOptions,
    project_name_override: Option<&str>,
    existing_sequences: &[Sequence],
    extra_duck_tracks: &[Track],
    base_anchors: &BTreeMap<String, ResolvedSpan>,
) -> DraftResult<CompiledDraft> {
    let mut diags: Vec<Diagnostic> = Vec::new();
    let project_name = project_name_override
        .map(str::to_string)
        .or_else(|| spec.project_name.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            media_root
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Draft Project")
                .to_string()
        });

    if spec.schema_version != 1 {
        diags.push(Diagnostic::warning(
            "UNSUPPORTED_SCHEMA_VERSION",
            Some("schema_version".into()),
            format!(
                "DraftSpec schema_version is {}; this compiler targets version 1.",
                spec.schema_version
            ),
        ));
    }

    // Infer a sensible fallback FPS from the manifest's first video asset (default 25fps)
    let manifest_default_fps = manifest
        .assets
        .iter()
        .find(|a| a.kind == MediaKind::Video && a.parsed_fps().is_some())
        .and_then(|a| a.parsed_fps())
        .unwrap_or(Rational::FPS_25);

    // 1. Build AssetRecord catalog from MediaManifest + apply media_annotations
    let (records, rel_to_idx) = build_asset_catalog(
        spec,
        manifest,
        media_root,
        manifest_default_fps,
        &mut diags,
    );

    let mut used_asset_indices: BTreeSet<usize> = BTreeSet::new();
    let mut containers: HashMap<String, CompiledContainer> = HashMap::new();
    for seq in existing_sequences {
        if matches!(seq.kind, SequenceKind::MulticamClip | SequenceKind::CompoundClip) {
            let video_angles: Vec<String> = seq
                .video_tracks
                .iter()
                .map(|t| t.name.clone())
                .collect();
            let audio_angles: Vec<String> = seq
                .audio_tracks
                .iter()
                .map(|t| t.name.clone())
                .collect();
            let default_audio_angle = if seq.kind == SequenceKind::MulticamClip {
                audio_angles.first().cloned()
            } else {
                None
            };
            containers.insert(
                seq.id.clone(),
                CompiledContainer {
                    seq_id: seq.id.clone(),
                    name: seq.name.clone(),
                    kind: seq.kind,
                    width: seq.width,
                    height: seq.height,
                    fps: seq.frame_rate,
                    duration_frames: seq.duration_frames.max(seq.computed_duration_frames()).max(1),
                    has_video: seq.video_tracks.iter().any(|t| !t.clips.is_empty()),
                    has_audio: seq.audio_tracks.iter().any(|t| !t.clips.is_empty()),
                    video_angles,
                    audio_angles,
                    default_audio_angle,
                    transcript_path: None,
                    transcript_offset_sec: 0.0,
                },
            );
        }
    }
    let mut compiled_sequences: Vec<Sequence> = Vec::new();
    let mut seq_summaries: Vec<SequenceSummary> = Vec::new();
    let mut transcript_cache: HashMap<PathBuf, Transcript> = HashMap::new();

    // 2. Compile Multicams
    for (mc_idx, mc_spec) in spec.multicams.iter().enumerate() {
        let diag_prefix = format!("multicams[{mc_idx}]");
        if containers.contains_key(&mc_spec.id) {
            diags.push(Diagnostic::error(
                "DUPLICATE_MULTICAM_ID",
                Some(format!("{diag_prefix}.id")),
                format!("Duplicate multicam ID '{}'", mc_spec.id),
            ));
            continue;
        }
        if let Some((mc_seq, container)) = compile_multicam(
            mc_spec,
            &diag_prefix,
            &records,
            &rel_to_idx,
            media_root,
            manifest_default_fps,
            options,
            &mut used_asset_indices,
            &mut diags,
        ) {
            seq_summaries.push(summarize_sequence(&mc_seq, BTreeMap::new()));
            containers.insert(mc_spec.id.clone(), container);
            compiled_sequences.push(mc_seq);
        }
    }

    // 3. Compile Compounds
    let explicit_cp_ids: BTreeSet<&str> = spec
        .compounds
        .iter()
        .filter_map(|c| c.id.as_deref())
        .collect();
    let mut next_auto_cp = 1usize;
    for (cp_idx, cp_spec) in spec.compounds.iter().enumerate() {
        let diag_prefix = format!("compounds[{cp_idx}]");
        let cp_id = if let Some(explicit) = &cp_spec.id {
            explicit.clone()
        } else {
            loop {
                let cand = format!("compound-{next_auto_cp}");
                next_auto_cp += 1;
                if !containers.contains_key(&cand) && !explicit_cp_ids.contains(cand.as_str()) {
                    break cand;
                }
            }
        };
        if containers.contains_key(&cp_id) {
            diags.push(Diagnostic::error(
                "DUPLICATE_COMPOUND_ID",
                Some(format!("{diag_prefix}.id")),
                format!("Duplicate compound/container ID '{cp_id}'"),
            ));
            continue;
        }
        let (seq, anchors) = compile_sequence(
            cp_spec,
            &cp_id,
            SequenceKind::CompoundClip,
            &diag_prefix,
            &records,
            &rel_to_idx,
            &containers,
            media_root,
            manifest_default_fps,
            options,
            &[],
            &BTreeMap::new(),
            &mut used_asset_indices,
            &mut transcript_cache,
            &mut diags,
        );
        let container = CompiledContainer {
            seq_id: seq.id.clone(),
            name: seq.name.clone(),
            kind: SequenceKind::CompoundClip,
            width: seq.width,
            height: seq.height,
            fps: seq.frame_rate,
            duration_frames: seq.computed_duration_frames().max(1),
            has_video: seq.video_tracks.iter().any(|t| !t.clips.is_empty()),
            has_audio: seq.audio_tracks.iter().any(|t| !t.clips.is_empty()),
            video_angles: Vec::new(),
            audio_angles: Vec::new(),
            default_audio_angle: None,
            transcript_path: None,
            transcript_offset_sec: 0.0,
        };
        seq_summaries.push(summarize_sequence(&seq, anchors));
        containers.insert(cp_id, container);
        compiled_sequences.push(seq);
    }

    // 4. Compile Output Timelines
    if spec.sequences.is_empty() {
        diags.push(Diagnostic::warning(
            "NO_SEQUENCES",
            Some("sequences".into()),
            "DraftSpec defines no sequences; project will contain bins/media only.",
        ));
    }

    let mut seen_seq_ids: BTreeSet<String> = compiled_sequences
        .iter()
        .map(|s| s.id.clone())
        .chain(containers.keys().cloned())
        .collect();

    let explicit_seq_ids: BTreeSet<&str> = spec
        .sequences
        .iter()
        .filter_map(|s| s.id.as_deref())
        .collect();
    let mut next_auto_seq = 1usize;
    for (seq_idx, seq_spec) in spec.sequences.iter().enumerate() {
        let diag_prefix = format!("sequences[{seq_idx}]");
        let seq_id = if let Some(explicit) = &seq_spec.id {
            explicit.clone()
        } else {
            loop {
                let cand = format!("seq-{next_auto_seq}");
                next_auto_seq += 1;
                if !seen_seq_ids.contains(&cand) && !explicit_seq_ids.contains(cand.as_str()) {
                    break cand;
                }
            }
        };
        if !seen_seq_ids.insert(seq_id.clone()) {
            diags.push(Diagnostic::error(
                "DUPLICATE_SEQUENCE_ID",
                Some(format!("{diag_prefix}.id")),
                format!("Duplicate sequence ID '{seq_id}'"),
            ));
            continue;
        }
        let (seq, anchors) = compile_sequence(
            seq_spec,
            &seq_id,
            SequenceKind::Timeline,
            &diag_prefix,
            &records,
            &rel_to_idx,
            &containers,
            media_root,
            manifest_default_fps,
            options,
            extra_duck_tracks,
            base_anchors,
            &mut used_asset_indices,
            &mut transcript_cache,
            &mut diags,
        );
        seq_summaries.push(summarize_sequence(&seq, anchors));
        compiled_sequences.push(seq);
    }

    // 5. Collect included MediaAssets
    let included_indices: Vec<usize> = if spec.include_unused_media {
        (0..records.len()).collect()
    } else {
        used_asset_indices.iter().copied().collect()
    };
    let media_assets: Vec<MediaAsset> = included_indices
        .iter()
        .map(|&i| records[i].asset.clone())
        .collect();

    // Warn on VFR video assets that are actually placed on a timeline
    for &idx in &used_asset_indices {
        if records[idx].entry.is_vfr {
            diags.push(Diagnostic::warning(
                "VFR_SOURCE_DETECTED",
                None,
                format!(
                    "'{}' appears to be Variable Frame Rate (VFR); Premiere Pro .prproj may require manual relink/transcode to CFR.",
                    records[idx].rel_path
                ),
            ));
        }
    }

    // 6. Build ProjectBins
    let bins = build_project_bins(
        &spec.bins,
        &records,
        &included_indices,
        &compiled_sequences,
        &rel_to_idx,
        &mut diags,
    );

    let error_count = diags
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .count();
    let warning_count = diags
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .count();

    let report = DraftReport {
        project_name: project_name.clone(),
        media_root: media_root.to_string_lossy().into_owned(),
        assets_included: media_assets.len(),
        bins_created: bins.len(),
        multicams_compiled: spec.multicams.len(),
        compounds_compiled: spec.compounds.len(),
        sequences: seq_summaries,
        error_count,
        warning_count,
        diagnostics: diags,
    };

    let project = Project {
        name: project_name,
        source_format: NleFormat::NleProject,
        source_path: None,
        color_config: Default::default(),
        scale_to_frame_size: true,
        bins,
        media_assets,
        sequences: compiled_sequences,
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    if report.error_count > 0 || (options.strict && report.warning_count > 0) {
        // Still return the compiled draft wrapped cleanly or let callers inspect diagnostics
        return Ok(CompiledDraft { project, report });
    }

    Ok(CompiledDraft { project, report })
}

pub fn fail_if_invalid(report: &DraftReport, strict: bool) -> DraftResult<()> {
    if report.error_count > 0 {
        return Err(DraftError::ValidationFailed(report.error_count));
    }
    if strict && report.warning_count > 0 {
        return Err(DraftError::ValidationFailed(report.warning_count));
    }
    Ok(())
}
