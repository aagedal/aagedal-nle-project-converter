use crate::error::{Diagnostic, DiagnosticSeverity, DraftError, DraftResult};
use crate::manifest::{AssetEntry, MediaManifest, normalize_rel_path};
use crate::spec::{
    AudioClipSpec, BinConfig, BinMode, BinSpec, DraftSpec, MarkerSpec, MulticamSpec,
    MulticamSyncMode, SequenceSpec, SpineClipSpec, SpineItem, TitleSpec, TransformSpec,
    TransitionSpec, VideoClipSpec,
};
use crate::time::{Anchor, ResolvedSpan, TimeValue, seconds_to_frames};
use crate::transcript::{
    CutTranscriptSpan, SubtitleRemapConfig, Transcript, load_transcript_file,
    remap_transcripts_to_cues,
};
use nle_core::{
    AudioBus, BlendMode, Clip, ClipSourceKind, Marker, MarkerScope, MediaAsset, MediaKind,
    MotionTransform, NleFormat, Project, ProjectBin, Rational, ScalarKeyframe, Sequence,
    SequenceKind, SubtitleCue, SubtitleTrack, TitleData, Track, TrackKind, Transition,
    frames_to_timecode, timecode_to_frames,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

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
struct AssetRecord {
    rel_path: String,
    abs_path: PathBuf,
    entry: AssetEntry,
    asset: MediaAsset,
    transcript_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct CompiledContainer {
    seq_id: String,
    name: String,
    kind: SequenceKind,
    width: u32,
    height: u32,
    fps: Rational,
    duration_frames: i64,
    has_video: bool,
    has_audio: bool,
    video_angles: Vec<String>,
    audio_angles: Vec<String>,
    default_audio_angle: Option<String>,
    transcript_path: Option<PathBuf>,
    transcript_offset_sec: f64,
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
    )
}

/// Internal variant used by `patch.rs` so appended sequences and patched tracks can reference
/// pre-existing multicams/compounds in the target project and auto-duck under existing audio tracks.
pub(crate) fn compile_draft_with_context(
    spec: &DraftSpec,
    manifest: &MediaManifest,
    media_root: &Path,
    options: CompileOptions,
    project_name_override: Option<&str>,
    existing_sequences: &[Sequence],
    extra_duck_tracks: &[Track],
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
    let mut records: Vec<AssetRecord> = Vec::with_capacity(manifest.assets.len());
    let mut rel_to_idx: HashMap<String, usize> = HashMap::new();

    for (i, entry) in manifest.assets.iter().enumerate() {
        let rel = normalize_rel_path(&entry.path);
        let abs = entry.resolved_absolute_path(media_root);
        let explicit_fps = entry.parsed_fps();
        let fps = explicit_fps.unwrap_or(manifest_default_fps);
        let dur_frames = if entry.kind == MediaKind::Image {
            (fps.as_f64() * 300.0).round() as i64
        } else if explicit_fps.is_some() && entry.duration_frames > 0 {
            entry.duration_frames
        } else if entry.duration_sec > 0.0 {
            (entry.duration_sec * fps.as_f64()).round().max(1.0) as i64
        } else if entry.duration_frames > 0 {
            ((entry.duration_frames as f64 / Rational::FPS_25.as_f64()) * fps.as_f64())
                .round()
                .max(1.0) as i64
        } else {
            1
        };
        let bwf_samples = entry
            .metadata
            .get("BWF TimeReference")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&s| s > 0);
        let source_tc_frame = if explicit_fps.is_some() {
            entry.start_tc_frame
        } else if let Some(samples) = bwf_samples
            && entry.audio_sample_rate > 0
        {
            ((samples as f64 / entry.audio_sample_rate as f64) * fps.as_f64()).round() as i64
        } else if let Some(tc) = entry.start_tc.as_deref()
            && let Some(parsed) = timecode_to_frames(tc, fps)
        {
            parsed
        } else if entry.start_tc_frame != 0 {
            ((entry.start_tc_frame as f64 / Rational::FPS_25.as_f64()) * fps.as_f64()).round()
                as i64
        } else {
            0
        };
        let tc_str = if explicit_fps.is_some() {
            entry
                .start_tc
                .clone()
                .unwrap_or_else(|| frames_to_timecode(source_tc_frame, fps))
        } else {
            frames_to_timecode(source_tc_frame, fps)
        };
        let display_name = Path::new(&rel)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&rel)
            .to_string();

        let asset = MediaAsset {
            id: format!("asset-{:04}", i + 1),
            name: display_name,
            path: abs.to_string_lossy().into_owned(),
            proxy_path: None,
            media_kind: entry.kind,
            width: entry.width,
            height: entry.height,
            frame_rate: fps,
            duration_frames: dur_frames,
            source_tc_frame,
            source_tc_string: tc_str,
            audio_channels: entry.audio_channels,
            audio_sample_rate: if entry.audio_channels > 0 && entry.audio_sample_rate == 0 {
                48_000
            } else {
                entry.audio_sample_rate
            },
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            color_space: entry.color_space.clone(),
            video_codec: entry.video_codec.clone(),
            audio_codec: entry.audio_codec.clone(),
            alpha_mode: Default::default(),
            data_levels: Default::default(),
            pixel_aspect_ratio: entry.pixel_aspect_ratio,
            rotation_deg: entry.rotation_deg,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: entry.metadata.clone(),
            custom_metadata: BTreeMap::new(),
        };

        let transcript_path = entry
            .transcript
            .as_deref()
            .map(|t| resolve_path(media_root, t));

        rel_to_idx.insert(rel.clone(), records.len());
        records.push(AssetRecord {
            rel_path: rel,
            abs_path: abs,
            entry: entry.clone(),
            asset,
            transcript_path,
        });
    }

    // Apply media_annotations
    for (ann_idx, ann) in spec.media_annotations.iter().enumerate() {
        let path_prefix = format!("media_annotations[{ann_idx}]");
        let Some(rec_idx) = lookup_asset_index(&records, &rel_to_idx, &ann.media) else {
            diags.push(Diagnostic::warning(
                "ANNOTATION_MEDIA_NOT_FOUND",
                Some(format!("{path_prefix}.media")),
                format!("Annotated media '{}' was not found in manifest", ann.media),
            ));
            continue;
        };
        let rec = &mut records[rec_idx];
        if let Some(name) = &ann.name {
            rec.asset.name = name.clone();
        }
        if let Some(tr) = &ann.transcript {
            rec.transcript_path = Some(resolve_path(media_root, tr));
        }
        if let Some(px) = &ann.proxy {
            rec.asset.proxy_path = Some(resolve_path(media_root, px).to_string_lossy().into_owned());
        }
        if let Some(fps_spec) = &ann.fps_override {
            match fps_spec.resolve() {
                Ok(Some(r)) => {
                    let old_fps = rec.asset.frame_rate;
                    rec.asset.frame_rate = r;
                    if rec.entry.duration_sec > 0.0 {
                        rec.asset.duration_frames =
                            (rec.entry.duration_sec * r.as_f64()).round().max(1.0) as i64;
                    }
                    if let Some(ref tc_str) = rec.entry.start_tc {
                        if let Some(f) = timecode_to_frames(tc_str, r) {
                            rec.asset.source_tc_frame = f;
                            rec.asset.source_tc_string = frames_to_timecode(f, r);
                            rec.entry.start_tc_frame = f;
                        } else if rec.asset.source_tc_frame > 0 {
                            let rescaled = convert_frames(rec.asset.source_tc_frame, old_fps, r);
                            rec.asset.source_tc_frame = rescaled;
                            rec.asset.source_tc_string = frames_to_timecode(rescaled, r);
                            rec.entry.start_tc_frame = rescaled;
                        }
                    } else if rec.asset.source_tc_frame > 0 {
                        let rescaled = convert_frames(rec.asset.source_tc_frame, old_fps, r);
                        rec.asset.source_tc_frame = rescaled;
                        rec.asset.source_tc_string = frames_to_timecode(rescaled, r);
                        rec.entry.start_tc_frame = rescaled;
                    }
                }
                Ok(None) => {}
                Err(e) => diags.push(Diagnostic::error(
                    "INVALID_FPS",
                    Some(format!("{path_prefix}.fps_override")),
                    e,
                )),
            }
        }
        if let Some(tc) = &ann.start_tc_override {
            match timecode_to_frames(tc, rec.asset.frame_rate) {
                Some(f) => {
                    rec.asset.source_tc_frame = f;
                    rec.asset.source_tc_string = tc.clone();
                    rec.entry.has_embedded_tc = true;
                    rec.entry.start_tc_frame = f;
                    rec.entry.start_tc = Some(tc.clone());
                }
                None => diags.push(Diagnostic::error(
                    "INVALID_TIMECODE",
                    Some(format!("{path_prefix}.start_tc_override")),
                    format!("Invalid SMPTE timecode '{tc}'"),
                )),
            }
        }
        if let Some(par) = ann.par_override {
            rec.asset.pixel_aspect_ratio = Some(par);
        }
        if let Some(gt) = ann.good_take {
            rec.asset
                .metadata
                .insert("Good Take".into(), if gt { "1" } else { "0" }.into());
        }
        if let Some(v) = &ann.scene {
            rec.asset.metadata.insert("Scene".into(), v.clone());
        }
        if let Some(v) = &ann.shot {
            rec.asset.metadata.insert("Shot".into(), v.clone());
        }
        if let Some(v) = &ann.take {
            rec.asset.metadata.insert("Take".into(), v.clone());
        }
        if let Some(v) = &ann.angle {
            rec.asset.metadata.insert("Angle".into(), v.clone());
        }
        if let Some(v) = &ann.camera {
            rec.asset.metadata.insert("Camera #".into(), v.clone());
        }
        if let Some(v) = &ann.description {
            rec.asset.metadata.insert("Description".into(), v.clone());
        }
        if let Some(v) = &ann.comments {
            rec.asset.metadata.insert("Comments".into(), v.clone());
        }
        if !ann.keywords.is_empty() {
            rec.asset
                .metadata
                .insert("Keywords".into(), ann.keywords.join(", "));
        }
        for (k, v) in &ann.metadata {
            rec.asset.metadata.insert(k.clone(), v.clone());
        }
    }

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

#[allow(clippy::too_many_arguments)]
fn compile_multicam(
    spec: &MulticamSpec,
    diag_prefix: &str,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    media_root: &Path,
    default_fps: Rational,
    options: CompileOptions,
    used_assets: &mut BTreeSet<usize>,
    diags: &mut Vec<Diagnostic>,
) -> Option<(Sequence, CompiledContainer)> {
    if spec.angles.is_empty() {
        diags.push(Diagnostic::error(
            "EMPTY_MULTICAM",
            Some(format!("{diag_prefix}.angles")),
            format!("Multicam '{}' has no angles", spec.name),
        ));
        return None;
    }

    // Gather all referenced assets first to infer auto FPS / resolution and TC sync base
    struct RawAngleClip {
        angle_idx: usize,
        clip_idx: usize,
        asset_idx: usize,
        offset_spec: Option<TimeValue>,
        source_in: Option<TimeValue>,
        source_out: Option<TimeValue>,
    }

    let mut raw_clips: Vec<RawAngleClip> = Vec::new();
    for (a_idx, angle) in spec.angles.iter().enumerate() {
        let a_path = format!("{diag_prefix}.angles[{a_idx}]");
        if let Some(m) = &angle.media {
            if let Some(asset_idx) = lookup_asset_index(records, rel_to_idx, m) {
                used_assets.insert(asset_idx);
                raw_clips.push(RawAngleClip {
                    angle_idx: a_idx,
                    clip_idx: 0,
                    asset_idx,
                    offset_spec: angle.offset.clone(),
                    source_in: None,
                    source_out: None,
                });
            } else {
                diags.push(Diagnostic::error(
                    "MEDIA_NOT_FOUND",
                    Some(format!("{a_path}.media")),
                    format!("Media '{m}' not found in manifest"),
                ));
            }
        }
        for (c_idx, ac) in angle.clips.iter().enumerate() {
            if let Some(asset_idx) = lookup_asset_index(records, rel_to_idx, &ac.media) {
                used_assets.insert(asset_idx);
                raw_clips.push(RawAngleClip {
                    angle_idx: a_idx,
                    clip_idx: c_idx,
                    asset_idx,
                    offset_spec: ac.offset.clone().or_else(|| angle.offset.clone()),
                    source_in: ac.source_in.clone(),
                    source_out: ac.source_out.clone(),
                });
            } else {
                diags.push(Diagnostic::error(
                    "MEDIA_NOT_FOUND",
                    Some(format!("{a_path}.clips[{c_idx}].media")),
                    format!("Media '{}' not found in manifest", ac.media),
                ));
            }
        }
        if angle.media.is_none() && angle.clips.is_empty() {
            diags.push(Diagnostic::error(
                "EMPTY_MULTICAM_ANGLE",
                Some(a_path),
                format!("Multicam angle '{}' specifies neither 'media' nor 'clips'", angle.name),
            ));
        }
    }

    let first_video_asset = raw_clips
        .iter()
        .map(|rc| &records[rc.asset_idx])
        .find(|r| r.asset.media_kind == MediaKind::Video && r.asset.width > 0);

    let mc_fps = match spec.fps.resolve() {
        Ok(Some(r)) => r,
        Ok(None) => first_video_asset
            .map(|r| r.asset.frame_rate)
            .unwrap_or(default_fps),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_FPS",
                Some(format!("{diag_prefix}.fps")),
                e,
            ));
            default_fps
        }
    };
    let (mc_w, mc_h) = match spec.resolution.resolve() {
        Ok(Some(dims)) => dims,
        Ok(None) => first_video_asset
            .map(|r| (r.asset.width, r.asset.height))
            .unwrap_or((1920, 1080)),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_RESOLUTION",
                Some(format!("{diag_prefix}.resolution")),
                e,
            ));
            (1920, 1080)
        }
    };

    // Determine earliest TC start in seconds for Timecode sync mode
    let mut min_tc_sec: Option<f64> = None;
    if spec.sync == MulticamSyncMode::Timecode {
        for rc in &raw_clips {
            let rec = &records[rc.asset_idx];
            if rec.entry.has_embedded_tc {
                let sec = rec.asset.source_tc_frame as f64 / rec.asset.frame_rate.as_f64();
                min_tc_sec = Some(match min_tc_sec {
                    Some(cur) => cur.min(sec),
                    None => sec,
                });
            } else {
                diags.push(Diagnostic::warning(
                    "MULTICAM_MISSING_TC",
                    Some(format!("{diag_prefix}.angles[{}]", rc.angle_idx)),
                    format!(
                        "Multicam '{}' uses timecode sync but '{}' has no embedded timecode; placing at offset 0.",
                        spec.name, rec.rel_path
                    ),
                ));
            }
        }
    }
    let tc_base_sec = min_tc_sec.unwrap_or(0.0);

    struct ResolvedAngleClip {
        angle_idx: usize,
        asset_idx: usize,
        src_in: i64,
        src_out: i64,
        raw_start_frame: i64,
        dur_mc_frames: i64,
    }

    let mut resolved_clips: Vec<ResolvedAngleClip> = Vec::with_capacity(raw_clips.len());
    for (a_idx, _angle) in spec.angles.iter().enumerate() {
        for rc in raw_clips.iter().filter(|rc| rc.angle_idx == a_idx) {
            let rec = &records[rc.asset_idx];
            let c_path = format!("{diag_prefix}.angles[{a_idx}].clips[{}]", rc.clip_idx);
            let src_fps = rec.asset.frame_rate;
            let src_dur = rec.asset.duration_frames.max(1);

            let src_in = match &rc.source_in {
                Some(tv) => match tv.to_source_frames(src_fps, rec.asset.source_tc_frame) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.in")), e));
                        0
                    }
                },
                None => 0,
            };
            let src_out = match &rc.source_out {
                Some(tv) => match tv.to_source_frames(src_fps, rec.asset.source_tc_frame) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.out")), e));
                        src_dur
                    }
                },
                None => src_dur,
            };
            let (src_in, src_out) = validate_source_range(
                src_in,
                src_out,
                src_dur,
                rec.asset.media_kind == MediaKind::Image,
                &rec.rel_path,
                &c_path,
                options.clamp,
                diags,
            );
            if src_out <= src_in {
                continue;
            }

            let explicit_off_frames = match &rc.offset_spec {
                Some(tv) => match tv.to_relative_frames(mc_fps) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.offset")), e));
                        0
                    }
                },
                None => 0,
            };

            let raw_start_frame = match spec.sync {
                MulticamSyncMode::Timecode => {
                    let tc_off = if rec.entry.has_embedded_tc {
                        let sec = rec.asset.source_tc_frame.saturating_add(src_in) as f64
                            / src_fps.as_f64().max(1e-6);
                        ((sec - tc_base_sec) * mc_fps.as_f64())
                            .round()
                            .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                            as i64
                    } else {
                        0
                    };
                    tc_off.saturating_add(explicit_off_frames)
                }
                MulticamSyncMode::Start | MulticamSyncMode::Offset => explicit_off_frames,
            };

            let dur_mc_frames = convert_frames(src_out.saturating_sub(src_in), src_fps, mc_fps).max(1);
            resolved_clips.push(ResolvedAngleClip {
                angle_idx: a_idx,
                asset_idx: rc.asset_idx,
                src_in,
                src_out,
                raw_start_frame,
                dur_mc_frames,
            });
        }
    }

    // Shift all clips uniformly so negative offsets preserve inter-angle sync while starting >= 0.
    let min_raw_start = resolved_clips
        .iter()
        .map(|c| c.raw_start_frame)
        .min()
        .unwrap_or(0);
    let global_shift = min_raw_start.saturating_neg().max(0);

    let mut video_tracks: Vec<Track> = Vec::new();
    let mut audio_tracks: Vec<Track> = Vec::new();
    let mut video_angles: Vec<String> = Vec::new();
    let mut audio_angles: Vec<String> = Vec::new();
    let mut clip_counter = 1usize;

    for (a_idx, angle) in spec.angles.iter().enumerate() {
        let angle_clips: Vec<&ResolvedAngleClip> = resolved_clips
            .iter()
            .filter(|rc| rc.angle_idx == a_idx)
            .collect();
        if angle_clips.is_empty() {
            continue;
        }

        let any_video = angle_clips
            .iter()
            .any(|rc| records[rc.asset_idx].asset.media_kind != MediaKind::Audio);
        let any_audio = angle_clips
            .iter()
            .any(|rc| records[rc.asset_idx].asset.audio_channels > 0);
        let include_video = angle.video.unwrap_or(any_video);
        let include_audio = angle.audio.unwrap_or(any_audio);

        let mut v_clips: Vec<Clip> = Vec::new();
        let mut a_clips: Vec<Clip> = Vec::new();
        let mut max_channels = angle.audio_channels.unwrap_or(0);

        for rc in angle_clips {
            let rec = &records[rc.asset_idx];
            let start_frame = rc.raw_start_frame.saturating_add(global_shift);
            let end_frame = start_frame.saturating_add(rc.dur_mc_frames);
            let src_in = rc.src_in;
            let src_out = rc.src_out;

            let link_id = if include_video
                && include_audio
                && rec.asset.media_kind != MediaKind::Audio
                && rec.asset.audio_channels > 0
            {
                Some(format!("mc-{}-link-{clip_counter}", spec.id))
            } else {
                None
            };

            if include_video && rec.asset.media_kind != MediaKind::Audio {
                let mut clip = make_base_media_clip(
                    format!("mc-{}-v-{clip_counter}", spec.id),
                    rec,
                    start_frame,
                    end_frame,
                    src_in,
                    src_out,
                );
                clip.link_group_id = link_id.clone();
                v_clips.push(clip);
            }
            if include_audio && rec.asset.audio_channels > 0 {
                max_channels = max_channels.max(rec.asset.audio_channels);
                let mut clip = make_base_media_clip(
                    format!("mc-{}-a-{clip_counter}", spec.id),
                    rec,
                    start_frame,
                    end_frame,
                    src_in,
                    src_out,
                );
                clip.media_kind = MediaKind::Audio;
                clip.link_group_id = link_id;
                a_clips.push(clip);
            }
            clip_counter += 1;
        }

        if include_video && !v_clips.is_empty() {
            v_clips.sort_by_key(|c| c.start_frame);
            check_track_overlaps(
                &v_clips,
                &format!("multicam '{}' angle '{}'", spec.name, angle.name),
                &format!("{diag_prefix}.angles[{a_idx}]"),
                diags,
            );
            video_angles.push(angle.name.clone());
            video_tracks.push(Track {
                index: video_tracks.len() + 1,
                kind: TrackKind::Video,
                name: angle.name.clone(),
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
                clips: v_clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            });
        }

        if include_audio && !a_clips.is_empty() {
            a_clips.sort_by_key(|c| c.start_frame);
            check_track_overlaps(
                &a_clips,
                &format!("multicam '{}' audio angle '{}'", spec.name, angle.name),
                &format!("{diag_prefix}.angles[{a_idx}]"),
                diags,
            );
            audio_angles.push(angle.name.clone());
            audio_tracks.push(Track {
                index: audio_tracks.len() + 1,
                kind: TrackKind::Audio,
                name: angle.name.clone(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: max_channels.max(1),
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: a_clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            });
        }
    }

    // Validate default_audio_angle if provided
    if let Some(ref da) = spec.default_audio_angle
        && !da.eq_ignore_ascii_case("follow_video")
        && !audio_angles.iter().any(|a| a.eq_ignore_ascii_case(da))
    {
        diags.push(Diagnostic::error(
            "UNKNOWN_MULTICAM_AUDIO_ANGLE",
            Some(format!("{diag_prefix}.default_audio_angle")),
            format!(
                "default_audio_angle '{}' does not match any audio angle in multicam '{}' (available: {})",
                da,
                spec.name,
                audio_angles.join(", ")
            ),
        ));
    }

    let mut mc_seq = Sequence {
        id: spec.id.clone(),
        name: spec.name.clone(),
        kind: SequenceKind::MulticamClip,
        width: mc_w,
        height: mc_h,
        frame_rate: mc_fps,
        duration_frames: 0,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks,
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    mc_seq.duration_frames = mc_seq.computed_duration_frames().max(1);

    let clip_offset_sec = |rc: &ResolvedAngleClip| -> f64 {
        let start_frame = rc.raw_start_frame.saturating_add(global_shift);
        let src_fps = records[rc.asset_idx].asset.frame_rate.as_f64().max(1e-6);
        let mc_start_sec = start_frame as f64 / mc_fps.as_f64().max(1e-6);
        let src_in_sec = rc.src_in as f64 / src_fps;
        mc_start_sec - src_in_sec
    };

    let (transcript_path, transcript_offset_sec) = if let Some(t) = spec.transcript.as_deref() {
        let resolved_tr = resolve_path(media_root, t);
        // If `spec.transcript` matches an angle clip's paired transcript (e.g. set by `init-draft`
        // from the master audio angle), preserve that specific clip's synced multicam offset.
        let matched_offset = resolved_clips
            .iter()
            .find(|rc| {
                records[rc.asset_idx]
                    .transcript_path
                    .as_ref()
                    .is_some_and(|p| p == &resolved_tr)
            })
            .map(clip_offset_sec)
            .unwrap_or(0.0);
        (Some(resolved_tr), matched_offset)
    } else {
        // Resolve transcript from `default_audio_angle` first, then any angle that has a clip with
        // a paired transcript, preserving that specific clip's synced multicam offset (`mc_start_sec - src_in_sec`).
        let resolve_angle_transcript = |a_idx: usize| -> Option<(Option<PathBuf>, f64)> {
            let rc = resolved_clips
                .iter()
                .find(|rc| rc.angle_idx == a_idx && records[rc.asset_idx].transcript_path.is_some())?;
            let tr_path = records[rc.asset_idx].transcript_path.clone()?;
            Some((Some(tr_path), clip_offset_sec(rc)))
        };

        spec.default_audio_angle
            .as_deref()
            .and_then(|da| spec.angles.iter().position(|a| a.name.eq_ignore_ascii_case(da)))
            .and_then(resolve_angle_transcript)
            .or_else(|| (0..spec.angles.len()).find_map(resolve_angle_transcript))
            .unwrap_or((None, 0.0))
    };

    let container = CompiledContainer {
        seq_id: mc_seq.id.clone(),
        name: mc_seq.name.clone(),
        kind: SequenceKind::MulticamClip,
        width: mc_seq.width,
        height: mc_seq.height,
        fps: mc_seq.frame_rate,
        duration_frames: mc_seq.duration_frames,
        has_video: !mc_seq.video_tracks.is_empty(),
        has_audio: !mc_seq.audio_tracks.is_empty(),
        video_angles,
        audio_angles,
        default_audio_angle: spec.default_audio_angle.clone(),
        transcript_path,
        transcript_offset_sec,
    };

    Some((mc_seq, container))
}

#[allow(clippy::too_many_arguments)]
fn compile_sequence(
    spec: &SequenceSpec,
    seq_id: &str,
    kind: SequenceKind,
    diag_prefix: &str,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    media_root: &Path,
    default_fps: Rational,
    options: CompileOptions,
    extra_duck_tracks: &[Track],
    used_assets: &mut BTreeSet<usize>,
    transcript_cache: &mut HashMap<PathBuf, Transcript>,
    diags: &mut Vec<Diagnostic>,
) -> (Sequence, BTreeMap<String, ResolvedSpan>) {
    // Infer auto FPS & resolution from the first referenced video asset/container in the sequence
    let inferred = infer_sequence_format(spec, records, rel_to_idx, containers);
    let seq_fps = match spec.fps.resolve() {
        Ok(Some(r)) => r,
        Ok(None) => inferred.map(|(fps, _, _)| fps).unwrap_or(default_fps),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_FPS",
                Some(format!("{diag_prefix}.fps")),
                e,
            ));
            default_fps
        }
    };
    let (seq_w, seq_h) = match spec.resolution.resolve() {
        Ok(Some(dims)) => dims,
        Ok(None) => inferred
            .filter(|(_, w, h)| *w > 0 && *h > 0)
            .map(|(_, w, h)| (w, h))
            .unwrap_or((1920, 1080)),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_RESOLUTION",
                Some(format!("{diag_prefix}.resolution")),
                e,
            ));
            (1920, 1080)
        }
    };
    let start_tc_frame = timecode_to_frames(&spec.start_tc, seq_fps).unwrap_or_else(|| {
        diags.push(Diagnostic::warning(
            "INVALID_START_TC",
            Some(format!("{diag_prefix}.start_tc")),
            format!("Invalid start_tc '{}'; defaulting to 00:00:00:00", spec.start_tc),
        ));
        0
    });
    let default_still_frames = seconds_to_frames(spec.default_still_duration.max(0.1), seq_fps)
        .unwrap_or(125)
        .max(1);

    // Build audio buses
    let mut audio_buses: Vec<AudioBus> = Vec::new();
    let mut bus_lookup: HashMap<String, String> = HashMap::new();
    for b in &spec.audio_buses {
        bus_lookup.insert(b.id.to_ascii_lowercase(), b.id.clone());
        bus_lookup.insert(b.name.to_ascii_lowercase(), b.id.clone());
        audio_buses.push(AudioBus {
            id: b.id.clone(),
            name: b.name.clone(),
            channels: b.channels.max(1),
            is_main: b.is_main,
            parent_bus_id: b.parent.clone(),
        });
    }

    let mut video_tracks_map: BTreeMap<usize, Track> = BTreeMap::new();
    let mut audio_tracks_map: BTreeMap<usize, Track> = BTreeMap::new();
    let mut anchors: BTreeMap<String, ResolvedSpan> = BTreeMap::new();
    let mut transcript_spans: Vec<CutTranscriptSpan> = Vec::new();
    let mut clip_uid = 1usize;

    let has_spine = !spec.spine.is_empty();
    if has_spine {
        ensure_track(&mut video_tracks_map, 1, TrackKind::Video, "V1", 0);
        ensure_track(&mut audio_tracks_map, 1, TrackKind::Audio, "A1", 2);

        let mut cursor_frame = 0i64;
        let mut l_cut_audio_clip_ids: BTreeSet<String> = BTreeSet::new();
        for (item_idx, item) in spec.spine.iter().enumerate() {
            let item_path = format!("{diag_prefix}.spine[{item_idx}]");
            match item {
                SpineItem::Gap(g) => {
                    let dur = match g.gap.to_relative_frames(seq_fps) {
                        Ok(f) if f > 0 => f,
                        Ok(_) => {
                            diags.push(Diagnostic::error(
                                "INVALID_GAP",
                                Some(format!("{item_path}.gap")),
                                "Gap duration must be > 0",
                            ));
                            continue;
                        }
                        Err(e) => {
                            diags.push(Diagnostic::error(
                                "INVALID_TIME",
                                Some(format!("{item_path}.gap")),
                                e,
                            ));
                            continue;
                        }
                    };
                    let start = cursor_frame;
                    let end = cursor_frame + dur;
                    if let Some(id) = &g.id {
                        register_anchor(&mut anchors, id, start, end, &item_path, diags);
                    }
                    cursor_frame = end;
                }
                SpineItem::Clip(sc) => {
                    compile_spine_clip(
                        sc,
                        &item_path,
                        seq_id,
                        seq_fps,
                        default_still_frames,
                        records,
                        rel_to_idx,
                        containers,
                        options,
                        &mut cursor_frame,
                        &mut clip_uid,
                        &mut video_tracks_map,
                        &mut audio_tracks_map,
                        &mut l_cut_audio_clip_ids,
                        &mut anchors,
                        used_assets,
                        &mut transcript_spans,
                        transcript_cache,
                        diags,
                    );
                }
            }
        }
        // Resolve J/L-cut roll trims cleanly on spine A1 so audio_in_offset < 0 or
        // audio_out_offset > 0 rolls the adjacent edit point instead of colliding.
        if let Some(a1) = audio_tracks_map.get_mut(&1) {
            roll_trim_spine_audio(&mut a1.clips, seq_fps, &l_cut_audio_clip_ids);
        }
    }

    // Track pending audio ducking directives until all audio tracks are populated
    struct PendingDuck {
        track_idx: usize,
        clip_idx: usize,
        target_tracks: Vec<String>,
        duck_db: f64,
        ramp_sec: f64,
        diag_path: String,
    }
    let mut pending_ducks: Vec<PendingDuck> = Vec::new();

    // Compile explicit video tracks (reserve explicit indices up front so auto-assigned tracks never collide)
    let explicit_v_indices: BTreeSet<usize> =
        spec.video_tracks.iter().filter_map(|vt| vt.index).collect();
    let mut next_auto_v = if has_spine { 2 } else { 1 };
    for (vt_pos, vt_spec) in spec.video_tracks.iter().enumerate() {
        let vt_path = format!("{diag_prefix}.video_tracks[{vt_pos}]");
        let t_idx = match vt_spec.index {
            Some(0) => {
                diags.push(Diagnostic::error(
                    "INVALID_TRACK_INDEX",
                    Some(format!("{vt_path}.index")),
                    "Track indices are 1-based (V1 = 1, V2 = 2, ...)",
                ));
                continue;
            }
            Some(1) if has_spine => {
                diags.push(Diagnostic::error(
                    "TRACK_CONFLICT_WITH_SPINE",
                    Some(format!("{vt_path}.index")),
                    "video_tracks index 1 (V1) conflicts with non-empty 'spine'; use index >= 2 or omit 'spine'.",
                ));
                continue;
            }
            Some(i) => i,
            None => {
                while video_tracks_map.contains_key(&next_auto_v)
                    || explicit_v_indices.contains(&next_auto_v)
                {
                    next_auto_v += 1;
                }
                let chosen = next_auto_v;
                next_auto_v += 1;
                chosen
            }
        };
        let t_name = vt_spec
            .name
            .clone()
            .unwrap_or_else(|| format!("V{t_idx}"));
        let tr = ensure_track(&mut video_tracks_map, t_idx, TrackKind::Video, &t_name, 0);
        tr.name = t_name;
        tr.enabled = vt_spec.enabled;
        tr.locked = vt_spec.locked;

        let mut track_cursor = 0i64;
        for (c_pos, vc) in vt_spec.clips.iter().enumerate() {
            let c_path = format!("{vt_path}.clips[{c_pos}]");
            compile_video_track_clip(
                vc,
                t_idx,
                &c_path,
                seq_id,
                seq_fps,
                start_tc_frame,
                default_still_frames,
                records,
                rel_to_idx,
                containers,
                options,
                &mut track_cursor,
                &mut clip_uid,
                &mut video_tracks_map,
                &mut audio_tracks_map,
                &mut anchors,
                used_assets,
                &mut transcript_spans,
                transcript_cache,
                diags,
            );
        }
        // Track-level markers
        for (m_pos, m) in vt_spec.markers.iter().enumerate() {
            if let Some(marker) = resolve_marker(
                m,
                MarkerScope::Track,
                seq_fps,
                start_tc_frame,
                &anchors,
                &format!("{vt_path}.markers[{m_pos}]"),
                diags,
            ) && let Some(t) = video_tracks_map.get_mut(&t_idx)
            {
                t.markers.push(marker);
            }
        }
    }

    // Compile explicit audio tracks (reserve explicit indices up front so auto-assigned tracks never collide)
    let explicit_a_indices: BTreeSet<usize> =
        spec.audio_tracks.iter().filter_map(|at| at.index).collect();
    let mut next_auto_a = if has_spine { 2 } else { 1 };
    for (at_pos, at_spec) in spec.audio_tracks.iter().enumerate() {
        let at_path = format!("{diag_prefix}.audio_tracks[{at_pos}]");
        let t_idx = match at_spec.index {
            Some(0) => {
                diags.push(Diagnostic::error(
                    "INVALID_TRACK_INDEX",
                    Some(format!("{at_path}.index")),
                    "Track indices are 1-based (A1 = 1, A2 = 2, ...)",
                ));
                continue;
            }
            Some(1) if has_spine => {
                diags.push(Diagnostic::error(
                    "TRACK_CONFLICT_WITH_SPINE",
                    Some(format!("{at_path}.index")),
                    "audio_tracks index 1 (A1) conflicts with non-empty 'spine'; use index >= 2 or omit 'spine'.",
                ));
                continue;
            }
            Some(i) => i,
            None => {
                while audio_tracks_map.contains_key(&next_auto_a)
                    || explicit_a_indices.contains(&next_auto_a)
                {
                    next_auto_a += 1;
                }
                let chosen = next_auto_a;
                next_auto_a += 1;
                chosen
            }
        };
        let t_name = at_spec
            .name
            .clone()
            .unwrap_or_else(|| format!("A{t_idx}"));
        let tr = ensure_track(
            &mut audio_tracks_map,
            t_idx,
            TrackKind::Audio,
            &t_name,
            at_spec.channels.max(1),
        );
        tr.name = t_name;
        tr.audio_channels = at_spec.channels.max(1);
        tr.enabled = at_spec.enabled;
        tr.locked = at_spec.locked;
        tr.muted = at_spec.muted;
        tr.solo = at_spec.solo;
        if let Some(bus_ref) = &at_spec.bus {
            if let Some(bus_id) = bus_lookup.get(&bus_ref.to_ascii_lowercase()) {
                tr.output_bus_id = Some(bus_id.clone());
            } else {
                diags.push(Diagnostic::warning(
                    "UNKNOWN_AUDIO_BUS",
                    Some(format!("{at_path}.bus")),
                    format!("Audio bus '{bus_ref}' not defined in sequence audio_buses"),
                ));
            }
        }

        let mut track_cursor = 0i64;
        for (c_pos, ac) in at_spec.clips.iter().enumerate() {
            let c_path = format!("{at_path}.clips[{c_pos}]");
            let emitted_idx = compile_audio_track_clip(
                ac,
                t_idx,
                &c_path,
                seq_id,
                seq_fps,
                start_tc_frame,
                records,
                rel_to_idx,
                containers,
                options,
                &mut track_cursor,
                &mut clip_uid,
                &mut audio_tracks_map,
                &mut anchors,
                used_assets,
                diags,
            );
            if let Some(ci) = emitted_idx {
                let mut targets = ac.duck_under_tracks.clone();
                let mut duck_db = ac.duck_db;
                if let Some(sp_db) = ac.duck_under_spine_db {
                    if targets.is_empty() {
                        targets.push("A1".into());
                    }
                    duck_db.get_or_insert(sp_db);
                }
                if !targets.is_empty()
                    && let Some(db) = duck_db
                    && db.abs() > 0.05
                {
                    pending_ducks.push(PendingDuck {
                        track_idx: t_idx,
                        clip_idx: ci,
                        target_tracks: targets,
                        duck_db: if db > 0.0 { -db } else { db },
                        ramp_sec: ac.duck_ramp.max(0.05),
                        diag_path: c_path,
                    });
                }
            }
        }
        for (m_pos, m) in at_spec.markers.iter().enumerate() {
            if let Some(marker) = resolve_marker(
                m,
                MarkerScope::Track,
                seq_fps,
                start_tc_frame,
                &anchors,
                &format!("{at_path}.markers[{m_pos}]"),
                diags,
            ) && let Some(t) = audio_tracks_map.get_mut(&t_idx)
            {
                t.markers.push(marker);
            }
        }
    }

    // Apply auto-ducking keyframes now that all audio tracks are populated
    let extra_zero_based = extra_duck_tracks.iter().any(|t| t.index == 0);
    for duck in pending_ducks {
        let mut active_intervals: Vec<(i64, i64)> = Vec::new();
        for target_name in &duck.target_tracks {
            let mut found_any = false;
            for (t, is_extra) in audio_tracks_map
                .values()
                .map(|t| (t, false))
                .chain(extra_duck_tracks.iter().map(|t| (t, true)))
            {
                let disp_idx = if is_extra && extra_zero_based {
                    t.index + 1
                } else {
                    t.index
                };
                if t.name.eq_ignore_ascii_case(target_name)
                    || format!("A{disp_idx}").eq_ignore_ascii_case(target_name)
                {
                    found_any = true;
                    for c in &t.clips {
                        if c.enabled && c.end_frame > c.start_frame {
                            active_intervals.push((c.start_frame, c.end_frame));
                        }
                    }
                }
            }
            if !found_any {
                diags.push(Diagnostic::warning(
                    "DUCK_TARGET_TRACK_NOT_FOUND",
                    Some(duck.diag_path.clone()),
                    format!("Auto-duck target track '{target_name}' was not found"),
                ));
            }
        }
        if !active_intervals.is_empty()
            && let Some(track) = audio_tracks_map.get_mut(&duck.track_idx)
            && let Some(clip) = track.clips.get_mut(duck.clip_idx)
        {
            apply_ducking_keyframes(clip, &active_intervals, duck.duck_db, duck.ramp_sec, seq_fps);
        }
    }

    // Sort clips & validate overlaps on every video & audio track
    let mut video_tracks: Vec<Track> = Vec::new();
    for (_, mut tr) in video_tracks_map {
        tr.clips.sort_by_key(|c| (c.start_frame, c.end_frame));
        check_track_overlaps(
            &tr.clips,
            &format!("sequence '{}' video track '{}'", spec.name, tr.name),
            &format!("{diag_prefix}.video_tracks"),
            diags,
        );
        video_tracks.push(tr);
    }

    let mut audio_tracks: Vec<Track> = Vec::new();
    for (_, mut tr) in audio_tracks_map {
        tr.clips.sort_by_key(|c| (c.start_frame, c.end_frame));
        check_track_overlaps(
            &tr.clips,
            &format!("sequence '{}' audio track '{}'", spec.name, tr.name),
            &format!("{diag_prefix}.audio_tracks"),
            diags,
        );
        // Drop empty auto-created A1 if spine was video-only and no other clips used it
        if tr.clips.is_empty() && tr.markers.is_empty() && has_spine && tr.index == 1 {
            continue;
        }
        audio_tracks.push(tr);
    }

    // Compile subtitle tracks
    let mut subtitle_tracks: Vec<SubtitleTrack> = Vec::new();
    for (st_pos, st_spec) in spec.subtitles.iter().enumerate() {
        let st_path = format!("{diag_prefix}.subtitles[{st_pos}]");
        let mut cues: Vec<SubtitleCue> = Vec::new();
        if st_spec.auto_from_transcripts {
            let cfg = SubtitleRemapConfig {
                max_chars_per_line: st_spec.max_chars_per_line.max(10),
                max_lines: st_spec.max_lines.max(1),
                ..Default::default()
            };
            cues.extend(remap_transcripts_to_cues(&transcript_spans, seq_fps, cfg));
        }
        let mut used_cue_ids: std::collections::HashSet<String> =
            cues.iter().map(|c| c.id.clone()).collect();
        let mut next_cue_num = cues.len() + 1;
        for (c_pos, cs) in st_spec.cues.iter().enumerate() {
            let c_path = format!("{st_path}.cues[{c_pos}]");
            let start_f = match cs.at.resolve(seq_fps, start_tc_frame, &anchors) {
                Ok(f) => f.max(0),
                Err(e) => {
                    diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.at")), e));
                    continue;
                }
            };
            let end_f = if let Some(end_a) = &cs.end {
                match end_a.resolve(seq_fps, start_tc_frame, &anchors) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.end")), e));
                        continue;
                    }
                }
            } else if let Some(dur_tv) = &cs.duration {
                match dur_tv.to_relative_frames(seq_fps) {
                    Ok(d) => start_f.saturating_add(d),
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.duration")), e));
                        continue;
                    }
                }
            } else {
                start_f.saturating_add(seconds_to_frames(3.0, seq_fps).unwrap_or(75))
            };
            if end_f <= start_f {
                diags.push(Diagnostic::error(
                    "INVALID_SUBTITLE_RANGE",
                    Some(c_path),
                    "Subtitle cue end must be after start",
                ));
                continue;
            }
            let cue_id = loop {
                let candidate = format!("sub-{next_cue_num:04}");
                next_cue_num += 1;
                if used_cue_ids.insert(candidate.clone()) {
                    break candidate;
                }
            };
            cues.push(SubtitleCue {
                id: cue_id,
                start_frame: start_f,
                end_frame: end_f,
                text: cs.text.clone(),
                enabled: cs.enabled,
                style_override: None,
            });
        }
        cues.sort_by_key(|c| (c.start_frame, c.end_frame));
        let inferred_lang = st_spec.language.clone().or_else(|| {
            transcript_spans
                .iter()
                .find_map(|s| s.transcript.language.clone())
        });
        subtitle_tracks.push(SubtitleTrack {
            index: st_pos + 1,
            name: st_spec
                .name
                .clone()
                .unwrap_or_else(|| format!("Subtitle {}", st_pos + 1)),
            language: inferred_lang,
            enabled: st_spec.enabled,
            locked: false,
            style: st_spec.style.clone(),
            cues,
        });
    }

    // Compile sequence markers
    let mut seq_markers: Vec<Marker> = Vec::new();
    for (m_pos, m) in spec.markers.iter().enumerate() {
        if let Some(marker) = resolve_marker(
            m,
            MarkerScope::Sequence,
            seq_fps,
            start_tc_frame,
            &anchors,
            &format!("{diag_prefix}.markers[{m_pos}]"),
            diags,
        ) {
            seq_markers.push(marker);
        }
    }

    let _ = media_root; // reserved for future per-sequence relative resolution
    let mut seq = Sequence {
        id: seq_id.to_string(),
        name: spec.name.clone(),
        kind,
        width: seq_w,
        height: seq_h,
        frame_rate: seq_fps,
        duration_frames: 0,
        start_tc_frame,
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses,
        markers: seq_markers,
        metadata: BTreeMap::new(),
    };
    seq.duration_frames = seq.computed_duration_frames();

    (seq, anchors)
}

#[allow(clippy::too_many_arguments)]
fn compile_spine_clip(
    sc: &SpineClipSpec,
    item_path: &str,
    seq_id: &str,
    seq_fps: Rational,
    default_still_frames: i64,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    options: CompileOptions,
    cursor_frame: &mut i64,
    clip_uid: &mut usize,
    video_tracks_map: &mut BTreeMap<usize, Track>,
    audio_tracks_map: &mut BTreeMap<usize, Track>,
    l_cut_audio_clip_ids: &mut BTreeSet<String>,
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    used_assets: &mut BTreeSet<usize>,
    transcript_spans: &mut Vec<CutTranscriptSpan>,
    transcript_cache: &mut HashMap<PathBuf, Transcript>,
    diags: &mut Vec<Diagnostic>,
) {
    let source = match resolve_clip_source(
        sc.media.as_deref(),
        sc.multicam.as_deref(),
        sc.compound.as_deref(),
        item_path,
        records,
        rel_to_idx,
        containers,
        used_assets,
        diags,
    ) {
        Some(s) => s,
        None => return,
    };

    let speed_raw = sc.speed.unwrap_or(1.0);
    let (speed_percent, reversed, speed_abs) = parse_speed(speed_raw, item_path, diags);
    let is_still = matches!(source, ResolvedSource::Media(idx) if records[idx].asset.media_kind == MediaKind::Image);

    let (src_fps, src_tc_frame, src_dur_frames) = source.timing_info(records, containers);
    let src_in = match &sc.source_in {
        Some(tv) => match tv.to_source_frames(src_fps, src_tc_frame) {
            Ok(f) => f,
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{item_path}.in")), e));
                return;
            }
        },
        None => 0,
    };

    let (src_in, src_out, timeline_dur) = if is_still {
        let dur_f = match &sc.duration {
            Some(tv) => match tv.to_relative_frames(seq_fps) {
                Ok(d) if d > 0 => d,
                Ok(_) => {
                    diags.push(Diagnostic::error(
                        "INVALID_CLIP_DURATION",
                        Some(format!("{item_path}.duration")),
                        "Clip duration must be > 0",
                    ));
                    return;
                }
                Err(e) => {
                    diags.push(Diagnostic::error(
                        "INVALID_TIME",
                        Some(format!("{item_path}.duration")),
                        e,
                    ));
                    return;
                }
            },
            None => default_still_frames.max(1),
        };
        (0, dur_f, dur_f)
    } else {
        let (raw_out, explicit_tl_dur) = if let Some(tv) = &sc.source_out {
            match tv.to_source_frames(src_fps, src_tc_frame) {
                Ok(f) => (f, None),
                Err(e) => {
                    diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{item_path}.out")), e));
                    return;
                }
            }
        } else if let Some(dur_tv) = &sc.duration {
            match dur_tv.to_relative_frames(seq_fps) {
                Ok(d) if d > 0 => {
                    if speed_percent.abs() < 1e-6 {
                        (src_in.saturating_add(1), Some(d))
                    } else {
                        let src_span = (convert_frames(d, seq_fps, src_fps) as f64 * speed_abs)
                            .round()
                            .clamp(1.0, (i64::MAX / 2) as f64) as i64;
                        (src_in.saturating_add(src_span), Some(d))
                    }
                }
                Ok(_) => {
                    diags.push(Diagnostic::error(
                        "INVALID_CLIP_DURATION",
                        Some(format!("{item_path}.duration")),
                        "Clip duration must be > 0",
                    ));
                    return;
                }
                Err(e) => {
                    diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{item_path}.duration")), e));
                    return;
                }
            }
        } else {
            (src_dur_frames, None)
        };

        let (ci, co) = validate_source_range(
            src_in,
            raw_out,
            src_dur_frames,
            false,
            source.label(records, containers),
            item_path,
            options.clamp,
            diags,
        );
        if co <= ci {
            return;
        }
        let tl_dur = if speed_percent.abs() < 1e-6 {
            // Freeze frame: use explicit duration or default still duration
            explicit_tl_dur.unwrap_or(default_still_frames).max(1)
        } else if let Some(ed) = explicit_tl_dur
            && ci == src_in
            && co == raw_out
        {
            ed.max(1)
        } else {
            let src_span_seq = convert_frames(co.saturating_sub(ci), src_fps, seq_fps) as f64;
            (src_span_seq / speed_abs)
                .round()
                .clamp(1.0, (i64::MAX / 2) as f64) as i64
        };
        (ci, co, tl_dur)
    };

    let start_frame = *cursor_frame;
    let end_frame = start_frame.saturating_add(timeline_dur);

    if let Some(id) = &sc.id {
        register_anchor(anchors, id, start_frame, end_frame, item_path, diags);
    }

    let include_video = sc.video.unwrap_or(source.has_video(records, containers));
    let include_audio = sc.audio.unwrap_or(source.has_audio(records, containers));

    // Attach transcript span if available
    if let Some(tr_path) = source.transcript_path(records, containers)
        && speed_abs > 0.0
        && !reversed
        && let Some(tr) = load_cached_transcript(tr_path, transcript_cache, item_path, diags)
    {
        let tr_offset = source.transcript_offset_sec(containers);
        // Keep `tr_in` signed so if the transcribed angle starts after `src_in`,
        // `remap_transcripts_to_cues` preserves the lead-in offset `(w.start_sec - tr_in)`.
        let tr_in = src_in as f64 / src_fps.as_f64() - tr_offset;
        let tr_out = src_out as f64 / src_fps.as_f64() - tr_offset;
        if tr_out > 0.0 && tr_out > tr_in {
            transcript_spans.push(CutTranscriptSpan {
                timeline_start_frame: start_frame,
                timeline_end_frame: end_frame,
                source_in_sec: tr_in,
                source_out_sec: tr_out,
                speed_factor: speed_abs,
                transcript: tr,
            });
        }
    }

    // Handle multicam `cuts` shorthand: desugar into contiguous V1 angle cuts
    if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
        && !sc.cuts.is_empty()
    {
        let container = &containers[cid];
        let initial_angle = sc
            .angle
            .clone()
            .or_else(|| container.video_angles.first().cloned());
        if let Some(ref ang) = initial_angle {
            validate_multicam_angle(container, ang, true, &format!("{item_path}.angle"), diags);
        }

        // Resolve and sort cut source points inside (src_in, src_out)
        struct CutPt {
            src_frame: i64,
            angle: String,
            audio_angle: Option<String>,
            id: Option<String>,
            note: Option<String>,
            color: Option<String>,
        }
        let mut pts: Vec<CutPt> = Vec::new();
        for (k, cut) in sc.cuts.iter().enumerate() {
            let cut_path = format!("{item_path}.cuts[{k}]");
            validate_multicam_angle(container, &cut.angle, true, &format!("{cut_path}.angle"), diags);
            if let Some(ref aa) = cut.audio_angle
                && !aa.eq_ignore_ascii_case("follow_video")
            {
                validate_multicam_angle(
                    container,
                    aa,
                    false,
                    &format!("{cut_path}.audio_angle"),
                    diags,
                );
            }
            match cut.at.to_source_frames(src_fps, 0) {
                Ok(f) if f > src_in && f < src_out => {
                    pts.push(CutPt {
                        src_frame: f,
                        angle: cut.angle.clone(),
                        audio_angle: cut.audio_angle.clone(),
                        id: cut.id.clone(),
                        note: cut.note.clone(),
                        color: cut.color.clone(),
                    });
                }
                Ok(f) => diags.push(Diagnostic::warning(
                    "MULTICAM_CUT_OUT_OF_RANGE",
                    Some(format!("{cut_path}.at")),
                    format!(
                        "Multicam cut point at frame {f} is outside clip source range [{src_in}, {src_out}]; skipping."
                    ),
                )),
                Err(e) => diags.push(Diagnostic::error(
                    "INVALID_TIME",
                    Some(format!("{cut_path}.at")),
                    e,
                )),
            }
        }
        pts.sort_by_key(|p| p.src_frame);

        let default_audio_pref = sc
            .audio_angle
            .as_deref()
            .or(container.default_audio_angle.as_deref());
        if let Some(aa) = default_audio_pref
            && !aa.eq_ignore_ascii_case("follow_video")
        {
            validate_multicam_angle(container, aa, false, &format!("{item_path}.audio_angle"), diags);
        }
        let audio_follows_video = default_audio_pref
            .is_some_and(|a| a.eq_ignore_ascii_case("follow_video"))
            || pts.iter().any(|p| p.audio_angle.is_some());

        let fixed_audio_angle: Option<String> = if !audio_follows_video {
            let chosen = default_audio_pref
                .map(str::to_string)
                .or_else(|| container.audio_angles.first().cloned());
            if default_audio_pref.is_none()
                && let Some(ref aa) = chosen
            {
                validate_multicam_angle(
                    container,
                    aa,
                    false,
                    &format!("{item_path}.audio_angle"),
                    diags,
                );
            }
            chosen
        } else {
            None
        };

        // Build contiguous sub-segments
        struct CutSeg {
            s_in: i64,
            s_out: i64,
            v_ang: Option<String>,
            a_ang: Option<String>,
            seg_id: Option<String>,
            seg_note: Option<String>,
            seg_color: Option<String>,
        }
        let mut segs: Vec<CutSeg> = Vec::new();
        let mut cur_s = src_in;
        let mut cur_v_angle = initial_angle;
        let mut cur_a_angle = default_audio_pref
            .filter(|a| !a.eq_ignore_ascii_case("follow_video"))
            .map(str::to_string);
        let mut cur_id: Option<String> = None;
        let mut cur_note = sc.note.clone();
        let mut cur_color = sc.color.clone();

        for pt in pts {
            if pt.src_frame > cur_s {
                segs.push(CutSeg {
                    s_in: cur_s,
                    s_out: pt.src_frame,
                    v_ang: cur_v_angle.clone(),
                    a_ang: cur_a_angle.clone(),
                    seg_id: cur_id.take(),
                    seg_note: cur_note.take(),
                    seg_color: cur_color.clone(),
                });
            } else {
                diags.push(Diagnostic::warning(
                    "DUPLICATE_MULTICAM_CUT",
                    Some(format!("{item_path}.cuts")),
                    format!(
                        "Duplicate multicam cut at source frame {}; later cut overrides angle to '{}'.",
                        pt.src_frame, pt.angle
                    ),
                ));
            }
            cur_s = pt.src_frame;
            cur_v_angle = Some(pt.angle);
            if pt.audio_angle.is_some() {
                cur_a_angle = pt.audio_angle;
            }
            cur_id = pt.id;
            cur_note = pt.note;
            if pt.color.is_some() {
                cur_color = pt.color;
            }
        }
        if src_out > cur_s {
            segs.push(CutSeg {
                s_in: cur_s,
                s_out: src_out,
                v_ang: cur_v_angle,
                a_ang: cur_a_angle,
                seg_id: cur_id,
                seg_note: cur_note,
                seg_color: cur_color,
            });
        }

        let mut seg_tl_cursor = start_frame;
        let mut audio_transition_frame = start_frame;
        let first_v_seg_idx = video_tracks_map.get(&1).map_or(0, |t| t.clips.len());
        let first_a_seg_idx = audio_tracks_map.get(&1).map_or(0, |t| t.clips.len());
        let shared_link = if include_video && include_audio && !audio_follows_video {
            Some(format!("{seq_id}-link-{}", *clip_uid))
        } else {
            None
        };

        let total_segs = segs.len();
        for (seg_idx, seg) in segs.iter().enumerate() {
            let CutSeg {
                s_in,
                s_out,
                v_ang,
                a_ang,
                seg_id,
                seg_note,
                seg_color,
            } = seg;
            let seg_end = if seg_idx + 1 == total_segs {
                end_frame.max(seg_tl_cursor + 1)
            } else {
                let remaining_segs = (total_segs - 1 - seg_idx) as i64;
                let max_end = (end_frame - remaining_segs).max(seg_tl_cursor + 1);
                let cum_seq =
                    convert_frames(s_out - src_in, src_fps, seq_fps) as f64 / speed_abs.max(0.01);
                let target_end = start_frame + cum_seq.round() as i64;
                target_end.max(seg_tl_cursor + 1).min(max_end)
            };

            if let Some(sid) = seg_id {
                register_anchor(anchors, sid, seg_tl_cursor, seg_end, item_path, diags);
            }

            let per_seg_link = if audio_follows_video && include_video && include_audio {
                Some(format!("{seq_id}-link-{}", *clip_uid))
            } else {
                shared_link.clone()
            };

            if include_video {
                let mut vclip = make_source_clip(
                    format!("{seq_id}-v-{}", *clip_uid),
                    &source,
                    records,
                    containers,
                    seg_tl_cursor,
                    seg_end,
                    *s_in,
                    *s_out,
                    false,
                );
                vclip.active_angle = v_ang.clone();
                vclip.link_group_id = per_seg_link.clone();
                vclip.speed_percent = speed_percent;
                vclip.reversed = reversed;
                vclip.enabled = sc.enabled;
                if let Some(n) = &sc.name {
                    vclip.name = n.clone();
                }
                apply_video_styling(
                    &mut vclip,
                    sc.transform.as_ref(),
                    sc.opacity,
                    sc.blend_mode.as_deref(),
                    sc.fade_in.as_ref().filter(|_| seg_idx == 0),
                    sc.fade_out.as_ref().filter(|_| seg_idx + 1 == segs.len()),
                    seg_color.as_deref(),
                    seg_note.as_deref(),
                    seq_fps,
                    item_path,
                    diags,
                );
                video_tracks_map.get_mut(&1).unwrap().clips.push(vclip);
            }

            if include_audio && audio_follows_video {
                let eff_a_ang = a_ang
                    .as_deref()
                    .filter(|a| !a.eq_ignore_ascii_case("follow_video"))
                    .map(str::to_string)
                    .or_else(|| v_ang.clone());
                let (a_start, a_end, a_src_in, a_src_out) = apply_jl_cut_offsets(
                    seg_tl_cursor,
                    seg_end,
                    *s_in,
                    *s_out,
                    src_dur_frames,
                    src_fps,
                    seq_fps,
                    speed_abs,
                    reversed,
                    sc.audio_in_offset.as_ref().filter(|_| seg_idx == 0),
                    sc.audio_out_offset
                        .as_ref()
                        .filter(|_| seg_idx + 1 == total_segs),
                    item_path,
                    options.clamp,
                    diags,
                );
                if seg_idx == 0 {
                    audio_transition_frame = a_start;
                }
                let mut aclip = make_source_clip(
                    format!("{seq_id}-a-{}", *clip_uid),
                    &source,
                    records,
                    containers,
                    a_start,
                    a_end,
                    a_src_in,
                    a_src_out,
                    true,
                );
                aclip.active_angle = eff_a_ang;
                aclip.link_group_id = per_seg_link;
                aclip.speed_percent = speed_percent;
                aclip.reversed = reversed;
                aclip.enabled = sc.enabled;
                if let Some(n) = &sc.name {
                    aclip.name = n.clone();
                }
                apply_audio_styling(
                    &mut aclip,
                    sc.volume_db,
                    sc.pan,
                    None,
                    sc.fade_in.as_ref().filter(|_| seg_idx == 0),
                    sc.fade_out.as_ref().filter(|_| seg_idx + 1 == segs.len()),
                    seg_color.as_deref(),
                    seq_fps,
                    item_path,
                    diags,
                );
                if seg_idx + 1 == total_segs && a_end > seg_end {
                    l_cut_audio_clip_ids.insert(aclip.id.clone());
                }
                audio_tracks_map.get_mut(&1).unwrap().clips.push(aclip);
            }

            *clip_uid += 1;
            seg_tl_cursor = seg_end;
        }

        let effective_end = seg_tl_cursor.max(end_frame);
        if effective_end != end_frame
            && let Some(id) = &sc.id
            && let Some(span) = anchors.get_mut(id)
        {
            span.end_frame = effective_end;
        }

        // Emit single continuous audio clip when audio is locked to a master angle
        if include_audio && !audio_follows_video {
            let (a_start, a_end, a_src_in, a_src_out) = apply_jl_cut_offsets(
                start_frame,
                effective_end,
                src_in,
                src_out,
                src_dur_frames,
                src_fps,
                seq_fps,
                speed_abs,
                reversed,
                sc.audio_in_offset.as_ref(),
                sc.audio_out_offset.as_ref(),
                item_path,
                options.clamp,
                diags,
            );
            audio_transition_frame = a_start;
            let mut aclip = make_source_clip(
                format!("{seq_id}-a-{}", *clip_uid),
                &source,
                records,
                containers,
                a_start,
                a_end,
                a_src_in,
                a_src_out,
                true,
            );
            aclip.active_angle = fixed_audio_angle;
            aclip.link_group_id = shared_link;
            aclip.speed_percent = speed_percent;
            aclip.reversed = reversed;
            aclip.enabled = sc.enabled;
            if let Some(n) = &sc.name {
                aclip.name = n.clone();
            }
            apply_audio_styling(
                &mut aclip,
                sc.volume_db,
                sc.pan,
                None,
                sc.fade_in.as_ref(),
                sc.fade_out.as_ref(),
                sc.color.as_deref(),
                seq_fps,
                item_path,
                diags,
            );
            if a_end > effective_end {
                l_cut_audio_clip_ids.insert(aclip.id.clone());
            }
            audio_tracks_map.get_mut(&1).unwrap().clips.push(aclip);
            *clip_uid += 1;
        }

        // Emit clip markers on the covering video segment (or audio segment if video is excluded)
        if !sc.markers.is_empty() {
            let mut resolved_markers = Vec::new();
            for (m_pos, m) in sc.markers.iter().enumerate() {
                if let Some(mk) = resolve_marker(
                    m,
                    MarkerScope::Clip,
                    seq_fps,
                    0,
                    anchors,
                    &format!("{item_path}.markers[{m_pos}]"),
                    diags,
                ) {
                    resolved_markers.push(mk);
                }
            }
            if include_video {
                let v_clips = &mut video_tracks_map.get_mut(&1).unwrap().clips[first_v_seg_idx..];
                if !v_clips.is_empty() {
                    for mut mk in resolved_markers {
                        let abs_frame = start_frame + mk.frame;
                        let target_idx = v_clips
                            .iter()
                            .position(|c| abs_frame >= c.start_frame && abs_frame < c.end_frame)
                            .unwrap_or_else(|| {
                                if abs_frame < v_clips[0].start_frame {
                                    0
                                } else {
                                    v_clips.len() - 1
                                }
                            });
                        mk.frame = (abs_frame - v_clips[target_idx].start_frame).max(0);
                        v_clips[target_idx].markers.push(mk);
                    }
                }
            } else if include_audio {
                let a_clips = &mut audio_tracks_map.get_mut(&1).unwrap().clips[first_a_seg_idx..];
                if !a_clips.is_empty() {
                    for mut mk in resolved_markers {
                        let abs_frame = start_frame + mk.frame;
                        let target_idx = a_clips
                            .iter()
                            .position(|c| abs_frame >= c.start_frame && abs_frame < c.end_frame)
                            .unwrap_or_else(|| {
                                if abs_frame < a_clips[0].start_frame {
                                    0
                                } else {
                                    a_clips.len() - 1
                                }
                            });
                        mk.frame = (abs_frame - a_clips[target_idx].start_frame).max(0);
                        a_clips[target_idx].markers.push(mk);
                    }
                }
            }
        }

        attach_transition_if_present(
            video_tracks_map.get_mut(&1).unwrap(),
            sc.transition_in.as_ref(),
            start_frame,
            seq_fps,
            &format!("{item_path}.transition_in"),
            diags,
        );
        attach_transition_if_present(
            audio_tracks_map.get_mut(&1).unwrap(),
            sc.audio_transition_in.as_ref(),
            audio_transition_frame,
            seq_fps,
            &format!("{item_path}.audio_transition_in"),
            diags,
        );

        *cursor_frame = effective_end;
        return;
    }

    // Standard single spine clip (media, multicam without `cuts`, or compound)
    let (v_angle, a_angle) = if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
    {
        let container = &containers[cid];
        let va = sc
            .angle
            .clone()
            .or_else(|| container.video_angles.first().cloned());
        if let Some(ref ang) = va {
            validate_multicam_angle(container, ang, true, &format!("{item_path}.angle"), diags);
        }
        let raw_aa = sc
            .audio_angle
            .as_deref()
            .or(container.default_audio_angle.as_deref());
        let aa = match raw_aa {
            Some(s) if s.eq_ignore_ascii_case("follow_video") => va.clone(),
            Some(s) => {
                validate_multicam_angle(container, s, false, &format!("{item_path}.audio_angle"), diags);
                Some(s.to_string())
            }
            None => va
                .clone()
                .filter(|v| container.audio_angles.iter().any(|a| a.eq_ignore_ascii_case(v)))
                .or_else(|| container.audio_angles.first().cloned()),
        };
        (va, aa)
    } else {
        (None, None)
    };

    let link_id = if include_video && include_audio {
        Some(format!("{seq_id}-link-{}", *clip_uid))
    } else {
        None
    };

    if include_video {
        let mut vclip = make_source_clip(
            format!("{seq_id}-v-{}", *clip_uid),
            &source,
            records,
            containers,
            start_frame,
            end_frame,
            src_in,
            src_out,
            false,
        );
        vclip.active_angle = v_angle;
        vclip.link_group_id = link_id.clone();
        vclip.speed_percent = speed_percent;
        vclip.reversed = reversed;
        vclip.enabled = sc.enabled;
        if let Some(n) = &sc.name {
            vclip.name = n.clone();
        }
        apply_video_styling(
            &mut vclip,
            sc.transform.as_ref(),
            sc.opacity,
            sc.blend_mode.as_deref(),
            sc.fade_in.as_ref(),
            sc.fade_out.as_ref(),
            sc.color.as_deref(),
            sc.note.as_deref(),
            seq_fps,
            item_path,
            diags,
        );
        for (m_pos, m) in sc.markers.iter().enumerate() {
            if let Some(mk) = resolve_marker(
                m,
                MarkerScope::Clip,
                seq_fps,
                0,
                anchors,
                &format!("{item_path}.markers[{m_pos}]"),
                diags,
            ) {
                vclip.markers.push(mk);
            }
        }
        video_tracks_map.get_mut(&1).unwrap().clips.push(vclip);
    }

    let mut audio_transition_frame = start_frame;
    if include_audio {
        let (a_start, a_end, a_src_in, a_src_out) = apply_jl_cut_offsets(
            start_frame,
            end_frame,
            src_in,
            src_out,
            src_dur_frames,
            src_fps,
            seq_fps,
            speed_abs,
            reversed,
            sc.audio_in_offset.as_ref(),
            sc.audio_out_offset.as_ref(),
            item_path,
            options.clamp,
            diags,
        );
        audio_transition_frame = a_start;
        let mut aclip = make_source_clip(
            format!("{seq_id}-a-{}", *clip_uid),
            &source,
            records,
            containers,
            a_start,
            a_end,
            a_src_in,
            a_src_out,
            true,
        );
        aclip.active_angle = a_angle;
        aclip.link_group_id = link_id;
        aclip.speed_percent = speed_percent;
        aclip.reversed = reversed;
        aclip.enabled = sc.enabled;
        if let Some(n) = &sc.name {
            aclip.name = n.clone();
        }
        apply_audio_styling(
            &mut aclip,
            sc.volume_db,
            sc.pan,
            None,
            sc.fade_in.as_ref(),
            sc.fade_out.as_ref(),
            sc.color.as_deref(),
            seq_fps,
            item_path,
            diags,
        );
        if !include_video {
            if let Some(n) = sc.note.as_deref() {
                aclip.markers.push(Marker {
                    frame: 0,
                    duration_frames: 0,
                    name: n.to_string(),
                    comment: String::new(),
                    color: sc.color.as_deref().unwrap_or("blue").to_string(),
                    scope: MarkerScope::Clip,
                    ..Default::default()
                });
            }
            for (m_pos, m) in sc.markers.iter().enumerate() {
                if let Some(mk) = resolve_marker(
                    m,
                    MarkerScope::Clip,
                    seq_fps,
                    0,
                    anchors,
                    &format!("{item_path}.markers[{m_pos}]"),
                    diags,
                ) {
                    aclip.markers.push(mk);
                }
            }
        }
        if a_end > end_frame {
            l_cut_audio_clip_ids.insert(aclip.id.clone());
        }
        audio_tracks_map.get_mut(&1).unwrap().clips.push(aclip);
    }

    attach_transition_if_present(
        video_tracks_map.get_mut(&1).unwrap(),
        sc.transition_in.as_ref(),
        start_frame,
        seq_fps,
        &format!("{item_path}.transition_in"),
        diags,
    );
    attach_transition_if_present(
        audio_tracks_map.get_mut(&1).unwrap(),
        sc.audio_transition_in.as_ref(),
        audio_transition_frame,
        seq_fps,
        &format!("{item_path}.audio_transition_in"),
        diags,
    );

    *clip_uid += 1;
    *cursor_frame = end_frame;
}

#[allow(clippy::too_many_arguments)]
fn compile_video_track_clip(
    vc: &VideoClipSpec,
    track_idx: usize,
    c_path: &str,
    seq_id: &str,
    seq_fps: Rational,
    start_tc_frame: i64,
    default_still_frames: i64,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    options: CompileOptions,
    track_cursor: &mut i64,
    clip_uid: &mut usize,
    video_tracks_map: &mut BTreeMap<usize, Track>,
    audio_tracks_map: &mut BTreeMap<usize, Track>,
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    used_assets: &mut BTreeSet<usize>,
    transcript_spans: &mut Vec<CutTranscriptSpan>,
    transcript_cache: &mut HashMap<PathBuf, Transcript>,
    diags: &mut Vec<Diagnostic>,
) {
    let start_frame = match &vc.at {
        Some(a) => match a.resolve(seq_fps, start_tc_frame, anchors) {
            Ok(f) => f.max(0),
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.at")), e));
                return;
            }
        },
        None => *track_cursor,
    };

    // Synthetic clips: Title or Adjustment Layer
    if let Some(title) = &vc.title {
        let end_frame = resolve_synthetic_end(
            start_frame,
            vc.end.as_ref(),
            vc.duration.as_ref(),
            default_still_frames,
            seq_fps,
            start_tc_frame,
            anchors,
            c_path,
            diags,
        );
        if end_frame <= start_frame {
            return;
        }
        let mut clip = make_title_clip(
            format!("{seq_id}-v{track_idx}-{}", *clip_uid),
            vc.name.clone(),
            title,
            start_frame,
            end_frame,
            seq_fps,
        );
        clip.enabled = vc.enabled;
        apply_video_styling(
            &mut clip,
            vc.transform.as_ref(),
            vc.opacity,
            vc.blend_mode.as_deref(),
            vc.fade_in.as_ref(),
            vc.fade_out.as_ref(),
            vc.color.as_deref(),
            vc.note.as_deref(),
            seq_fps,
            c_path,
            diags,
        );
        for (m_pos, m) in vc.markers.iter().enumerate() {
            if let Some(mk) = resolve_marker(
                m,
                MarkerScope::Clip,
                seq_fps,
                0,
                anchors,
                &format!("{c_path}.markers[{m_pos}]"),
                diags,
            ) {
                clip.markers.push(mk);
            }
        }
        if let Some(id) = &vc.id {
            register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
        }
        video_tracks_map.get_mut(&track_idx).unwrap().clips.push(clip);
        attach_transition_if_present(
            video_tracks_map.get_mut(&track_idx).unwrap(),
            vc.transition_in.as_ref(),
            start_frame,
            seq_fps,
            &format!("{c_path}.transition_in"),
            diags,
        );
        *clip_uid += 1;
        *track_cursor = end_frame;
        return;
    }

    if vc.adjustment {
        let end_frame = resolve_synthetic_end(
            start_frame,
            vc.end.as_ref(),
            vc.duration.as_ref(),
            default_still_frames,
            seq_fps,
            start_tc_frame,
            anchors,
            c_path,
            diags,
        );
        if end_frame <= start_frame {
            return;
        }
        let mut clip = Clip {
            id: format!("{seq_id}-v{track_idx}-{}", *clip_uid),
            name: vc
                .name
                .clone()
                .unwrap_or_else(|| "Adjustment Layer".to_string()),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::AdjustmentLayer,
            start_frame,
            end_frame,
            source_in_frame: 0,
            source_out_frame: end_frame - start_frame,
            source_fps: seq_fps,
            enabled: vc.enabled,
            ..Default::default()
        };
        apply_video_styling(
            &mut clip,
            vc.transform.as_ref(),
            vc.opacity,
            vc.blend_mode.as_deref(),
            vc.fade_in.as_ref(),
            vc.fade_out.as_ref(),
            vc.color.as_deref(),
            vc.note.as_deref(),
            seq_fps,
            c_path,
            diags,
        );
        for (m_pos, m) in vc.markers.iter().enumerate() {
            if let Some(mk) = resolve_marker(
                m,
                MarkerScope::Clip,
                seq_fps,
                0,
                anchors,
                &format!("{c_path}.markers[{m_pos}]"),
                diags,
            ) {
                clip.markers.push(mk);
            }
        }
        if let Some(id) = &vc.id {
            register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
        }
        video_tracks_map.get_mut(&track_idx).unwrap().clips.push(clip);
        attach_transition_if_present(
            video_tracks_map.get_mut(&track_idx).unwrap(),
            vc.transition_in.as_ref(),
            start_frame,
            seq_fps,
            &format!("{c_path}.transition_in"),
            diags,
        );
        *clip_uid += 1;
        *track_cursor = end_frame;
        return;
    }

    let source = match resolve_clip_source(
        vc.media.as_deref(),
        vc.multicam.as_deref(),
        vc.compound.as_deref(),
        c_path,
        records,
        rel_to_idx,
        containers,
        used_assets,
        diags,
    ) {
        Some(s) => s,
        None => return,
    };

    let speed_raw = vc.speed.unwrap_or(1.0);
    let (speed_percent, reversed, speed_abs) = parse_speed(speed_raw, c_path, diags);
    let is_still = matches!(source, ResolvedSource::Media(idx) if records[idx].asset.media_kind == MediaKind::Image);
    let (src_fps, src_tc_frame, src_dur_frames) = source.timing_info(records, containers);

    let (src_in, src_out, end_frame) = resolve_source_and_end(
        start_frame,
        vc.source_in.as_ref(),
        vc.source_out.as_ref(),
        vc.duration.as_ref(),
        vc.end.as_ref(),
        is_still,
        default_still_frames,
        speed_percent,
        speed_abs,
        src_fps,
        src_tc_frame,
        src_dur_frames,
        seq_fps,
        start_tc_frame,
        anchors,
        source.label(records, containers),
        c_path,
        options.clamp,
        diags,
    );
    if end_frame <= start_frame {
        return;
    }

    if let Some(id) = &vc.id {
        register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
    }

    // Also collect transcript span for V1 clips when sequence uses explicit video_tracks without spine
    if track_idx == 1
        && let Some(tr_path) = source.transcript_path(records, containers)
        && speed_abs > 0.0
        && !reversed
        && let Some(tr) = load_cached_transcript(tr_path, transcript_cache, c_path, diags)
    {
        let tr_offset = source.transcript_offset_sec(containers);
        let tr_in = src_in as f64 / src_fps.as_f64() - tr_offset;
        let tr_out = src_out as f64 / src_fps.as_f64() - tr_offset;
        if tr_out > 0.0 && tr_out > tr_in {
            transcript_spans.push(CutTranscriptSpan {
                timeline_start_frame: start_frame,
                timeline_end_frame: end_frame,
                source_in_sec: tr_in,
                source_out_sec: tr_out,
                speed_factor: speed_abs,
                transcript: tr,
            });
        }
    }

    let (active_angle, audio_active_angle) = if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
    {
        let container = &containers[cid];
        let ang = vc
            .angle
            .clone()
            .or_else(|| container.video_angles.first().cloned());
        if let Some(ref a) = ang {
            validate_multicam_angle(container, a, true, &format!("{c_path}.angle"), diags);
        }
        let audio_ang = match container.default_audio_angle.as_deref() {
            Some(s) if s.eq_ignore_ascii_case("follow_video") => ang
                .clone()
                .filter(|v| container.audio_angles.iter().any(|a| a.eq_ignore_ascii_case(v)))
                .or_else(|| container.audio_angles.first().cloned()),
            Some(s) => Some(s.to_string()),
            None => ang
                .clone()
                .filter(|v| container.audio_angles.iter().any(|a| a.eq_ignore_ascii_case(v)))
                .or_else(|| container.audio_angles.first().cloned()),
        };
        (ang, audio_ang)
    } else {
        (None, None)
    };

    let spawn_audio = vc.audio && source.has_audio(records, containers);
    let link_id = vc.link_group.clone().or_else(|| {
        if spawn_audio {
            Some(format!("{seq_id}-v{track_idx}-link-{}", *clip_uid))
        } else {
            None
        }
    });

    let mut vclip = make_source_clip(
        format!("{seq_id}-v{track_idx}-{}", *clip_uid),
        &source,
        records,
        containers,
        start_frame,
        end_frame,
        src_in,
        src_out,
        false,
    );
    vclip.active_angle = active_angle.clone();
    vclip.link_group_id = link_id.clone();
    vclip.speed_percent = speed_percent;
    vclip.reversed = reversed;
    vclip.enabled = vc.enabled;
    if let Some(n) = &vc.name {
        vclip.name = n.clone();
    }
    apply_video_styling(
        &mut vclip,
        vc.transform.as_ref(),
        vc.opacity,
        vc.blend_mode.as_deref(),
        vc.fade_in.as_ref(),
        vc.fade_out.as_ref(),
        vc.color.as_deref(),
        vc.note.as_deref(),
        seq_fps,
        c_path,
        diags,
    );
    for (m_pos, m) in vc.markers.iter().enumerate() {
        if let Some(mk) = resolve_marker(
            m,
            MarkerScope::Clip,
            seq_fps,
            0,
            anchors,
            &format!("{c_path}.markers[{m_pos}]"),
            diags,
        ) {
            vclip.markers.push(mk);
        }
    }
    video_tracks_map.get_mut(&track_idx).unwrap().clips.push(vclip);

    if spawn_audio {
        let a_tidx = vc.audio_track.unwrap_or(track_idx).max(1);
        let a_name = format!("A{a_tidx}");
        ensure_track(audio_tracks_map, a_tidx, TrackKind::Audio, &a_name, 2);
        let mut aclip = make_source_clip(
            format!("{seq_id}-a{a_tidx}-{}", *clip_uid),
            &source,
            records,
            containers,
            start_frame,
            end_frame,
            src_in,
            src_out,
            true,
        );
        aclip.active_angle = audio_active_angle;
        aclip.link_group_id = link_id;
        aclip.speed_percent = speed_percent;
        aclip.reversed = reversed;
        aclip.enabled = vc.enabled;
        audio_tracks_map.get_mut(&a_tidx).unwrap().clips.push(aclip);
    }

    attach_transition_if_present(
        video_tracks_map.get_mut(&track_idx).unwrap(),
        vc.transition_in.as_ref(),
        start_frame,
        seq_fps,
        &format!("{c_path}.transition_in"),
        diags,
    );

    *clip_uid += 1;
    *track_cursor = end_frame;
}

#[allow(clippy::too_many_arguments)]
fn compile_audio_track_clip(
    ac: &AudioClipSpec,
    track_idx: usize,
    c_path: &str,
    seq_id: &str,
    seq_fps: Rational,
    start_tc_frame: i64,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    options: CompileOptions,
    track_cursor: &mut i64,
    clip_uid: &mut usize,
    audio_tracks_map: &mut BTreeMap<usize, Track>,
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    used_assets: &mut BTreeSet<usize>,
    diags: &mut Vec<Diagnostic>,
) -> Option<usize> {
    let start_frame = match &ac.at {
        Some(a) => match a.resolve(seq_fps, start_tc_frame, anchors) {
            Ok(f) => f.max(0),
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.at")), e));
                return None;
            }
        },
        None => *track_cursor,
    };

    let source = resolve_clip_source(
        ac.media.as_deref(),
        ac.multicam.as_deref(),
        ac.compound.as_deref(),
        c_path,
        records,
        rel_to_idx,
        containers,
        used_assets,
        diags,
    )?;

    let speed_raw = ac.speed.unwrap_or(1.0);
    let (speed_percent, reversed, speed_abs) = parse_speed(speed_raw, c_path, diags);
    let (src_fps, src_tc_frame, src_dur_frames) = source.timing_info(records, containers);

    let (src_in, src_out, end_frame) = resolve_source_and_end(
        start_frame,
        ac.source_in.as_ref(),
        ac.source_out.as_ref(),
        ac.duration.as_ref(),
        ac.end.as_ref(),
        false,
        125,
        speed_percent,
        speed_abs,
        src_fps,
        src_tc_frame,
        src_dur_frames,
        seq_fps,
        start_tc_frame,
        anchors,
        source.label(records, containers),
        c_path,
        options.clamp,
        diags,
    );
    if end_frame <= start_frame {
        return None;
    }

    if let Some(id) = &ac.id {
        register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
    }

    let active_angle = if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
    {
        let container = &containers[cid];
        let inherited_default = container
            .default_audio_angle
            .as_deref()
            .filter(|a| !a.eq_ignore_ascii_case("follow_video"))
            .map(str::to_string);
        let ang = match ac.audio_angle.as_deref() {
            Some(a) if a.eq_ignore_ascii_case("follow_video") => {
                container.audio_angles.first().cloned()
            }
            Some(a) => Some(a.to_string()),
            None => inherited_default.or_else(|| container.audio_angles.first().cloned()),
        };
        if let Some(ref a) = ang {
            validate_multicam_angle(container, a, false, &format!("{c_path}.audio_angle"), diags);
        }
        ang
    } else {
        None
    };

    let mut aclip = make_source_clip(
        format!("{seq_id}-a{track_idx}-{}", *clip_uid),
        &source,
        records,
        containers,
        start_frame,
        end_frame,
        src_in,
        src_out,
        true,
    );
    aclip.active_angle = active_angle;
    aclip.audio_channel = ac.audio_channel.unwrap_or(0);
    aclip.link_group_id = ac.link_group.clone();
    aclip.speed_percent = speed_percent;
    aclip.reversed = reversed;
    aclip.enabled = ac.enabled;
    if let Some(n) = &ac.name {
        aclip.name = n.clone();
    }
    apply_audio_styling(
        &mut aclip,
        ac.volume_db,
        ac.pan,
        ac.pitch_semitones,
        ac.fade_in.as_ref(),
        ac.fade_out.as_ref(),
        ac.color.as_deref(),
        seq_fps,
        c_path,
        diags,
    );
    if let Some(note) = &ac.note {
        aclip.markers.push(Marker {
            frame: 0,
            duration_frames: 0,
            name: note.clone(),
            comment: String::new(),
            color: ac.color.clone().unwrap_or_else(|| "blue".into()),
            scope: MarkerScope::Clip,
            ..Default::default()
        });
    }
    for (m_pos, m) in ac.markers.iter().enumerate() {
        if let Some(mk) = resolve_marker(
            m,
            MarkerScope::Clip,
            seq_fps,
            0,
            anchors,
            &format!("{c_path}.markers[{m_pos}]"),
            diags,
        ) {
            aclip.markers.push(mk);
        }
    }

    let tr = audio_tracks_map.get_mut(&track_idx).unwrap();
    let idx = tr.clips.len();
    tr.clips.push(aclip);
    attach_transition_if_present(
        tr,
        ac.transition_in.as_ref(),
        start_frame,
        seq_fps,
        &format!("{c_path}.transition_in"),
        diags,
    );

    *clip_uid += 1;
    *track_cursor = end_frame;
    Some(idx)
}

#[derive(Debug, Clone)]
enum ResolvedSource {
    Media(usize),
    Container(String),
}

impl ResolvedSource {
    fn timing_info(
        &self,
        records: &[AssetRecord],
        containers: &HashMap<String, CompiledContainer>,
    ) -> (Rational, i64, i64) {
        match self {
            Self::Media(i) => {
                let a = &records[*i].asset;
                (a.frame_rate, a.source_tc_frame, a.duration_frames.max(1))
            }
            Self::Container(id) => {
                let c = &containers[id];
                (c.fps, 0, c.duration_frames.max(1))
            }
        }
    }

    fn label<'a>(
        &'a self,
        records: &'a [AssetRecord],
        containers: &'a HashMap<String, CompiledContainer>,
    ) -> &'a str {
        match self {
            Self::Media(i) => &records[*i].rel_path,
            Self::Container(id) => &containers[id].name,
        }
    }

    fn has_video(
        &self,
        records: &[AssetRecord],
        containers: &HashMap<String, CompiledContainer>,
    ) -> bool {
        match self {
            Self::Media(i) => records[*i].asset.media_kind != MediaKind::Audio,
            Self::Container(id) => containers[id].has_video,
        }
    }

    fn has_audio(
        &self,
        records: &[AssetRecord],
        containers: &HashMap<String, CompiledContainer>,
    ) -> bool {
        match self {
            Self::Media(i) => records[*i].asset.audio_channels > 0,
            Self::Container(id) => containers[id].has_audio,
        }
    }

    fn transcript_path<'a>(
        &'a self,
        records: &'a [AssetRecord],
        containers: &'a HashMap<String, CompiledContainer>,
    ) -> Option<&'a Path> {
        match self {
            Self::Media(i) => records[*i].transcript_path.as_deref(),
            Self::Container(id) => containers[id].transcript_path.as_deref(),
        }
    }

    fn transcript_offset_sec(&self, containers: &HashMap<String, CompiledContainer>) -> f64 {
        match self {
            Self::Media(_) => 0.0,
            Self::Container(id) => containers[id].transcript_offset_sec,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_clip_source(
    media: Option<&str>,
    multicam: Option<&str>,
    compound: Option<&str>,
    c_path: &str,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    used_assets: &mut BTreeSet<usize>,
    diags: &mut Vec<Diagnostic>,
) -> Option<ResolvedSource> {
    let count =
        usize::from(media.is_some()) + usize::from(multicam.is_some()) + usize::from(compound.is_some());
    if count == 0 {
        diags.push(Diagnostic::error(
            "MISSING_CLIP_SOURCE",
            Some(c_path.into()),
            "Clip must specify one of 'media', 'multicam', or 'compound'",
        ));
        return None;
    }
    if count > 1 {
        diags.push(Diagnostic::error(
            "AMBIGUOUS_CLIP_SOURCE",
            Some(c_path.into()),
            "Clip cannot specify more than one of 'media', 'multicam', and 'compound'",
        ));
        return None;
    }
    if let Some(m) = media {
        match lookup_asset_index(records, rel_to_idx, m) {
            Some(idx) => {
                used_assets.insert(idx);
                Some(ResolvedSource::Media(idx))
            }
            None => {
                diags.push(Diagnostic::error(
                    "MEDIA_NOT_FOUND",
                    Some(format!("{c_path}.media")),
                    format!("Media file '{m}' was not found in scanned manifest"),
                ));
                None
            }
        }
    } else if let Some(mc) = multicam {
        match containers.get(mc) {
            Some(c) if c.kind == SequenceKind::MulticamClip => {
                Some(ResolvedSource::Container(mc.to_string()))
            }
            _ => {
                diags.push(Diagnostic::error(
                    "MULTICAM_NOT_FOUND",
                    Some(format!("{c_path}.multicam")),
                    format!("Multicam container '{mc}' is not defined in 'multicams'"),
                ));
                None
            }
        }
    } else if let Some(cp) = compound {
        match containers.get(cp) {
            Some(c) if c.kind == SequenceKind::CompoundClip => {
                Some(ResolvedSource::Container(cp.to_string()))
            }
            _ => {
                diags.push(Diagnostic::error(
                    "COMPOUND_NOT_FOUND",
                    Some(format!("{c_path}.compound")),
                    format!("Compound container '{cp}' is not defined in 'compounds'"),
                ));
                None
            }
        }
    } else {
        None
    }
}

fn validate_multicam_angle(
    container: &CompiledContainer,
    angle: &str,
    is_video: bool,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let list = if is_video {
        &container.video_angles
    } else {
        &container.audio_angles
    };
    if !list.iter().any(|a| a.eq_ignore_ascii_case(angle)) {
        diags.push(Diagnostic::error(
            if is_video {
                "UNKNOWN_MULTICAM_ANGLE"
            } else {
                "UNKNOWN_MULTICAM_AUDIO_ANGLE"
            },
            Some(diag_path.into()),
            format!(
                "Angle '{}' not found in multicam '{}' (available {}: {})",
                angle,
                container.name,
                if is_video { "video" } else { "audio" },
                list.join(", ")
            ),
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_source_and_end(
    start_frame: i64,
    source_in: Option<&TimeValue>,
    source_out: Option<&TimeValue>,
    duration: Option<&TimeValue>,
    end_anchor: Option<&Anchor>,
    is_still: bool,
    default_still_frames: i64,
    speed_percent: f64,
    speed_abs: f64,
    src_fps: Rational,
    src_tc_frame: i64,
    src_dur_frames: i64,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    anchors: &BTreeMap<String, ResolvedSpan>,
    label: &str,
    c_path: &str,
    clamp: bool,
    diags: &mut Vec<Diagnostic>,
) -> (i64, i64, i64) {
    let explicit_end_tl = end_anchor.and_then(|ea| match ea.resolve(seq_fps, seq_start_tc_frame, anchors) {
        Ok(f) => Some(f),
        Err(e) => {
            diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.end")), e));
            None
        }
    });

    if is_still {
        let end_frame = explicit_end_tl
            .or_else(|| {
                duration.and_then(|d| {
                    d.to_relative_frames(seq_fps)
                        .map(|f| start_frame + f)
                        .map_err(|e| {
                            diags.push(Diagnostic::error(
                                "INVALID_TIME",
                                Some(format!("{c_path}.duration")),
                                e,
                            ));
                        })
                        .ok()
                })
            })
            .unwrap_or(start_frame + default_still_frames);
        let dur = (end_frame - start_frame).max(0);
        if dur == 0 {
            diags.push(Diagnostic::error(
                "INVALID_CLIP_DURATION",
                Some(c_path.into()),
                format!("Clip '{label}' resolved to zero/negative duration"),
            ));
        }
        return (0, dur, end_frame);
    }

    let s_in = match source_in {
        Some(tv) => match tv.to_source_frames(src_fps, src_tc_frame) {
            Ok(f) => f,
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.in")), e));
                return (0, 0, start_frame);
            }
        },
        None => 0,
    };

    // Determine source_out & timeline end
    let (raw_out, explicit_tl_dur) = if let Some(tv) = source_out {
        match tv.to_source_frames(src_fps, src_tc_frame) {
            Ok(f) => (f, None),
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.out")), e));
                return (0, 0, start_frame);
            }
        }
    } else if let Some(tl_end) = explicit_end_tl {
        let tl_dur = tl_end.saturating_sub(start_frame);
        if tl_dur <= 0 {
            diags.push(Diagnostic::error(
                "INVALID_CLIP_RANGE",
                Some(format!("{c_path}.end")),
                format!("Clip '{label}' end ({tl_end}) must be after start ({start_frame})"),
            ));
            return (0, 0, start_frame);
        }
        let src_span = if speed_percent.abs() < 1e-6 {
            1
        } else {
            (convert_frames(tl_dur, seq_fps, src_fps) as f64 * speed_abs)
                .round()
                .clamp(1.0, (i64::MAX / 2) as f64) as i64
        };
        (s_in.saturating_add(src_span), Some(tl_dur))
    } else if let Some(dur_tv) = duration {
        match dur_tv.to_relative_frames(seq_fps) {
            Ok(tl_dur) if tl_dur > 0 => {
                let src_span = if speed_percent.abs() < 1e-6 {
                    1
                } else {
                    (convert_frames(tl_dur, seq_fps, src_fps) as f64 * speed_abs)
                        .round()
                        .clamp(1.0, (i64::MAX / 2) as f64) as i64
                };
                (s_in.saturating_add(src_span), Some(tl_dur))
            }
            Ok(_) => {
                diags.push(Diagnostic::error(
                    "INVALID_CLIP_DURATION",
                    Some(format!("{c_path}.duration")),
                    "Clip duration must be > 0",
                ));
                return (0, 0, start_frame);
            }
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.duration")), e));
                return (0, 0, start_frame);
            }
        }
    } else {
        (src_dur_frames, None)
    };

    let (ci, co) = validate_source_range(
        s_in,
        raw_out,
        src_dur_frames,
        false,
        label,
        c_path,
        clamp,
        diags,
    );
    if co <= ci {
        return (0, 0, start_frame);
    }

    let tl_dur = if speed_percent.abs() < 1e-6 {
        explicit_tl_dur.unwrap_or(default_still_frames).max(1)
    } else if let Some(ed) = explicit_tl_dur
        && ci == s_in
        && co == raw_out
    {
        ed.max(1)
    } else {
        let src_span_seq = convert_frames(co.saturating_sub(ci), src_fps, seq_fps) as f64;
        (src_span_seq / speed_abs)
            .round()
            .clamp(1.0, (i64::MAX / 2) as f64) as i64
    };

    (ci, co, start_frame.saturating_add(tl_dur))
}

#[allow(clippy::too_many_arguments)]
fn validate_source_range(
    src_in: i64,
    src_out: i64,
    src_dur: i64,
    is_still: bool,
    label: &str,
    diag_path: &str,
    clamp: bool,
    diags: &mut Vec<Diagnostic>,
) -> (i64, i64) {
    if is_still {
        return (0, src_out.max(1));
    }
    let mut ci = src_in;
    let mut co = src_out;

    if ci < 0 {
        let msg = format!("Source in-point ({ci}f) for '{label}' is negative");
        if clamp {
            diags.push(Diagnostic::warning("SOURCE_IN_CLAMPED", Some(format!("{diag_path}.in")), msg));
            ci = 0;
        } else {
            diags.push(Diagnostic::error("SOURCE_OUT_OF_BOUNDS", Some(format!("{diag_path}.in")), msg));
            return (0, 0);
        }
    }
    if co > src_dur {
        let msg = format!(
            "Source out-point ({co}f) for '{label}' exceeds asset duration ({src_dur}f)"
        );
        if clamp {
            diags.push(Diagnostic::warning("SOURCE_OUT_CLAMPED", Some(format!("{diag_path}.out")), msg));
            co = src_dur;
        } else {
            diags.push(Diagnostic::error("SOURCE_OUT_OF_BOUNDS", Some(format!("{diag_path}.out")), msg));
            return (0, 0);
        }
    }
    if co <= ci {
        diags.push(Diagnostic::error(
            "INVALID_SOURCE_RANGE",
            Some(diag_path.into()),
            format!("Source out ({co}f) must be greater than source in ({ci}f) for '{label}'"),
        ));
        return (0, 0);
    }
    (ci, co)
}

#[allow(clippy::too_many_arguments)]
fn apply_jl_cut_offsets(
    v_start: i64,
    v_end: i64,
    v_src_in: i64,
    v_src_out: i64,
    src_dur: i64,
    src_fps: Rational,
    seq_fps: Rational,
    speed_abs: f64,
    reversed: bool,
    in_off: Option<&TimeValue>,
    out_off: Option<&TimeValue>,
    item_path: &str,
    clamp: bool,
    diags: &mut Vec<Diagnostic>,
) -> (i64, i64, i64, i64) {
    let mut a_start = v_start;
    let mut a_end = v_end;
    let mut a_in = v_src_in;
    let mut a_out = v_src_out;
    let eff_speed = speed_abs.max(0.01);

    if let Some(io) = in_off {
        match io.to_relative_frames(seq_fps) {
            Ok(delta_seq) => {
                let delta_src =
                    (convert_frames(delta_seq, seq_fps, src_fps) as f64 * eff_speed).round() as i64;
                let mut new_start = v_start + delta_seq;
                if !reversed {
                    let mut new_in = v_src_in + delta_src;
                    if new_start < 0 {
                        let shift = -new_start;
                        new_start = 0;
                        new_in += (convert_frames(shift, seq_fps, src_fps) as f64 * eff_speed)
                            .round() as i64;
                    }
                    if new_in < 0 {
                        let msg = format!(
                            "J-cut audio_in_offset exceeds available source head handle ({v_src_in}f)"
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                -((convert_frames(v_src_in, src_fps, seq_fps) as f64) / eff_speed)
                                    .round() as i64;
                            new_start = (v_start + clamped_delta_seq).max(0);
                            new_in = 0;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            return (v_start, v_end, v_src_in, v_src_out);
                        }
                    }
                    a_start = new_start;
                    a_in = new_in;
                } else {
                    // Reversed playback runs backward from `v_src_out` down to `v_src_in`:
                    // head handle is above `v_src_out` up to `src_dur`.
                    let mut new_out = v_src_out - delta_src;
                    if new_start < 0 {
                        let shift = -new_start;
                        new_start = 0;
                        new_out -= (convert_frames(shift, seq_fps, src_fps) as f64 * eff_speed)
                            .round() as i64;
                    }
                    if new_out > src_dur {
                        let avail = (src_dur - v_src_out).max(0);
                        let msg = format!(
                            "J-cut audio_in_offset exceeds available reversed source head handle ({avail}f remaining)"
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                -((convert_frames(avail, src_fps, seq_fps) as f64) / eff_speed)
                                    .round() as i64;
                            new_start = (v_start + clamped_delta_seq).max(0);
                            new_out = src_dur;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            return (v_start, v_end, v_src_in, v_src_out);
                        }
                    }
                    a_start = new_start;
                    a_out = new_out;
                }
            }
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{item_path}.audio_in_offset")),
                e,
            )),
        }
    }

    if let Some(oo) = out_off {
        match oo.to_relative_frames(seq_fps) {
            Ok(delta_seq) => {
                let delta_src =
                    (convert_frames(delta_seq, seq_fps, src_fps) as f64 * eff_speed).round() as i64;
                let mut new_end = v_end + delta_seq;
                if !reversed {
                    let mut new_out = v_src_out + delta_src;
                    if new_out > src_dur {
                        let msg = format!(
                            "L-cut audio_out_offset exceeds available source tail handle ({}f remaining)",
                            src_dur - v_src_out
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                ((convert_frames(src_dur - v_src_out, src_fps, seq_fps) as f64)
                                    / eff_speed)
                                    .round() as i64;
                            new_end = v_end + clamped_delta_seq;
                            new_out = src_dur;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            return (a_start, v_end, a_in, v_src_out);
                        }
                    }
                    a_end = new_end;
                    a_out = new_out;
                } else {
                    // Reversed tail handle extends downward from `v_src_in` toward `0`.
                    let mut new_in = v_src_in - delta_src;
                    if new_in < 0 {
                        let msg = format!(
                            "L-cut audio_out_offset exceeds available reversed source tail handle ({v_src_in}f)"
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                ((convert_frames(v_src_in, src_fps, seq_fps) as f64) / eff_speed)
                                    .round() as i64;
                            new_end = v_end + clamped_delta_seq;
                            new_in = 0;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            return (a_start, v_end, v_src_in, a_out);
                        }
                    }
                    a_end = new_end;
                    a_in = new_in;
                }
            }
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{item_path}.audio_out_offset")),
                e,
            )),
        }
    }

    if a_end <= a_start || a_out <= a_in {
        diags.push(Diagnostic::error(
            "INVALID_JL_CUT",
            Some(item_path.into()),
            "J/L-cut audio offsets produced zero/negative audio clip duration",
        ));
        return (v_start, v_end, v_src_in, v_src_out);
    }

    (a_start, a_end, a_in, a_out)
}

#[allow(clippy::too_many_arguments)]
fn resolve_synthetic_end(
    start_frame: i64,
    end: Option<&Anchor>,
    duration: Option<&TimeValue>,
    default_frames: i64,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    anchors: &BTreeMap<String, ResolvedSpan>,
    c_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> i64 {
    if let Some(ea) = end {
        match ea.resolve(seq_fps, seq_start_tc_frame, anchors) {
            Ok(f) if f > start_frame => return f,
            Ok(f) => {
                diags.push(Diagnostic::error(
                    "INVALID_CLIP_RANGE",
                    Some(format!("{c_path}.end")),
                    format!("Clip end ({f}) must be after start ({start_frame})"),
                ));
                return start_frame;
            }
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.end")), e));
                return start_frame;
            }
        }
    }
    if let Some(dur) = duration {
        match dur.to_relative_frames(seq_fps) {
            Ok(f) if f > 0 => return start_frame + f,
            Ok(_) => {
                diags.push(Diagnostic::error(
                    "INVALID_CLIP_DURATION",
                    Some(format!("{c_path}.duration")),
                    "Clip duration must be > 0",
                ));
                return start_frame;
            }
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.duration")), e));
                return start_frame;
            }
        }
    }
    start_frame + default_frames
}

fn make_base_media_clip(
    id: String,
    rec: &AssetRecord,
    start_frame: i64,
    end_frame: i64,
    src_in: i64,
    src_out: i64,
) -> Clip {
    Clip {
        id,
        name: rec.asset.name.clone(),
        media_id: rec.asset.id.clone(),
        media_path: rec.asset.path.clone(),
        media_kind: rec.asset.media_kind,
        source_kind: ClipSourceKind::Media,
        start_frame,
        end_frame,
        source_in_frame: src_in,
        source_out_frame: src_out,
        source_fps: rec.asset.frame_rate,
        source_width: rec.asset.width,
        source_height: rec.asset.height,
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn make_source_clip(
    id: String,
    source: &ResolvedSource,
    records: &[AssetRecord],
    containers: &HashMap<String, CompiledContainer>,
    start_frame: i64,
    end_frame: i64,
    src_in: i64,
    src_out: i64,
    is_audio: bool,
) -> Clip {
    match source {
        ResolvedSource::Media(idx) => {
            let mut c = make_base_media_clip(id, &records[*idx], start_frame, end_frame, src_in, src_out);
            if is_audio {
                c.media_kind = MediaKind::Audio;
            }
            c
        }
        ResolvedSource::Container(cid) => {
            let cont = &containers[cid];
            Clip {
                id,
                name: cont.name.clone(),
                media_id: cont.seq_id.clone(),
                media_path: String::new(),
                media_kind: if is_audio {
                    MediaKind::Audio
                } else {
                    MediaKind::Video
                },
                source_kind: match cont.kind {
                    SequenceKind::MulticamClip => ClipSourceKind::MulticamClip,
                    SequenceKind::CompoundClip => ClipSourceKind::CompoundClip,
                    SequenceKind::Timeline => ClipSourceKind::NestedSequence,
                },
                start_frame,
                end_frame,
                source_in_frame: src_in,
                source_out_frame: src_out,
                source_fps: cont.fps,
                source_width: cont.width,
                source_height: cont.height,
                ..Default::default()
            }
        }
    }
}

fn make_title_clip(
    id: String,
    name: Option<String>,
    title: &TitleSpec,
    start_frame: i64,
    end_frame: i64,
    seq_fps: Rational,
) -> Clip {
    let first_line = title.text.lines().next().unwrap_or("Title").trim();
    let clip_name = name.unwrap_or_else(|| {
        if first_line.is_empty() {
            "Title".to_string()
        } else {
            first_line.chars().take(40).collect()
        }
    });
    Clip {
        id,
        name: clip_name,
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::Title,
        start_frame,
        end_frame,
        source_in_frame: 0,
        source_out_frame: end_frame - start_frame,
        source_fps: seq_fps,
        title_data: Some(TitleData {
            text: title.text.clone(),
            kind: title.kind,
            style: title.resolved_style(),
        }),
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_video_styling(
    clip: &mut Clip,
    transform: Option<&TransformSpec>,
    opacity: Option<f64>,
    blend_mode: Option<&str>,
    fade_in: Option<&TimeValue>,
    fade_out: Option<&TimeValue>,
    color: Option<&str>,
    note: Option<&str>,
    seq_fps: Rational,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if let Some(t) = transform {
        clip.motion = MotionTransform {
            scale: t.scale.unwrap_or(100.0),
            scale_y: t.scale_y,
            position_x: t.position_x.unwrap_or(0.0),
            position_y: t.position_y.unwrap_or(0.0),
            rotation: t.rotation.unwrap_or(0.0),
            crop_left: t.crop_left.unwrap_or(0.0),
            crop_right: t.crop_right.unwrap_or(0.0),
            crop_top: t.crop_top.unwrap_or(0.0),
            crop_bottom: t.crop_bottom.unwrap_or(0.0),
            flip_h: t.flip_h,
            flip_v: t.flip_v,
            ..Default::default()
        };
    }
    if let Some(op) = opacity {
        clip.opacity = op.clamp(0.0, 100.0);
    }
    if let Some(bm) = blend_mode {
        if let Some(parsed) = BlendMode::parse_name(bm) {
            clip.blend_mode = parsed;
        } else {
            diags.push(Diagnostic::warning(
                "UNKNOWN_BLEND_MODE",
                Some(format!("{diag_path}.blend_mode")),
                format!("Unrecognized blend_mode '{bm}'; using Normal"),
            ));
        }
    }
    if let Some(fi) = fade_in
        && let Ok(f) = fi.to_relative_frames(seq_fps)
    {
        clip.fade_in_frames = f.max(0);
    }
    if let Some(fo) = fade_out
        && let Ok(f) = fo.to_relative_frames(seq_fps)
    {
        clip.fade_out_frames = f.max(0);
    }
    if let Some(col) = color {
        apply_clip_color(clip, col, diag_path, diags);
    }
    if let Some(n) = note {
        clip.markers.push(Marker {
            frame: 0,
            duration_frames: 0,
            name: n.to_string(),
            comment: String::new(),
            color: color.unwrap_or("blue").to_string(),
            scope: MarkerScope::Clip,
            ..Default::default()
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_audio_styling(
    clip: &mut Clip,
    volume_db: Option<f64>,
    pan: Option<f64>,
    pitch_semitones: Option<f64>,
    fade_in: Option<&TimeValue>,
    fade_out: Option<&TimeValue>,
    color: Option<&str>,
    seq_fps: Rational,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if let Some(v) = volume_db {
        clip.volume_db = v.clamp(-96.0, 24.0);
    }
    if let Some(p) = pan {
        clip.pan = p.clamp(-100.0, 100.0);
    }
    if let Some(ps) = pitch_semitones {
        clip.pitch_semitones = ps.clamp(-24.0, 24.0);
    }
    if let Some(fi) = fade_in
        && let Ok(f) = fi.to_relative_frames(seq_fps)
    {
        clip.fade_in_frames = f.max(0);
    }
    if let Some(fo) = fade_out
        && let Ok(f) = fo.to_relative_frames(seq_fps)
    {
        clip.fade_out_frames = f.max(0);
    }
    if let Some(col) = color {
        apply_clip_color(clip, col, diag_path, diags);
    }
}

fn apply_clip_color(clip: &mut Clip, color: &str, diag_path: &str, diags: &mut Vec<Diagnostic>) {
    let preset = match color.trim().to_ascii_lowercase().as_str() {
        "purple" | "violet" => Some(0u8),
        "blue" | "iris" => Some(1),
        "cyan" | "teal" | "mint" => Some(2),
        "pink" | "lavender" | "rose" => Some(3),
        "sky" | "navy" => Some(4),
        "green" | "forest" => Some(5),
        "lime" => Some(6),
        "yellow" | "lemon" | "cream" => Some(9),
        "red" | "apricot" => Some(10),
        "magenta" => Some(12),
        "orange" | "sand" => Some(13),
        "brown" | "tan" => Some(15),
        "white" => Some(11),
        _ => None,
    };
    if let Some(idx) = preset {
        clip.label_preset_index = Some(idx);
        clip.label_name = Some(format!("BE.Prefs.LabelColors.{idx}"));
    } else {
        diags.push(Diagnostic::warning(
            "UNKNOWN_COLOR",
            Some(format!("{diag_path}.color")),
            format!("Unrecognized color '{color}'"),
        ));
    }
}

fn attach_transition_if_present(
    track: &mut Track,
    spec: Option<&TransitionSpec>,
    cut_frame: i64,
    seq_fps: Rational,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let Some(ts) = spec else {
        return;
    };
    let dur = match ts.duration.to_relative_frames(seq_fps) {
        Ok(f) if f > 0 => f,
        Ok(_) => {
            diags.push(Diagnostic::warning(
                "INVALID_TRANSITION_DURATION",
                Some(diag_path.into()),
                "Transition duration must be > 0; skipping",
            ));
            return;
        }
        Err(e) => {
            diags.push(Diagnostic::error("INVALID_TIME", Some(diag_path.into()), e));
            return;
        }
    };
    let align = ts
        .alignment
        .as_deref()
        .unwrap_or("center")
        .to_ascii_lowercase();
    let (start_f, end_f) = match align.as_str() {
        "start" => (cut_frame, cut_frame + dur),
        "end" => ((cut_frame - dur).max(0), cut_frame),
        _ => {
            let half = dur / 2;
            let s = (cut_frame - half).max(0);
            (s, s + dur)
        }
    };
    let (name, effect_id) = ts.kind.canonical_name_and_id();
    track.transitions.push(Transition {
        name: name.to_string(),
        effect_id: effect_id.to_string(),
        start_frame: start_f,
        end_frame: end_f,
        alignment: align,
        ..Default::default()
    });
}

fn apply_ducking_keyframes(
    clip: &mut Clip,
    raw_intervals: &[(i64, i64)],
    duck_db: f64,
    ramp_sec: f64,
    seq_fps: Rational,
) {
    let fps_f = seq_fps.as_f64();
    let clip_start_sec = clip.start_frame as f64 / fps_f;
    let clip_dur_sec = clip.duration_frames() as f64 / fps_f;
    if clip_dur_sec <= 0.05 {
        return;
    }

    // Clip intervals to [0, clip_dur_sec] in clip-local seconds and merge gaps <= 2 * ramp_sec
    let mut local: Vec<(f64, f64)> = raw_intervals
        .iter()
        .filter_map(|&(s, e)| {
            let ls = (s as f64 / fps_f - clip_start_sec).max(0.0);
            let le = (e as f64 / fps_f - clip_start_sec).min(clip_dur_sec);
            if le > ls + 0.02 { Some((ls, le)) } else { None }
        })
        .collect();
    if local.is_empty() {
        return;
    }
    local.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in local {
        if let Some(last) = merged.last_mut()
            && s <= last.1 + ramp_sec * 2.0
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }

    let base_db = clip.volume_db;
    let ducked_db = (base_db + duck_db).clamp(-96.0, 24.0);
    let mut kfs: Vec<ScalarKeyframe> = Vec::new();
    let push_kf = |kfs: &mut Vec<ScalarKeyframe>, t: f64, v: f64| {
        let tc = t.clamp(0.0, clip_dur_sec);
        if let Some(last) = kfs.last_mut()
            && (last.time_sec - tc).abs() < 1e-4
        {
            last.value = v;
            return;
        }
        kfs.push(ScalarKeyframe {
            time_sec: (tc * 1000.0).round() / 1000.0,
            value: v,
            interpolation: Default::default(),
        });
    };

    for (s, e) in merged {
        let pre = (s - ramp_sec).max(0.0);
        let post = (e + ramp_sec).min(clip_dur_sec);
        if pre > 0.0 {
            push_kf(&mut kfs, pre, base_db);
        }
        push_kf(&mut kfs, s, ducked_db);
        push_kf(&mut kfs, e, ducked_db);
        if post < clip_dur_sec {
            push_kf(&mut kfs, post, base_db);
        }
    }

    if kfs.len() >= 2 {
        clip.volume_keyframes = kfs;
    }
}

fn resolve_marker(
    m: &MarkerSpec,
    scope: MarkerScope,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    anchors: &BTreeMap<String, ResolvedSpan>,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<Marker> {
    let frame = match m.at.resolve(seq_fps, seq_start_tc_frame, anchors) {
        Ok(f) => f.max(0),
        Err(e) => {
            diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{diag_path}.at")), e));
            return None;
        }
    };
    let duration_frames = match &m.duration {
        Some(tv) => tv.to_relative_frames(seq_fps).unwrap_or(0).max(0),
        None => 0,
    };
    Some(Marker {
        frame,
        duration_frames,
        name: m.name.clone(),
        comment: m.comment.clone().unwrap_or_default(),
        color: m.color.clone().unwrap_or_else(|| "blue".to_string()),
        scope,
        ..Default::default()
    })
}

fn roll_trim_spine_audio(clips: &mut [Clip], seq_fps: Rational, l_cut_ids: &BTreeSet<String>) {
    for i in 1..clips.len() {
        let (left, right) = clips.split_at_mut(i);
        let prev = &mut left[i - 1];
        let cur = &mut right[0];
        if cur.start_frame < prev.end_frame && cur.start_frame > prev.start_frame {
            let trim_seq = prev.end_frame.saturating_sub(cur.start_frame);
            if l_cut_ids.contains(&prev.id) && prev.end_frame < cur.end_frame {
                // L-cut roll: prev extended into cur, so trim cur's head forward to prev.end_frame
                let cur_speed = (cur.speed_percent.abs() / 100.0).clamp(0.01, 1000.0);
                let trim_src = (convert_frames(trim_seq, seq_fps, cur.source_fps) as f64
                    * cur_speed)
                    .round()
                    .clamp(0.0, (i64::MAX / 2) as f64) as i64;
                if cur.reversed {
                    if cur.source_out_frame.saturating_sub(trim_src) > cur.source_in_frame {
                        cur.start_frame = prev.end_frame;
                        cur.source_out_frame = cur.source_out_frame.saturating_sub(trim_src);
                        continue;
                    }
                } else if cur.source_in_frame.saturating_add(trim_src) < cur.source_out_frame {
                    cur.start_frame = prev.end_frame;
                    cur.source_in_frame = cur.source_in_frame.saturating_add(trim_src);
                    continue;
                }
            }
            // J-cut roll: trim prev's tail back to cur.start_frame
            let prev_speed = (prev.speed_percent.abs() / 100.0).clamp(0.01, 1000.0);
            let trim_src = (convert_frames(trim_seq, seq_fps, prev.source_fps) as f64 * prev_speed)
                .round()
                .clamp(0.0, (i64::MAX / 2) as f64) as i64;
            if prev.reversed {
                if prev.source_in_frame.saturating_add(trim_src) < prev.source_out_frame {
                    prev.end_frame = cur.start_frame;
                    prev.source_in_frame = prev.source_in_frame.saturating_add(trim_src);
                }
            } else if prev.source_out_frame.saturating_sub(trim_src) > prev.source_in_frame {
                prev.end_frame = cur.start_frame;
                prev.source_out_frame = prev.source_out_frame.saturating_sub(trim_src);
            }
        }
    }
}

fn check_track_overlaps(
    sorted_clips: &[Clip],
    track_label: &str,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    for pair in sorted_clips.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if b.start_frame < a.end_frame {
            diags.push(Diagnostic::error(
                "CLIP_OVERLAP",
                Some(diag_path.into()),
                format!(
                    "Overlapping clips on {track_label}: '{}' [{}..{}] overlaps '{}' [{}..{}]",
                    a.name, a.start_frame, a.end_frame, b.name, b.start_frame, b.end_frame
                ),
            ));
        }
    }
}

fn parse_speed(raw: f64, diag_path: &str, diags: &mut Vec<Diagnostic>) -> (f64, bool, f64) {
    if !raw.is_finite() {
        diags.push(Diagnostic::error(
            "INVALID_SPEED",
            Some(format!("{diag_path}.speed")),
            "Clip speed must be finite",
        ));
        return (100.0, false, 1.0);
    }
    let abs = raw.abs();
    if abs < 1e-6 {
        (0.0, false, 0.0)
    } else if !(0.01..=1000.0).contains(&abs) {
        diags.push(Diagnostic::error(
            "INVALID_SPEED",
            Some(format!("{diag_path}.speed")),
            format!("Clip speed ({raw}) must be 0 (freeze) or have magnitude in 0.01..=1000.0"),
        ));
        (100.0, false, 1.0)
    } else if raw < 0.0 {
        (abs * 100.0, true, abs)
    } else {
        (abs * 100.0, false, abs)
    }
}

fn ensure_track<'a>(
    map: &'a mut BTreeMap<usize, Track>,
    index: usize,
    kind: TrackKind,
    name: &str,
    audio_channels: u32,
) -> &'a mut Track {
    map.entry(index).or_insert_with(|| Track {
        index,
        kind,
        name: name.to_string(),
        enabled: true,
        locked: false,
        muted: false,
        solo: false,
        audio_channels,
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        clips: Vec::new(),
        transitions: Vec::new(),
        markers: Vec::new(),
    })
}

fn register_anchor(
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    id: &str,
    start_frame: i64,
    end_frame: i64,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if anchors.contains_key(id) {
        diags.push(Diagnostic::warning(
            "DUPLICATE_ANCHOR_ID",
            Some(format!("{diag_path}.id")),
            format!("Duplicate anchor id '{id}'; later definition overwrites earlier one"),
        ));
    }
    anchors.insert(
        id.to_string(),
        ResolvedSpan {
            start_frame,
            end_frame,
        },
    );
}

fn load_cached_transcript(
    path: &Path,
    cache: &mut HashMap<PathBuf, Transcript>,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<Transcript> {
    if let Some(tr) = cache.get(path) {
        return Some(tr.clone());
    }
    match load_transcript_file(path) {
        Ok(tr) => {
            cache.insert(path.to_path_buf(), tr.clone());
            Some(tr)
        }
        Err(e) => {
            diags.push(Diagnostic::warning(
                "TRANSCRIPT_LOAD_FAILED",
                Some(diag_path.into()),
                e.to_string(),
            ));
            None
        }
    }
}

fn infer_sequence_format(
    spec: &SequenceSpec,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
) -> Option<(Rational, u32, u32)> {
    // Check spine first
    for item in &spec.spine {
        if let SpineItem::Clip(sc) = item {
            if let Some(mc) = &sc.multicam
                && let Some(c) = containers.get(mc)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(cp) = &sc.compound
                && let Some(c) = containers.get(cp)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(m) = &sc.media
                && let Some(idx) = lookup_asset_index(records, rel_to_idx, m)
                && records[idx].asset.media_kind == MediaKind::Video
                && records[idx].asset.width > 0
            {
                let a = &records[idx].asset;
                return Some((a.frame_rate, a.width, a.height));
            }
        }
    }
    // Check explicit video tracks
    for vt in &spec.video_tracks {
        for vc in &vt.clips {
            if let Some(mc) = &vc.multicam
                && let Some(c) = containers.get(mc)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(cp) = &vc.compound
                && let Some(c) = containers.get(cp)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(m) = &vc.media
                && let Some(idx) = lookup_asset_index(records, rel_to_idx, m)
                && records[idx].asset.media_kind == MediaKind::Video
                && records[idx].asset.width > 0
            {
                let a = &records[idx].asset;
                return Some((a.frame_rate, a.width, a.height));
            }
        }
    }
    // Fall back to first video asset in manifest
    records
        .iter()
        .find(|r| r.asset.media_kind == MediaKind::Video && r.asset.width > 0)
        .map(|r| (r.asset.frame_rate, r.asset.width, r.asset.height))
}

fn build_project_bins(
    cfg: &BinConfig,
    records: &[AssetRecord],
    included_indices: &[usize],
    sequences: &[Sequence],
    rel_to_idx: &HashMap<String, usize>,
    diags: &mut Vec<Diagnostic>,
) -> Vec<ProjectBin> {
    let mut bins: Vec<ProjectBin> = Vec::new();
    match cfg {
        BinConfig::Mode(BinMode::None) => {}
        BinConfig::Mode(BinMode::Flat) => {
            if !included_indices.is_empty() {
                bins.push(ProjectBin {
                    id: "bin-media".into(),
                    name: "Media".into(),
                    parent_id: None,
                    media_paths: included_indices
                        .iter()
                        .map(|&i| records[i].asset.path.clone())
                        .collect(),
                    sequence_ids: Vec::new(),
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                });
            }
            add_sequence_bins(&mut bins, sequences);
        }
        BinConfig::Mode(BinMode::MirrorFolders) => {
            let mut folder_to_id: BTreeMap<String, String> = BTreeMap::new();
            let mut root_media: Vec<String> = Vec::new();

            for &idx in included_indices {
                let rec = &records[idx];
                let parent = Path::new(&rec.rel_path)
                    .parent()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                if parent.is_empty() {
                    root_media.push(rec.asset.path.clone());
                    continue;
                }
                // Ensure every ancestor folder bin exists
                let mut cur_key = String::new();
                let mut parent_bin_id: Option<String> = None;
                for seg in parent.split('/').filter(|s| !s.is_empty()) {
                    if !cur_key.is_empty() {
                        cur_key.push('/');
                    }
                    cur_key.push_str(seg);
                    if let Some(existing_id) = folder_to_id.get(&cur_key) {
                        parent_bin_id = Some(existing_id.clone());
                    } else {
                        let new_id = format!("bin-dir-{}", folder_to_id.len() + 1);
                        bins.push(ProjectBin {
                            id: new_id.clone(),
                            name: seg.to_string(),
                            parent_id: parent_bin_id.clone(),
                            media_paths: Vec::new(),
                            sequence_ids: Vec::new(),
                            label_name: None,
                            label_preset_index: None,
                            metadata: BTreeMap::new(),
                            custom_metadata: BTreeMap::new(),
                        });
                        folder_to_id.insert(cur_key.clone(), new_id.clone());
                        parent_bin_id = Some(new_id);
                    }
                }
                if let Some(leaf_id) = parent_bin_id
                    && let Some(b) = bins.iter_mut().find(|b| b.id == leaf_id)
                {
                    b.media_paths.push(rec.asset.path.clone());
                }
            }

            if !root_media.is_empty() {
                bins.insert(
                    0,
                    ProjectBin {
                        id: "bin-media-root".into(),
                        name: "Media".into(),
                        parent_id: None,
                        media_paths: root_media,
                        sequence_ids: Vec::new(),
                        label_name: None,
                        label_preset_index: None,
                        metadata: BTreeMap::new(),
                        custom_metadata: BTreeMap::new(),
                    },
                );
            }
            add_sequence_bins(&mut bins, sequences);
        }
        BinConfig::Custom(custom_bins) => {
            let mut counter = 1usize;
            for bs in custom_bins {
                flatten_custom_bin(
                    bs,
                    None,
                    &mut counter,
                    records,
                    rel_to_idx,
                    sequences,
                    &mut bins,
                    diags,
                );
            }
        }
    }
    bins
}

fn add_sequence_bins(bins: &mut Vec<ProjectBin>, sequences: &[Sequence]) {
    let mc_ids: Vec<String> = sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::MulticamClip)
        .map(|s| s.id.clone())
        .collect();
    if !mc_ids.is_empty() {
        bins.push(ProjectBin {
            id: "bin-multicams".into(),
            name: "Multicams".into(),
            parent_id: None,
            media_paths: Vec::new(),
            sequence_ids: mc_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }
    let cp_ids: Vec<String> = sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::CompoundClip)
        .map(|s| s.id.clone())
        .collect();
    if !cp_ids.is_empty() {
        bins.push(ProjectBin {
            id: "bin-compounds".into(),
            name: "Compounds".into(),
            parent_id: None,
            media_paths: Vec::new(),
            sequence_ids: cp_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }
    let tl_ids: Vec<String> = sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::Timeline)
        .map(|s| s.id.clone())
        .collect();
    if !tl_ids.is_empty() {
        bins.push(ProjectBin {
            id: "bin-sequences".into(),
            name: "Sequences".into(),
            parent_id: None,
            media_paths: Vec::new(),
            sequence_ids: tl_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_custom_bin(
    spec: &BinSpec,
    parent_id: Option<String>,
    counter: &mut usize,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    sequences: &[Sequence],
    out: &mut Vec<ProjectBin>,
    diags: &mut Vec<Diagnostic>,
) {
    let id = format!("bin-custom-{counter}");
    *counter += 1;
    let mut media_paths = Vec::new();
    for m in &spec.media {
        if let Some(idx) = lookup_asset_index(records, rel_to_idx, m) {
            media_paths.push(records[idx].asset.path.clone());
        } else {
            diags.push(Diagnostic::warning(
                "BIN_MEDIA_NOT_FOUND",
                Some(format!("bins.{}", spec.name)),
                format!("Custom bin '{}' references unknown media '{m}'", spec.name),
            ));
        }
    }
    let mut sequence_ids = Vec::new();
    for sq in &spec.sequences {
        if let Some(found) = sequences
            .iter()
            .find(|s| s.id == *sq || s.name.eq_ignore_ascii_case(sq))
        {
            sequence_ids.push(found.id.clone());
        } else {
            diags.push(Diagnostic::warning(
                "BIN_SEQUENCE_NOT_FOUND",
                Some(format!("bins.{}", spec.name)),
                format!("Custom bin '{}' references unknown sequence '{sq}'", spec.name),
            ));
        }
    }
    out.push(ProjectBin {
        id: id.clone(),
        name: spec.name.clone(),
        parent_id,
        media_paths,
        sequence_ids,
        label_name: None,
        label_preset_index: None,
        metadata: BTreeMap::new(),
        custom_metadata: BTreeMap::new(),
    });
    for child in &spec.children {
        flatten_custom_bin(
            child,
            Some(id.clone()),
            counter,
            records,
            rel_to_idx,
            sequences,
            out,
            diags,
        );
    }
}

fn summarize_sequence(seq: &Sequence, anchors: BTreeMap<String, ResolvedSpan>) -> SequenceSummary {
    let dur = seq.computed_duration_frames();
    let fps_f = seq.frame_rate.as_f64();
    let video_clips = seq.video_tracks.iter().map(|t| t.clips.len()).sum();
    let audio_clips = seq.audio_tracks.iter().map(|t| t.clips.len()).sum();
    let subtitle_cues = seq.subtitle_tracks.iter().map(|t| t.cues.len()).sum();
    let mut resolved_anchors = BTreeMap::new();
    for (k, sp) in anchors {
        resolved_anchors.insert(
            k,
            AnchorSummary {
                start_frame: sp.start_frame,
                end_frame: sp.end_frame,
                start_sec: (sp.start_frame as f64 / fps_f * 1000.0).round() / 1000.0,
                end_sec: (sp.end_frame as f64 / fps_f * 1000.0).round() / 1000.0,
                start_tc: frames_to_timecode(seq.start_tc_frame + sp.start_frame, seq.frame_rate),
            },
        );
    }
    SequenceSummary {
        id: seq.id.clone(),
        name: seq.name.clone(),
        kind: seq.kind,
        width: seq.width,
        height: seq.height,
        fps: seq.frame_rate.label(),
        duration_frames: dur,
        duration_sec: (dur as f64 / fps_f * 1000.0).round() / 1000.0,
        duration_tc: frames_to_timecode(dur, seq.frame_rate),
        video_tracks: seq.video_tracks.len(),
        audio_tracks: seq.audio_tracks.len(),
        video_clips,
        audio_clips,
        subtitle_cues,
        markers: seq.markers.len(),
        resolved_anchors,
    }
}

fn lookup_asset_index(
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    query: &str,
) -> Option<usize> {
    let norm = normalize_rel_path(query);
    if let Some(&idx) = rel_to_idx.get(&norm) {
        return Some(idx);
    }
    if let Some((idx, _)) = records
        .iter()
        .enumerate()
        .find(|(_, r)| r.rel_path.eq_ignore_ascii_case(&norm))
    {
        return Some(idx);
    }
    // Also match absolute path if provided
    if let Some((idx, _)) = records
        .iter()
        .enumerate()
        .find(|(_, r)| r.abs_path.to_string_lossy() == query)
    {
        return Some(idx);
    }
    // Unique filename fallback
    let matches: Vec<usize> = records
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            Path::new(&r.rel_path)
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(&norm))
        })
        .map(|(i, _)| i)
        .collect();
    if matches.len() == 1 {
        Some(matches[0])
    } else {
        None
    }
}

fn resolve_path(base: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { base.join(p) }
}

fn convert_frames(frames: i64, from_fps: Rational, to_fps: Rational) -> i64 {
    if from_fps == to_fps {
        return frames;
    }
    let sec = frames as f64 / from_fps.as_f64();
    (sec * to_fps.as_f64()).round() as i64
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

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn parse_speed_rejects_out_of_range_values() {
        let mut diags = Vec::new();
        let (pct, rev, abs) = parse_speed(0.0001, "clip", &mut diags);
        assert_eq!((pct, rev, abs), (100.0, false, 1.0));
        assert!(diags.iter().any(|d| d.code == "INVALID_SPEED"));

        diags.clear();
        let (pct2, _, _) = parse_speed(5000.0, "clip", &mut diags);
        assert_eq!(pct2, 100.0);
        assert!(diags.iter().any(|d| d.code == "INVALID_SPEED"));

        diags.clear();
        let (pct3, rev3, abs3) = parse_speed(-2.0, "clip", &mut diags);
        assert!(diags.is_empty());
        assert_eq!((pct3, rev3, abs3), (200.0, true, 2.0));
    }

    #[test]
    fn roll_trim_spine_audio_trims_correct_edge_for_reversed_clips() {
        // J-cut into reversed prev clip -> must advance prev.source_in_frame (not decrement source_out_frame)
        let mut clips = vec![
            Clip {
                id: "a1".into(),
                start_frame: 0,
                end_frame: 100,
                source_in_frame: 20,
                source_out_frame: 120,
                source_fps: Rational::FPS_25,
                speed_percent: 100.0,
                reversed: true,
                ..Default::default()
            },
            Clip {
                id: "a2".into(),
                start_frame: 80,
                end_frame: 180,
                source_in_frame: 0,
                source_out_frame: 100,
                source_fps: Rational::FPS_25,
                speed_percent: 100.0,
                reversed: true,
                ..Default::default()
            },
        ];
        roll_trim_spine_audio(&mut clips, Rational::FPS_25, &BTreeSet::new());
        assert_eq!(clips[0].end_frame, 80);
        assert_eq!(clips[0].source_in_frame, 40);
        assert_eq!(clips[0].source_out_frame, 120);

        // L-cut from prev into reversed cur clip -> must decrement cur.source_out_frame
        let mut l_clips = vec![
            Clip {
                id: "l1".into(),
                start_frame: 0,
                end_frame: 120,
                source_in_frame: 0,
                source_out_frame: 120,
                source_fps: Rational::FPS_25,
                speed_percent: 100.0,
                reversed: false,
                ..Default::default()
            },
            Clip {
                id: "l2".into(),
                start_frame: 100,
                end_frame: 200,
                source_in_frame: 0,
                source_out_frame: 100,
                source_fps: Rational::FPS_25,
                speed_percent: 100.0,
                reversed: true,
                ..Default::default()
            },
        ];
        let l_ids = BTreeSet::from(["l1".to_string()]);
        roll_trim_spine_audio(&mut l_clips, Rational::FPS_25, &l_ids);
        assert_eq!(l_clips[1].start_frame, 120);
        assert_eq!(l_clips[1].source_in_frame, 0);
        assert_eq!(l_clips[1].source_out_frame, 80);
    }

    #[test]
    fn apply_jl_cut_offsets_adjusts_reversed_head_and_tail_handles() {
        let mut diags = Vec::new();
        // 20s (500f) clip @ 25fps, reversed, using [0..250] on timeline [100..350].
        // J-cut -1.0s (-25f) must extend source_out_frame from 250 -> 275 (not fail on source_in=0).
        let (a_start, a_end, a_in, a_out) = apply_jl_cut_offsets(
            100,
            350,
            0,
            250,
            500,
            Rational::FPS_25,
            Rational::FPS_25,
            1.0,
            true,
            Some(&TimeValue::Seconds(-1.0)),
            None,
            "seq.spine[0]",
            false,
            &mut diags,
        );
        assert!(diags.is_empty(), "expected no errors, got {diags:?}");
        assert_eq!((a_start, a_end, a_in, a_out), (75, 350, 0, 275));

        // L-cut +1.0s (+25f) on reversed [125..375] must extend source_in_frame from 125 -> 100.
        let (l_start, l_end, l_in, l_out) = apply_jl_cut_offsets(
            100,
            350,
            125,
            375,
            500,
            Rational::FPS_25,
            Rational::FPS_25,
            1.0,
            true,
            None,
            Some(&TimeValue::Seconds(1.0)),
            "seq.spine[0]",
            false,
            &mut diags,
        );
        assert!(diags.is_empty(), "expected no errors, got {diags:?}");
        assert_eq!((l_start, l_end, l_in, l_out), (100, 375, 100, 375));
    }

    #[test]
    fn compile_fixes_clamped_negative_in_auto_track_collision_and_bwf_non25fps_tc() {
        let mut bwf_meta = BTreeMap::new();
        // 01:00:00.800 @ 48kHz = 172_838_400 samples
        bwf_meta.insert("BWF TimeReference".to_string(), "172838400".to_string());
        let manifest = MediaManifest {
            schema_version: 1,
            media_root: "/media".into(),
            assets: vec![
                AssetEntry {
                    path: "ShotA.mov".into(),
                    absolute_path: Some("/media/ShotA.mov".into()),
                    kind: MediaKind::Video,
                    duration_sec: 10.0,
                    duration_frames: 300,
                    fps: Some("30".into()),
                    width: 1920,
                    height: 1080,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    start_tc: Some("01:00:00:24".into()),
                    start_tc_frame: 108_024,
                    has_embedded_tc: true,
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    video_codec: None,
                    audio_codec: None,
                    color_space: None,
                    is_vfr: false,
                    transcript: None,
                    metadata: BTreeMap::new(),
                },
                AssetEntry {
                    path: "Zoom.wav".into(),
                    absolute_path: Some("/media/Zoom.wav".into()),
                    kind: MediaKind::Audio,
                    duration_sec: 10.0,
                    duration_frames: 250,
                    fps: None,
                    width: 0,
                    height: 0,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    // 25fps-formatted BWF TC from prober (01:00:00.800 = :20 @ 25fps)
                    start_tc: Some("01:00:00:20".into()),
                    start_tc_frame: 90_020,
                    has_embedded_tc: true,
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    video_codec: None,
                    audio_codec: None,
                    color_space: None,
                    is_vfr: false,
                    transcript: None,
                    metadata: bwf_meta,
                },
            ],
            ..Default::default()
        };

        let spec_json = r#"{
            "name": "Fixes30p",
            "fps": "30",
            "sequences": [{
                "name": "Main",
                "spine": [
                    { "media": "ShotA.mov", "in": -2.0, "duration": 5.0 }
                ],
                "video_tracks": [
                    {
                        "name": "AutoOverlay",
                        "clips": [{ "media": "ShotA.mov", "at": 0.0, "in": 0.0, "out": 2.0 }]
                    },
                    {
                        "index": 2,
                        "name": "ExplicitV2",
                        "clips": [{ "title": { "text": "Hi" }, "at": 0.0, "duration": 2.0 }]
                    }
                ],
                "audio_tracks": [
                    {
                        "name": "AutoAudio",
                        "clips": [{ "media": "Zoom.wav", "at": 0.0, "in": 0.0, "out": 2.0 }]
                    },
                    {
                        "index": 2,
                        "name": "ExplicitA2",
                        "clips": [{ "media": "Zoom.wav", "at": 0.0, "in": 0.0, "out": 2.0 }]
                    }
                ]
            }]
        }"#;
        let spec: DraftSpec = serde_json::from_str(spec_json).expect("parse spec");
        let opts = CompileOptions {
            clamp: true,
            ..Default::default()
        };
        let compiled = compile_draft(&spec, &manifest, Path::new("/media"), opts, None)
            .expect("compile draft");
        assert!(
            !compiled
                .report
                .diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::Error),
            "expected no errors, got: {:?}",
            compiled.report.diagnostics
        );
        let proj = compiled.project;

        // 1. Clamped negative source_in (-2s, dur 5s -> [0..3s] = 90 frames @ 30fps) must have timeline dur 90f, not 150f!
        let spine_clip = &proj.sequences[0].video_tracks[0].clips[0];
        assert_eq!(spine_clip.source_in_frame, 0);
        assert_eq!(spine_clip.source_out_frame, 90);
        assert_eq!(spine_clip.duration_frames(), 90);

        // 2. Auto-assigned video & audio tracks must skip explicit index 2 -> V3 and A3 (no overlap/clobber!)
        assert_eq!(proj.sequences[0].video_tracks.len(), 3);
        assert_eq!(proj.sequences[0].video_tracks[1].index, 2);
        assert_eq!(proj.sequences[0].video_tracks[1].name, "ExplicitV2");
        assert_eq!(proj.sequences[0].video_tracks[2].index, 3);
        assert_eq!(proj.sequences[0].video_tracks[2].name, "AutoOverlay");
        assert_eq!(proj.sequences[0].audio_tracks.len(), 3);
        assert_eq!(proj.sequences[0].audio_tracks[1].index, 2);
        assert_eq!(proj.sequences[0].audio_tracks[1].name, "ExplicitA2");
        assert_eq!(proj.sequences[0].audio_tracks[2].index, 3);
        assert_eq!(proj.sequences[0].audio_tracks[2].name, "AutoAudio");

        // 3. BWF WAV at 01:00:00.800 in 30fps project must resolve to 108_024 frames ("01:00:00:24"), matching ShotA!
        let wav_asset = proj
            .media_assets
            .iter()
            .find(|a| a.name == "Zoom.wav")
            .expect("Zoom.wav asset");
        assert_eq!(wav_asset.source_tc_frame, 108_024);
        assert_eq!(wav_asset.source_tc_string, "01:00:00:24");
    }
}
