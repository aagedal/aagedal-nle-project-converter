use crate::compile::CompileOptions;
use crate::error::{Diagnostic, DiagnosticSeverity, DraftResult};
use crate::manifest::{AssetEntry, MediaManifest, MediaProber, normalize_rel_path};
use crate::spec::{
    AudioBusSpec, AudioTrackSpec, BinConfig, BinMode, DraftSpec, MarkerSpec, MulticamSpec,
    SequenceSpec, SubtitleCueSpec, SubtitleTrackSpec, VideoTrackSpec,
};
use crate::time::{Anchor, AnchorRef, ExplicitTime, FpsSpec, ResolutionSpec, ResolvedSpan, TimeValue};
use crate::transcript::load_transcript_file;
use nle_core::{
    Marker, MarkerScope, MediaAsset, MediaKind, Project, Rational, Sequence, SequenceKind,
    SubtitleCue, SubtitleTrack, Track, frames_to_timecode,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

fn default_schema_version() -> u32 {
    1
}

/// Declarative non-destructive patch specification applied onto an existing `Project`
/// (`.nleproject`/`.nleprojz`, `.drp`, `.prproj`, `.fcpxml`, etc.) while preserving all
/// existing color grades, curves, Power Windows / tracked masks, effects, and audio buses.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchSpec {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Optional base folder for resolving newly added media or transcript file paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_root: Option<String>,
    /// Optional output project name override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// Optional new multicam containers to register into the project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_multicams: Vec<MulticamSpec>,
    /// Optional new compound clips to register into the project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_compounds: Vec<SequenceSpec>,
    /// Non-destructive edits targeting existing sequences in the project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequence_patches: Vec<SequencePatchSpec>,
    /// Brand-new editorial sequences (e.g. a Selects or Social Cutdown timeline) to append.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub append_sequences: Vec<SequenceSpec>,
}

/// Non-destructive edits targeting a single existing sequence by ID or name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SequencePatchSpec {
    /// Target sequence ID or exact name (case-insensitive). If omitted and the project contains
    /// exactly one `SequenceKind::Timeline` sequence, that sequence is selected automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<String>,
    /// Optional new display name for the target sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename: Option<String>,
    /// Sequence-level timeline markers to append (supports `@<existing_clip_id>` anchors).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_markers: Vec<MarkerSpec>,
    /// New video tracks (e.g. B-roll, titles, adjustment layers) or non-overlapping clips
    /// merged into an existing track index without modifying existing clips/grades/masks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_video_tracks: Vec<VideoTrackSpec>,
    /// New audio tracks (e.g. music, SFX, VO) routed optionally to existing audio buses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_audio_tracks: Vec<AudioTrackSpec>,
    /// New subtitle tracks to attach (explicit cues and/or imported from `.srt` / Whisper `.json`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_subtitles: Vec<PatchSubtitleTrackSpec>,
    /// Non-destructive shift / scale / text-update / cue-append operations on existing subtitle tracks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retime_subtitles: Vec<SubtitleRetimeSpec>,
}

/// Subtitle track to add during a patch (supports inline `cues` and/or `from_transcript`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchSubtitleTrackSpec {
    #[serde(flatten)]
    pub track: SubtitleTrackSpec,
    /// Optional `.srt` or Whisper `.json` path to import cues from (timeline-relative timestamps).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_transcript: Option<String>,
    /// Optional timeline offset applied to imported transcript cues (e.g. `0.0` or `"@clip_1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<Anchor>,
}

/// Non-destructive re-timing and cue-editing operation targeting an existing subtitle track.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubtitleRetimeSpec {
    /// Target subtitle track name or 1-based index string (e.g. `"1"`, `"English"`).
    /// Omit to apply to all subtitle tracks on the sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    /// Signed time shift applied to matching cues (e.g. `-0.25`, `1.5`, `{ "frames": -5 }`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<TimeValue>,
    /// Optional timing scale factor applied before `offset` (e.g. `1.0416667` for 24->25fps conform).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Optional start of timeline window restricting which cues are shifted/scaled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Anchor>,
    /// Optional end of timeline window restricting which cues are shifted/scaled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Anchor>,
    /// Per-cue edits (text change, re-timing, enable/disable, or deletion).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub update_cues: Vec<SubtitleCueUpdate>,
    /// Additional cues to append onto the targeted subtitle track(s).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_cues: Vec<SubtitleCueSpec>,
}

/// Targeted edit for an individual cue on an existing subtitle track.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubtitleCueUpdate {
    /// Cue ID to match (e.g. `"sub-0001"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 0-based cue index to match when `id` is omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub delete: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PatchOptions {
    pub clamp: bool,
    pub strict: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchReport {
    pub project_name: String,
    pub sequences_patched: usize,
    pub sequences_appended: usize,
    pub multicams_added: usize,
    pub compounds_added: usize,
    pub markers_added: usize,
    pub video_clips_added: usize,
    pub audio_clips_added: usize,
    pub subtitle_tracks_added: usize,
    pub subtitle_cues_modified: usize,
    pub assets_added: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

/// Non-destructively apply `patch` onto `project` in place.
///
/// Existing clips, color grades (`lumetri_effects`), curves, Power Windows / tracked masks,
/// audio buses, third-party effects, and bins are preserved untouched.
pub fn apply_patch_to_project(
    project: &mut Project,
    patch: &PatchSpec,
    manifest: Option<&MediaManifest>,
    media_root: Option<&Path>,
    prober: Option<&dyn MediaProber>,
    options: PatchOptions,
) -> DraftResult<PatchReport> {
    let mut working = project.clone();
    let report = apply_patch_to_project_inner(
        &mut working,
        patch,
        manifest,
        media_root,
        prober,
        options,
    )?;
    if report.error_count == 0 && (!options.strict || report.warning_count == 0) {
        *project = working;
    }
    Ok(report)
}

fn apply_patch_to_project_inner(
    project: &mut Project,
    patch: &PatchSpec,
    manifest: Option<&MediaManifest>,
    media_root: Option<&Path>,
    prober: Option<&dyn MediaProber>,
    options: PatchOptions,
) -> DraftResult<PatchReport> {
    let mut diags: Vec<Diagnostic> = Vec::new();
    let mut report = PatchReport {
        project_name: project.name.clone(),
        ..Default::default()
    };

    if patch.schema_version != 1 {
        diags.push(Diagnostic::warning(
            "UNSUPPORTED_SCHEMA_VERSION",
            Some("schema_version".into()),
            format!(
                "PatchSpec schema_version is {}; this engine targets version 1.",
                patch.schema_version
            ),
        ));
    }

    if let Some(name) = &patch.project_name
        && !name.trim().is_empty()
    {
        project.name = name.clone();
        report.project_name = name.clone();
    }

    let resolved_root = media_root
        .map(Path::to_path_buf)
        .or_else(|| {
            patch
                .media_root
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            manifest
                .filter(|m| !m.media_root.trim().is_empty())
                .map(|m| PathBuf::from(&m.media_root))
        })
        .unwrap_or_else(|| PathBuf::from("."));

    // Build a unified manifest combining existing project MediaAssets + caller manifest + on-demand probed files
    let (mut unified_manifest, existing_path_to_id) =
        build_unified_manifest(project, manifest, &resolved_root);

    // On-demand probe any newly referenced media paths not yet present in unified_manifest
    if let Some(p) = prober {
        let mut needed_paths = BTreeSet::new();
        collect_patch_media_refs(patch, &mut needed_paths);
        for req_path in needed_paths {
            if unified_manifest.find_asset(&req_path).is_some() {
                continue;
            }
            let candidate = resolve_path(&resolved_root, &req_path);
            if candidate.is_file() {
                match p.probe(&candidate, &req_path) {
                    Ok(entry) => unified_manifest.assets.push(entry),
                    Err(e) => diags.push(Diagnostic::warning(
                        "ON_DEMAND_PROBE_FAILED",
                        None,
                        format!("Could not probe newly referenced media '{req_path}': {e}"),
                    )),
                }
            }
        }
    }

    let existing_asset_count_before = project.media_assets.len();
    let mut known_asset_paths: HashMap<String, String> = existing_path_to_id;
    let mut existing_seq_ids: BTreeSet<String> =
        project.sequences.iter().map(|s| s.id.clone()).collect();

    // 1. Compile and append `add_multicams`, `add_compounds`, and `append_sequences`
    if !patch.add_multicams.is_empty()
        || !patch.add_compounds.is_empty()
        || !patch.append_sequences.is_empty()
    {
        let sub_spec = DraftSpec {
            schema_version: 1,
            project_name: Some(project.name.clone()),
            media_root: Some(resolved_root.to_string_lossy().into_owned()),
            bins: BinConfig::Mode(BinMode::None),
            include_unused_media: false,
            media_annotations: Vec::new(),
            multicams: patch.add_multicams.clone(),
            compounds: patch.add_compounds.clone(),
            sequences: patch.append_sequences.clone(),
        };
        let compiled = crate::compile::compile_draft_with_context(
            &sub_spec,
            &unified_manifest,
            &resolved_root,
            CompileOptions {
                clamp: options.clamp,
                strict: options.strict,
                ..Default::default()
            },
            Some(&project.name),
            &project.sequences,
            &[],
            &BTreeMap::new(),
        )?;
        // Filter out benign NO_SEQUENCES warning when only adding multicams/compounds
        for d in compiled.report.diagnostics {
            if d.code == "NO_SEQUENCES" && patch.append_sequences.is_empty() {
                continue;
            }
            diags.push(d);
        }

        let id_remap = merge_compiled_assets(
            project,
            &compiled.project.media_assets,
            &mut known_asset_paths,
        );

        let mut seq_id_remap: HashMap<String, String> = HashMap::new();
        for mut seq in compiled.project.sequences {
            remap_sequence_asset_ids(&mut seq, &id_remap);
            if !seq_id_remap.is_empty() {
                remap_sequence_asset_ids(&mut seq, &seq_id_remap);
            }
            if existing_seq_ids.contains(&seq.id) {
                let old_id = seq.id.clone();
                let new_id = next_unique_id(&seq.id, &existing_seq_ids);
                seq_id_remap.insert(old_id, new_id.clone());
                seq.id = new_id;
            }
            existing_seq_ids.insert(seq.id.clone());
            match seq.kind {
                SequenceKind::MulticamClip => report.multicams_added += 1,
                SequenceKind::CompoundClip => report.compounds_added += 1,
                SequenceKind::Timeline => report.sequences_appended += 1,
            }
            project.sequences.push(seq);
        }
    }

    // 2. Apply non-destructive `sequence_patches` onto existing sequences
    for (p_idx, sp) in patch.sequence_patches.iter().enumerate() {
        let p_path = format!("sequence_patches[{p_idx}]");
        let target_idx = match resolve_target_sequence_index(project, sp.sequence.as_deref()) {
            Ok(i) => i,
            Err(msg) => {
                diags.push(Diagnostic::error(
                    "TARGET_SEQUENCE_NOT_FOUND",
                    Some(format!("{p_path}.sequence")),
                    msg,
                ));
                continue;
            }
        };

        report.sequences_patched += 1;

        // Snapshot target sequence metadata & existing clip anchors without touching clips
        let (seq_fps, seq_w, seq_h, seq_start_tc_frame, seq_buses, existing_anchors) = {
            let seq = &project.sequences[target_idx];
            (
                seq.frame_rate,
                seq.width,
                seq.height,
                seq.start_tc_frame,
                seq.audio_buses.clone(),
                build_existing_sequence_anchors(seq),
            )
        };

        if let Some(new_name) = &sp.rename
            && !new_name.trim().is_empty()
        {
            project.sequences[target_idx].name = new_name.clone();
        }

        // 2a. Append markers
        for (m_idx, m_spec) in sp.add_markers.iter().enumerate() {
            let m_path = format!("{p_path}.add_markers[{m_idx}]");
            match m_spec
                .at
                .resolve(seq_fps, seq_start_tc_frame, &existing_anchors)
            {
                Ok(frame) => {
                    let dur = match &m_spec.duration {
                        Some(tv) => match tv.to_relative_frames(seq_fps) {
                            Ok(f) => f.max(0),
                            Err(e) => {
                                diags.push(Diagnostic::error(
                                    "INVALID_TIME",
                                    Some(format!("{m_path}.duration")),
                                    e,
                                ));
                                0
                            }
                        },
                        None => 0,
                    };
                    project.sequences[target_idx].markers.push(Marker {
                        frame: frame.max(0),
                        duration_frames: dur,
                        name: m_spec.name.clone(),
                        comment: m_spec.comment.clone().unwrap_or_default(),
                        color: m_spec.color.clone().unwrap_or_else(|| "blue".into()),
                        scope: MarkerScope::Sequence,
                        ..Default::default()
                    });
                    report.markers_added += 1;
                }
                Err(e) => diags.push(Diagnostic::error(
                    "INVALID_ANCHOR",
                    Some(format!("{m_path}.at")),
                    e,
                )),
            }
        }

        // 2b. Add video and/or audio tracks via compile_draft on a helper SequenceSpec so all
        //     titles, B-roll transforms, speeds, audio channels, fades, and buses work identically!
        if !sp.add_video_tracks.is_empty() || !sp.add_audio_tracks.is_empty() {
            let v_zero_based = project.sequences[target_idx]
                .video_tracks
                .iter()
                .any(|t| t.index == 0);
            let mut next_v_idx = project.sequences[target_idx]
                .video_tracks
                .iter()
                .map(|t| if v_zero_based { t.index + 1 } else { t.index })
                .max()
                .unwrap_or(0)
                + 1;
            let a_zero_based = project.sequences[target_idx]
                .audio_tracks
                .iter()
                .any(|t| t.index == 0);
            let mut next_a_idx = project.sequences[target_idx]
                .audio_tracks
                .iter()
                .map(|t| if a_zero_based { t.index + 1 } else { t.index })
                .max()
                .unwrap_or(0)
                + 1;

            let mut claimed_v_indices: BTreeSet<usize> = sp
                .add_video_tracks
                .iter()
                .filter_map(|vt| vt.index)
                .collect();
            let mut claimed_a_indices: BTreeSet<usize> = sp
                .add_audio_tracks
                .iter()
                .filter_map(|at| at.index)
                .chain(
                    sp.add_video_tracks
                        .iter()
                        .flat_map(|vt| vt.clips.iter())
                        .filter_map(|c| c.audio_track),
                )
                .collect();

            let mut resolved_v_tracks = Vec::with_capacity(sp.add_video_tracks.len());
            for (vt_i, vt) in sp.add_video_tracks.iter().enumerate() {
                let mut cloned = vt.clone();
                if cloned.index.is_none() {
                    while claimed_v_indices.contains(&next_v_idx) {
                        next_v_idx += 1;
                    }
                    claimed_v_indices.insert(next_v_idx);
                    cloned.index = Some(next_v_idx);
                    next_v_idx += 1;
                }
                let mut auto_audio_track_idx: Option<usize> = None;
                for (c_i, clip) in cloned.clips.iter_mut().enumerate() {
                    if clip.audio && clip.audio_track.is_none() {
                        let a_idx = *auto_audio_track_idx.get_or_insert_with(|| {
                            while claimed_a_indices.contains(&next_a_idx) {
                                next_a_idx += 1;
                            }
                            let idx = next_a_idx;
                            claimed_a_indices.insert(idx);
                            next_a_idx += 1;
                            idx
                        });
                        clip.audio_track = Some(a_idx);
                    }
                    rewrite_anchor_opt(
                        &mut clip.at,
                        seq_fps,
                        seq_start_tc_frame,
                        &existing_anchors,
                        &format!("{p_path}.add_video_tracks[{vt_i}].clips[{c_i}].at"),
                        &mut diags,
                    );
                    rewrite_anchor_opt(
                        &mut clip.end,
                        seq_fps,
                        seq_start_tc_frame,
                        &existing_anchors,
                        &format!("{p_path}.add_video_tracks[{vt_i}].clips[{c_i}].end"),
                        &mut diags,
                    );
                }
                for (m_i, mk) in cloned.markers.iter_mut().enumerate() {
                    rewrite_anchor(
                        &mut mk.at,
                        seq_fps,
                        seq_start_tc_frame,
                        &existing_anchors,
                        &format!("{p_path}.add_video_tracks[{vt_i}].markers[{m_i}].at"),
                        &mut diags,
                    );
                }
                resolved_v_tracks.push(cloned);
            }

            let mut resolved_a_tracks = Vec::with_capacity(sp.add_audio_tracks.len());
            for (at_i, at) in sp.add_audio_tracks.iter().enumerate() {
                let mut cloned = at.clone();
                if cloned.index.is_none() {
                    while claimed_a_indices.contains(&next_a_idx) {
                        next_a_idx += 1;
                    }
                    claimed_a_indices.insert(next_a_idx);
                    cloned.index = Some(next_a_idx);
                    next_a_idx += 1;
                }
                for (c_i, clip) in cloned.clips.iter_mut().enumerate() {
                    rewrite_anchor_opt(
                        &mut clip.at,
                        seq_fps,
                        seq_start_tc_frame,
                        &existing_anchors,
                        &format!("{p_path}.add_audio_tracks[{at_i}].clips[{c_i}].at"),
                        &mut diags,
                    );
                    rewrite_anchor_opt(
                        &mut clip.end,
                        seq_fps,
                        seq_start_tc_frame,
                        &existing_anchors,
                        &format!("{p_path}.add_audio_tracks[{at_i}].clips[{c_i}].end"),
                        &mut diags,
                    );
                }
                for (m_i, mk) in cloned.markers.iter_mut().enumerate() {
                    rewrite_anchor(
                        &mut mk.at,
                        seq_fps,
                        seq_start_tc_frame,
                        &existing_anchors,
                        &format!("{p_path}.add_audio_tracks[{at_i}].markers[{m_i}].at"),
                        &mut diags,
                    );
                }
                resolved_a_tracks.push(cloned);
            }

            let bus_specs: Vec<AudioBusSpec> = seq_buses
                .iter()
                .map(|b| AudioBusSpec {
                    id: b.id.clone(),
                    name: b.name.clone(),
                    channels: b.channels,
                    is_main: b.is_main,
                    parent: b.parent_bus_id.clone(),
                })
                .collect();

            let helper_seq = SequenceSpec {
                id: Some(format!("patch-seq-{p_idx}")),
                name: format!("Patch_{p_idx}"),
                fps: FpsSpec::Rational {
                    num: seq_fps.num,
                    den: seq_fps.den,
                },
                resolution: ResolutionSpec::Dimensions {
                    width: seq_w.max(1),
                    height: seq_h.max(1),
                },
                start_tc: frames_to_timecode(seq_start_tc_frame, seq_fps),
                default_still_duration: 5.0,
                audio_buses: bus_specs,
                spine: Vec::new(),
                video_tracks: resolved_v_tracks,
                audio_tracks: resolved_a_tracks,
                subtitles: Vec::new(),
                markers: Vec::new(),
            };

            let sub_spec = DraftSpec {
                schema_version: 1,
                project_name: Some(project.name.clone()),
                media_root: Some(resolved_root.to_string_lossy().into_owned()),
                bins: BinConfig::Mode(BinMode::None),
                include_unused_media: false,
                media_annotations: Vec::new(),
                multicams: Vec::new(),
                compounds: Vec::new(),
                sequences: vec![helper_seq],
            };

            let compiled = crate::compile::compile_draft_with_context(
                &sub_spec,
                &unified_manifest,
                &resolved_root,
                CompileOptions {
                    clamp: options.clamp,
                    strict: options.strict,
                    ..Default::default()
                },
                Some(&project.name),
                &project.sequences,
                &project.sequences[target_idx].audio_tracks,
                &existing_anchors,
            )?;
            diags.extend(compiled.report.diagnostics);

            let id_remap = merge_compiled_assets(
                project,
                &compiled.project.media_assets,
                &mut known_asset_paths,
            );

            if let Some(mut patch_seq) = compiled.project.sequences.into_iter().next() {
                remap_sequence_asset_ids(&mut patch_seq, &id_remap);

                let target_seq = &mut project.sequences[target_idx];
                let mut existing_clip_ids: BTreeSet<String> = target_seq
                    .video_tracks
                    .iter()
                    .chain(target_seq.audio_tracks.iter())
                    .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
                    .collect();
                let mut existing_link_ids: BTreeSet<String> = target_seq
                    .video_tracks
                    .iter()
                    .chain(target_seq.audio_tracks.iter())
                    .flat_map(|t| t.clips.iter().filter_map(|c| c.link_group_id.clone()))
                    .collect();
                let mut link_remap: BTreeMap<String, String> = BTreeMap::new();
                for tr in patch_seq
                    .video_tracks
                    .iter()
                    .chain(patch_seq.audio_tracks.iter())
                {
                    for c in &tr.clips {
                        if let Some(lg) = &c.link_group_id
                            && !link_remap.contains_key(lg)
                            && existing_link_ids.contains(lg)
                        {
                            let fresh = next_unique_id(lg, &existing_link_ids);
                            existing_link_ids.insert(fresh.clone());
                            link_remap.insert(lg.clone(), fresh);
                        }
                    }
                }

                for mut vt in patch_seq.video_tracks {
                    for c in &mut vt.clips {
                        if existing_clip_ids.contains(&c.id) {
                            c.id = next_unique_id(&c.id, &existing_clip_ids);
                        }
                        existing_clip_ids.insert(c.id.clone());
                        if let Some(lg) = &mut c.link_group_id
                            && let Some(remapped) = link_remap.get(lg.as_str())
                        {
                            *lg = remapped.clone();
                        }
                    }
                    report.video_clips_added += vt.clips.len();
                    merge_track_into(
                        &mut target_seq.video_tracks,
                        vt,
                        &format!("{p_path}.add_video_tracks"),
                        &mut diags,
                    );
                }

                for mut at in patch_seq.audio_tracks {
                    for c in &mut at.clips {
                        if existing_clip_ids.contains(&c.id) {
                            c.id = next_unique_id(&c.id, &existing_clip_ids);
                        }
                        existing_clip_ids.insert(c.id.clone());
                        if let Some(lg) = &mut c.link_group_id
                            && let Some(remapped) = link_remap.get(lg.as_str())
                        {
                            *lg = remapped.clone();
                        }
                    }
                    report.audio_clips_added += at.clips.len();
                    merge_track_into(
                        &mut target_seq.audio_tracks,
                        at,
                        &format!("{p_path}.add_audio_tracks"),
                        &mut diags,
                    );
                }
            }
        }

        // 2c. Add new subtitle tracks
        for (st_i, pst) in sp.add_subtitles.iter().enumerate() {
            let st_path = format!("{p_path}.add_subtitles[{st_i}]");
            let mut cues: Vec<SubtitleCue> = Vec::new();
            let mut cue_num = 1usize;

            let mut inferred_lang = pst.track.language.clone();
            if let Some(tr_rel) = &pst.from_transcript {
                let offset_frames = match &pst.offset {
                    Some(anc) => match anc.resolve(seq_fps, seq_start_tc_frame, &existing_anchors) {
                        Ok(f) => f,
                        Err(e) => {
                            diags.push(Diagnostic::error(
                                "INVALID_ANCHOR",
                                Some(format!("{st_path}.offset")),
                                e,
                            ));
                            0
                        }
                    },
                    None => 0,
                };
                let tr_path = resolve_path(&resolved_root, tr_rel);
                match load_transcript_file(&tr_path) {
                    Ok(tr) => {
                        if inferred_lang.is_none() {
                            inferred_lang = tr.language.clone();
                        }
                        for seg in tr.segments {
                            if !seg.start_sec.is_finite() || !seg.end_sec.is_finite() {
                                continue;
                            }
                            let sf_off = (seg.start_sec * seq_fps.as_f64())
                                .round()
                                .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                                as i64;
                            let ef_off = (seg.end_sec * seq_fps.as_f64())
                                .round()
                                .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                                as i64;
                            let raw_sf = offset_frames.saturating_add(sf_off);
                            let raw_ef = offset_frames.saturating_add(ef_off);
                            if raw_ef <= 0 {
                                continue;
                            }
                            let sf = raw_sf.max(0);
                            let ef = raw_ef.max(sf.saturating_add(1));
                            if !seg.text.trim().is_empty() {
                                let wrapped = crate::transcript::wrap_text(
                                    &seg.text,
                                    pst.track.max_chars_per_line,
                                    pst.track.max_lines,
                                );
                                cues.push(SubtitleCue {
                                    id: format!("sub-p{p_idx}-{st_i}-{cue_num:04}"),
                                    start_frame: sf,
                                    end_frame: ef,
                                    text: wrapped,
                                    enabled: true,
                                    style_override: None,
                                });
                                cue_num += 1;
                            }
                        }
                    }
                    Err(e) => diags.push(Diagnostic::error(
                        "TRANSCRIPT_LOAD_FAILED",
                        Some(format!("{st_path}.from_transcript")),
                        e.to_string(),
                    )),
                }
            }

            for (c_i, cs) in pst.track.cues.iter().enumerate() {
                if let Some(cue) = resolve_subtitle_cue(
                    cs,
                    format!("sub-p{p_idx}-{st_i}-{cue_num:04}"),
                    seq_fps,
                    seq_start_tc_frame,
                    &existing_anchors,
                    &format!("{st_path}.cues[{c_i}]"),
                    &mut diags,
                ) {
                    cues.push(cue);
                    cue_num += 1;
                }
            }

            cues.sort_by_key(|c| (c.start_frame, c.end_frame));
            for i in 1..cues.len() {
                if cues[i].start_frame < cues[i - 1].end_frame {
                    cues[i - 1].end_frame = cues[i].start_frame;
                }
            }
            cues.retain(|c| c.end_frame > c.start_frame);
            let target_seq = &mut project.sequences[target_idx];
            let next_st_idx = target_seq
                .subtitle_tracks
                .iter()
                .map(|t| t.index)
                .max()
                .unwrap_or(0)
                + 1;
            report.subtitle_cues_modified += cues.len();
            target_seq.subtitle_tracks.push(SubtitleTrack {
                index: next_st_idx,
                name: pst
                    .track
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Subtitle {next_st_idx}")),
                language: inferred_lang,
                enabled: pst.track.enabled,
                locked: false,
                style: pst.track.style.clone(),
                cues,
            });
            report.subtitle_tracks_added += 1;
        }

        // 2d. Re-time / edit / append cues on existing subtitle tracks
        for (rt_i, rt) in sp.retime_subtitles.iter().enumerate() {
            let rt_path = format!("{p_path}.retime_subtitles[{rt_i}]");
            let offset_frames = match &rt.offset {
                Some(tv) => match tv.to_relative_frames(seq_fps) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error(
                            "INVALID_TIME",
                            Some(format!("{rt_path}.offset")),
                            e,
                        ));
                        0
                    }
                },
                None => 0,
            };
            let scale = rt.scale.unwrap_or(1.0);
            if !scale.is_finite() || scale <= 0.0 {
                diags.push(Diagnostic::error(
                    "INVALID_SCALE",
                    Some(format!("{rt_path}.scale")),
                    format!("Subtitle retime scale must be positive and finite (got {scale})"),
                ));
                continue;
            }
            let win_from = rt
                .from
                .as_ref()
                .and_then(|a| match a.resolve(seq_fps, seq_start_tc_frame, &existing_anchors) {
                    Ok(f) => Some(f),
                    Err(e) => {
                        diags.push(Diagnostic::error(
                            "INVALID_ANCHOR",
                            Some(format!("{rt_path}.from")),
                            e,
                        ));
                        None
                    }
                });
            let win_to = rt
                .to
                .as_ref()
                .and_then(|a| match a.resolve(seq_fps, seq_start_tc_frame, &existing_anchors) {
                    Ok(f) => Some(f),
                    Err(e) => {
                        diags.push(Diagnostic::error(
                            "INVALID_ANCHOR",
                            Some(format!("{rt_path}.to")),
                            e,
                        ));
                        None
                    }
                });

            let target_seq = &mut project.sequences[target_idx];
            let matching_track_indices: Vec<usize> = target_seq
                .subtitle_tracks
                .iter()
                .enumerate()
                .filter(|(pos, st)| match &rt.track {
                    None => true,
                    Some(q) => {
                        let q_trim = q.trim();
                        st.name.eq_ignore_ascii_case(q_trim)
                            || st.index.to_string() == q_trim
                            || (pos + 1).to_string() == q_trim
                    }
                })
                .map(|(pos, _)| pos)
                .collect();

            if matching_track_indices.is_empty() {
                diags.push(Diagnostic::error(
                    "SUBTITLE_TRACK_NOT_FOUND",
                    Some(format!("{rt_path}.track")),
                    format!(
                        "No subtitle track matched '{}' on sequence '{}'",
                        rt.track.as_deref().unwrap_or("(all)"),
                        target_seq.name
                    ),
                ));
                continue;
            }

            for st_pos in matching_track_indices {
                let st = &mut target_seq.subtitle_tracks[st_pos];

                // Apply shift / scale across matching cues
                let mut delete_indices: BTreeSet<usize> = BTreeSet::new();
                if offset_frames != 0 || (scale - 1.0).abs() > 1e-6 {
                    for (ci, cue) in st.cues.iter_mut().enumerate() {
                        if let Some(f) = win_from
                            && cue.start_frame < f
                        {
                            continue;
                        }
                        if let Some(t) = win_to
                            && cue.start_frame > t
                        {
                            continue;
                        }
                        let clamped_scale = scale.clamp(0.01, 1000.0);
                        let scaled_start = (cue.start_frame as f64 * clamped_scale)
                            .round()
                            .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                            as i64;
                        let scaled_end = (cue.end_frame as f64 * clamped_scale)
                            .round()
                            .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                            as i64;
                        let raw_start = scaled_start.saturating_add(offset_frames);
                        let raw_end = scaled_end.saturating_add(offset_frames);
                        if raw_end <= 0 {
                            delete_indices.insert(ci);
                            report.subtitle_cues_modified += 1;
                            continue;
                        }
                        let new_start = raw_start.max(0);
                        let new_end = raw_end.max(new_start.saturating_add(1));
                        cue.start_frame = new_start;
                        cue.end_frame = new_end;
                        report.subtitle_cues_modified += 1;
                    }
                }

                // Apply targeted cue updates / deletions
                for (u_i, upd) in rt.update_cues.iter().enumerate() {
                    let u_path = format!("{rt_path}.update_cues[{u_i}]");
                    let cue_idx = if let Some(cid) = &upd.id {
                        st.cues.iter().position(|c| &c.id == cid)
                    } else if let Some(idx) = upd.index {
                        (idx < st.cues.len()).then_some(idx)
                    } else {
                        None
                    };
                    let Some(ci) = cue_idx else {
                        diags.push(Diagnostic::warning(
                            "SUBTITLE_CUE_NOT_FOUND",
                            Some(u_path),
                            "Subtitle cue update matched no cue on target track",
                        ));
                        continue;
                    };
                    if upd.delete {
                        delete_indices.insert(ci);
                        report.subtitle_cues_modified += 1;
                        continue;
                    }
                    let cue = &mut st.cues[ci];
                    if let Some(txt) = &upd.text {
                        cue.text = txt.clone();
                    }
                    if let Some(en) = upd.enabled {
                        cue.enabled = en;
                    }
                    if let Some(at) = &upd.at {
                        match at.resolve(seq_fps, seq_start_tc_frame, &existing_anchors) {
                            Ok(sf) => {
                                let old_dur = cue.duration_frames().max(1);
                                cue.start_frame = sf.max(0);
                                if upd.end.is_none() && upd.duration.is_none() {
                                    cue.end_frame = cue.start_frame + old_dur;
                                }
                                delete_indices.remove(&ci);
                            }
                            Err(e) => diags.push(Diagnostic::error(
                                "INVALID_ANCHOR",
                                Some(format!("{u_path}.at")),
                                e,
                            )),
                        }
                    }
                    if let Some(end) = &upd.end {
                        match end.resolve(seq_fps, seq_start_tc_frame, &existing_anchors) {
                            Ok(ef) if ef > cue.start_frame => {
                                cue.end_frame = ef;
                                delete_indices.remove(&ci);
                            }
                            Ok(_) => diags.push(Diagnostic::error(
                                "INVALID_SUBTITLE_RANGE",
                                Some(format!("{u_path}.end")),
                                "Subtitle cue end must be greater than start",
                            )),
                            Err(e) => diags.push(Diagnostic::error(
                                "INVALID_ANCHOR",
                                Some(format!("{u_path}.end")),
                                e,
                            )),
                        }
                    } else if let Some(dur) = &upd.duration {
                        match dur.to_relative_frames(seq_fps) {
                            Ok(d) if d > 0 => {
                                cue.end_frame = cue.start_frame + d;
                                delete_indices.remove(&ci);
                            }
                            Ok(_) => diags.push(Diagnostic::error(
                                "INVALID_SUBTITLE_RANGE",
                                Some(format!("{u_path}.duration")),
                                "Subtitle cue duration must be > 0",
                            )),
                            Err(e) => diags.push(Diagnostic::error(
                                "INVALID_TIME",
                                Some(format!("{u_path}.duration")),
                                e,
                            )),
                        }
                    }
                    report.subtitle_cues_modified += 1;
                }
                if !delete_indices.is_empty() {
                    let mut idx = 0usize;
                    st.cues.retain(|_| {
                        let keep = !delete_indices.contains(&idx);
                        idx += 1;
                        keep
                    });
                }

                // Append new cues onto the existing subtitle track without colliding with existing cue IDs
                let mut used_ids: std::collections::HashSet<String> =
                    st.cues.iter().map(|c| c.id.clone()).collect();
                let mut next_num = st.cues.len() + 1;
                for (ac_i, cs) in rt.add_cues.iter().enumerate() {
                    let cue_id = loop {
                        let candidate = format!("sub-p{p_idx}-rt{rt_i}-{next_num:04}");
                        next_num += 1;
                        if used_ids.insert(candidate.clone()) {
                            break candidate;
                        }
                    };
                    if let Some(cue) = resolve_subtitle_cue(
                        cs,
                        cue_id,
                        seq_fps,
                        seq_start_tc_frame,
                        &existing_anchors,
                        &format!("{rt_path}.add_cues[{ac_i}]"),
                        &mut diags,
                    ) {
                        st.cues.push(cue);
                        report.subtitle_cues_modified += 1;
                    }
                }
                st.cues.sort_by_key(|c| (c.start_frame, c.end_frame));
            }
        }

        // Refresh sequence duration after all non-destructive edits
        let target_seq = &mut project.sequences[target_idx];
        target_seq.duration_frames = target_seq.computed_duration_frames();
    }

    report.assets_added = project
        .media_assets
        .len()
        .saturating_sub(existing_asset_count_before);
    report.error_count = diags
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .count();
    report.warning_count = diags
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .count();
    report.diagnostics = diags;

    Ok(report)
}

fn resolve_target_sequence_index(project: &Project, selector: Option<&str>) -> Result<usize, String> {
    if let Some(q) = selector {
        let trimmed = q.trim();
        if let Some(idx) = project
            .sequences
            .iter()
            .position(|s| s.id == trimmed || s.name.eq_ignore_ascii_case(trimmed))
        {
            return Ok(idx);
        }
        let avail: Vec<&str> = project.sequences.iter().map(|s| s.name.as_str()).collect();
        return Err(format!(
            "Target sequence '{trimmed}' not found (available: {})",
            if avail.is_empty() {
                "(none)".to_string()
            } else {
                avail.join(", ")
            }
        ));
    }

    let timelines: Vec<usize> = project
        .sequences
        .iter()
        .enumerate()
        .filter(|(_, s)| s.kind == SequenceKind::Timeline)
        .map(|(i, _)| i)
        .collect();
    if timelines.len() == 1 {
        return Ok(timelines[0]);
    }
    if project.sequences.len() == 1 {
        return Ok(0);
    }
    let avail: Vec<&str> = project.sequences.iter().map(|s| s.name.as_str()).collect();
    Err(format!(
        "Patch omits 'sequence' and project has {} sequences; specify 'sequence' explicitly (available: {})",
        project.sequences.len(),
        avail.join(", ")
    ))
}

fn build_existing_sequence_anchors(seq: &Sequence) -> BTreeMap<String, ResolvedSpan> {
    let mut anchors = BTreeMap::new();
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
        for clip in &tr.clips {
            if !clip.id.is_empty() {
                anchors.entry(clip.id.clone()).or_insert(ResolvedSpan {
                    start_frame: clip.start_frame,
                    end_frame: clip.end_frame,
                });
            }
            if !clip.name.is_empty() {
                *name_counts.entry(clip.name.clone()).or_insert(0) += 1;
            }
        }
    }
    // Also allow referencing unique clip names as symbolic anchors
    for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
        for clip in &tr.clips {
            if !clip.name.is_empty() && name_counts.get(&clip.name) == Some(&1) {
                anchors.entry(clip.name.clone()).or_insert(ResolvedSpan {
                    start_frame: clip.start_frame,
                    end_frame: clip.end_frame,
                });
            }
        }
    }
    anchors
}

fn anchor_references_existing(anchor: &Anchor, existing_anchors: &BTreeMap<String, ResolvedSpan>) -> bool {
    match anchor {
        Anchor::Ref(AnchorRef { target, .. }) => existing_anchors.contains_key(target),
        Anchor::Time(TimeValue::String(s)) => {
            let trimmed = s.trim();
            if trimmed.starts_with('@') {
                let (target, _, _) = crate::time::split_at_shorthand(trimmed, existing_anchors);
                existing_anchors.contains_key(target)
            } else {
                false
            }
        }
        _ => false,
    }
}

fn rewrite_anchor(
    anchor: &mut Anchor,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    existing_anchors: &BTreeMap<String, ResolvedSpan>,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if anchor_references_existing(anchor, existing_anchors) {
        match anchor.resolve(seq_fps, seq_start_tc_frame, existing_anchors) {
            Ok(frame) => {
                *anchor = Anchor::Time(TimeValue::Explicit(ExplicitTime::Frames(frame.max(0))));
            }
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_ANCHOR",
                Some(diag_path.to_string()),
                e,
            )),
        }
    }
}

fn rewrite_anchor_opt(
    anchor: &mut Option<Anchor>,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    existing_anchors: &BTreeMap<String, ResolvedSpan>,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if let Some(a) = anchor {
        rewrite_anchor(a, seq_fps, seq_start_tc_frame, existing_anchors, diag_path, diags);
    }
}

fn resolve_subtitle_cue(
    cs: &SubtitleCueSpec,
    id: String,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    anchors: &BTreeMap<String, ResolvedSpan>,
    c_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<SubtitleCue> {
    let start_f = match cs.at.resolve(seq_fps, seq_start_tc_frame, anchors) {
        Ok(f) => f.max(0),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_ANCHOR",
                Some(format!("{c_path}.at")),
                e,
            ));
            return None;
        }
    };
    let end_f = if let Some(end_anc) = &cs.end {
        match end_anc.resolve(seq_fps, seq_start_tc_frame, anchors) {
            Ok(f) => f,
            Err(e) => {
                diags.push(Diagnostic::error(
                    "INVALID_ANCHOR",
                    Some(format!("{c_path}.end")),
                    e,
                ));
                return None;
            }
        }
    } else if let Some(dur_tv) = &cs.duration {
        match dur_tv.to_relative_frames(seq_fps) {
            Ok(d) => start_f + d,
            Err(e) => {
                diags.push(Diagnostic::error(
                    "INVALID_TIME",
                    Some(format!("{c_path}.duration")),
                    e,
                ));
                return None;
            }
        }
    } else {
        start_f + (3.0 * seq_fps.as_f64()).round() as i64
    };
    if end_f <= start_f {
        diags.push(Diagnostic::error(
            "INVALID_SUBTITLE_RANGE",
            Some(c_path.to_string()),
            "Subtitle cue end must be after start",
        ));
        return None;
    }
    Some(SubtitleCue {
        id,
        start_frame: start_f,
        end_frame: end_f,
        text: cs.text.clone(),
        enabled: cs.enabled,
        style_override: None,
    })
}

fn merge_track_into(
    target_tracks: &mut Vec<Track>,
    mut incoming: Track,
    diag_prefix: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let zero_based = target_tracks.iter().any(|t| t.index == 0);
    let existing_pos = target_tracks.iter().position(|t| {
        let eff = if zero_based { t.index + 1 } else { t.index };
        eff == incoming.index
    });

    if let Some(pos) = existing_pos {
        let dest = &mut target_tracks[pos];
        for new_clip in incoming.clips {
            for old_clip in &dest.clips {
                if new_clip.start_frame < old_clip.end_frame
                    && old_clip.start_frame < new_clip.end_frame
                {
                    diags.push(Diagnostic::warning(
                        "PATCH_CLIP_OVERLAP",
                        Some(diag_prefix.to_string()),
                        format!(
                            "Patched clip '{}' ({}..{}) overlaps existing clip '{}' ({}..{}) on track '{}'",
                            new_clip.name,
                            new_clip.start_frame,
                            new_clip.end_frame,
                            old_clip.name,
                            old_clip.start_frame,
                            old_clip.end_frame,
                            dest.name
                        ),
                    ));
                }
            }
            dest.clips.push(new_clip);
        }
        dest.clips.sort_by_key(|c| c.start_frame);
        dest.transitions.extend(incoming.transitions);
        dest.markers.extend(incoming.markers);
    } else {
        if zero_based && incoming.index > 0 {
            incoming.index -= 1;
        }
        target_tracks.push(incoming);
        target_tracks.sort_by_key(|t| t.index);
    }
}

fn build_unified_manifest(
    project: &Project,
    caller_manifest: Option<&MediaManifest>,
    media_root: &Path,
) -> (MediaManifest, HashMap<String, String>) {
    let mut assets: Vec<AssetEntry> = Vec::new();
    let mut asset_idx_by_abs: HashMap<String, usize> = HashMap::new();
    let mut existing_path_to_id: HashMap<String, String> = HashMap::new();

    for a in &project.media_assets {
        let norm_abs = a.path.replace('\\', "/");
        if !norm_abs.is_empty() {
            let key = norm_abs.to_ascii_lowercase();
            existing_path_to_id.insert(key.clone(), a.id.clone());
            asset_idx_by_abs.entry(key).or_insert(assets.len());
        }
        let rel_path = Path::new(&a.path)
            .strip_prefix(media_root)
            .ok()
            .map(|p| normalize_rel_path(&p.to_string_lossy()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if !a.path.is_empty() {
                    a.path.replace('\\', "/")
                } else {
                    a.name.clone()
                }
            });
        let fps_val = a.frame_rate.as_f64();
        let dur_sec = if a.media_kind == MediaKind::Image || fps_val <= 0.0 {
            0.0
        } else {
            ((a.duration_frames as f64 / fps_val) * 1000.0).round() / 1000.0
        };
        assets.push(AssetEntry {
            path: rel_path,
            absolute_path: (!a.path.is_empty()).then(|| a.path.clone()),
            kind: a.media_kind,
            duration_sec: dur_sec,
            duration_frames: a.duration_frames,
            fps: (a.media_kind != MediaKind::Image && fps_val > 0.0)
                .then(|| a.frame_rate.to_string()),
            width: a.width,
            height: a.height,
            pixel_aspect_ratio: a.pixel_aspect_ratio,
            rotation_deg: a.rotation_deg,
            start_tc: (!a.source_tc_string.is_empty()).then(|| a.source_tc_string.clone()),
            start_tc_frame: a.source_tc_frame,
            has_embedded_tc: a.source_tc_frame > 0,
            audio_channels: a.audio_channels,
            audio_sample_rate: a.audio_sample_rate,
            video_codec: a.video_codec.clone(),
            audio_codec: a.audio_codec.clone(),
            color_space: a.color_space.clone(),
            is_vfr: false,
            transcript: None,
            metadata: a.metadata.clone(),
        });
    }

    if let Some(mf) = caller_manifest {
        for entry in &mf.assets {
            let abs = entry
                .resolved_absolute_path(media_root)
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase();
            if let Some(&idx) = asset_idx_by_abs.get(&abs) {
                if assets[idx].transcript.is_none() && entry.transcript.is_some() {
                    assets[idx].transcript = entry.transcript.clone();
                }
            } else {
                asset_idx_by_abs.insert(abs, assets.len());
                assets.push(entry.clone());
            }
        }
    }

    (
        MediaManifest {
            schema_version: 1,
            media_root: media_root.to_string_lossy().into_owned(),
            assets,
            unpaired_transcripts: caller_manifest
                .map(|m| m.unpaired_transcripts.clone())
                .unwrap_or_default(),
            timecode_sync_groups: caller_manifest
                .map(|m| m.timecode_sync_groups.clone())
                .unwrap_or_default(),
            warnings: Vec::new(),
        },
        existing_path_to_id,
    )
}

fn merge_compiled_assets(
    project: &mut Project,
    compiled_assets: &[MediaAsset],
    known_path_to_id: &mut HashMap<String, String>,
) -> HashMap<String, String> {
    let mut existing_ids: BTreeSet<String> =
        project.media_assets.iter().map(|a| a.id.clone()).collect();
    let mut remap: HashMap<String, String> = HashMap::new();

    for asset in compiled_assets {
        let key = asset.path.replace('\\', "/").to_ascii_lowercase();
        if let Some(existing_id) = known_path_to_id.get(&key) {
            remap.insert(asset.id.clone(), existing_id.clone());
        } else {
            let mut cloned = asset.clone();
            if existing_ids.contains(&cloned.id) {
                cloned.id = next_unique_id(&cloned.id, &existing_ids);
            }
            existing_ids.insert(cloned.id.clone());
            known_path_to_id.insert(key, cloned.id.clone());
            remap.insert(asset.id.clone(), cloned.id.clone());
            project.media_assets.push(cloned);
        }
    }
    remap
}

fn remap_sequence_asset_ids(seq: &mut Sequence, remap: &HashMap<String, String>) {
    for tr in seq
        .video_tracks
        .iter_mut()
        .chain(seq.audio_tracks.iter_mut())
    {
        for clip in &mut tr.clips {
            if let Some(new_id) = remap.get(&clip.media_id) {
                clip.media_id = new_id.clone();
            }
        }
    }
}

fn next_unique_id(base: &str, used: &BTreeSet<String>) -> String {
    let mut n = 2usize;
    loop {
        let cand = format!("{base}-{n}");
        if !used.contains(&cand) {
            return cand;
        }
        n += 1;
    }
}

fn resolve_path(root: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { root.join(p) }
}

fn collect_patch_media_refs(patch: &PatchSpec, out: &mut BTreeSet<String>) {
    for mc in &patch.add_multicams {
        for ang in &mc.angles {
            if let Some(m) = &ang.media {
                out.insert(m.clone());
            }
            for c in &ang.clips {
                out.insert(c.media.clone());
            }
        }
    }
    for seq in patch.add_compounds.iter().chain(patch.append_sequences.iter()) {
        collect_seq_media_refs(seq, out);
    }
    for sp in &patch.sequence_patches {
        for vt in &sp.add_video_tracks {
            for c in &vt.clips {
                if let Some(m) = &c.media {
                    out.insert(m.clone());
                }
            }
        }
        for at in &sp.add_audio_tracks {
            for c in &at.clips {
                if let Some(m) = &c.media {
                    out.insert(m.clone());
                }
            }
        }
    }
}

fn collect_seq_media_refs(seq: &SequenceSpec, out: &mut BTreeSet<String>) {
    for item in &seq.spine {
        if let crate::spec::SpineItem::Clip(c) = item
            && let Some(m) = &c.media
        {
            out.insert(m.clone());
        }
    }
    for vt in &seq.video_tracks {
        for c in &vt.clips {
            if let Some(m) = &c.media {
                out.insert(m.clone());
            }
        }
    }
    for at in &seq.audio_tracks {
        for c in &at.clips {
            if let Some(m) = &c.media {
                out.insert(m.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{
        AlphaMode, AudioBus, Clip, ClipSourceKind, ColorCurvePoint, ColorCurves, DataLevels,
        LumetriData, MaskBlendMode, MaskGeometry, MaskLayer, Track, TrackKind,
    };

    fn graded_project_with_bus_and_subtitles() -> Project {
        let grade = LumetriData {
            order: 0,
            display_name: "Lumetri Color".into(),
            exposure: Some(0.75),
            contrast: Some(18.0),
            curves: Some(ColorCurves {
                luma: vec![
                    ColorCurvePoint { x: 0.0, y: 0.0 },
                    ColorCurvePoint { x: 0.5, y: 0.58 },
                    ColorCurvePoint { x: 1.0, y: 1.0 },
                ],
                ..Default::default()
            }),
            masks: vec![MaskLayer {
                name: "Face Window".into(),
                blend_mode: MaskBlendMode::Add,
                inverted: false,
                enabled: true,
                opacity: 100.0,
                feather: 0.02,
                expansion: 0.0,
                geometry: MaskGeometry::Ellipse {
                    center_x: 0.5,
                    center_y: 0.45,
                    radius_x: 0.2,
                    radius_y: 0.25,
                    rotation_deg: 0.0,
                },
                keyframes: Vec::new(),
            }],
            ..Default::default()
        };

        Project {
            name: "Graded Master".into(),
            media_assets: vec![MediaAsset {
                id: "asset-a001".into(),
                name: "A001.mov".into(),
                path: "/shoot/CamA/A001.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 1500,
                source_tc_frame: 90_000,
                source_tc_string: "01:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: Some("bt709".into()),
                video_codec: Some("apcn".into()),
                audio_codec: Some("Linear PCM".into()),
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
            sequences: vec![Sequence {
                id: "seq-main".into(),
                name: "Main_Edit".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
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
                        id: "clip-hero".into(),
                        name: "A001.mov".into(),
                        media_id: "asset-a001".into(),
                        media_path: "/shoot/CamA/A001.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 500,
                        source_in_frame: 0,
                        source_out_frame: 500,
                        source_fps: Rational::FPS_25,
                        lumetri_effects: vec![grade],
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 2,
                    output_bus_id: Some("bus-dx".into()),
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: Vec::new(),
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                subtitle_tracks: vec![SubtitleTrack {
                    index: 1,
                    name: "English".into(),
                    language: Some("en".into()),
                    enabled: true,
                    locked: false,
                    style: Default::default(),
                    cues: vec![
                        SubtitleCue {
                            id: "sub-0001".into(),
                            start_frame: 25,
                            end_frame: 75,
                            text: "Original line".into(),
                            enabled: true,
                            style_override: None,
                        },
                        SubtitleCue {
                            id: "sub-0002".into(),
                            start_frame: 100,
                            end_frame: 150,
                            text: "Delete me".into(),
                            enabled: true,
                            style_override: None,
                        },
                    ],
                }],
                audio_buses: vec![
                    AudioBus {
                        id: "bus-main".into(),
                        name: "Main".into(),
                        channels: 2,
                        is_main: true,
                        parent_bus_id: None,
                    },
                    AudioBus {
                        id: "bus-dx".into(),
                        name: "Dialogue".into(),
                        channels: 2,
                        is_main: false,
                        parent_bus_id: Some("bus-main".into()),
                    },
                    AudioBus {
                        id: "bus-mx".into(),
                        name: "Music".into(),
                        channels: 2,
                        is_main: false,
                        parent_bus_id: Some("bus-main".into()),
                    },
                ],
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn non_destructively_patches_markers_broll_subtitles_and_selects_while_preserving_grades_masks_and_buses() {
        let mut project = graded_project_with_bus_and_subtitles();
        let manifest = MediaManifest {
            schema_version: 1,
            media_root: "/shoot".into(),
            assets: vec![
                AssetEntry {
                    path: "BRoll/Detail.mov".into(),
                    absolute_path: Some("/shoot/BRoll/Detail.mov".into()),
                    kind: MediaKind::Video,
                    duration_sec: 15.0,
                    duration_frames: 375,
                    fps: Some("25".into()),
                    width: 1920,
                    height: 1080,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    start_tc: None,
                    start_tc_frame: 0,
                    has_embedded_tc: false,
                    audio_channels: 0,
                    audio_sample_rate: 0,
                    video_codec: Some("apcn".into()),
                    audio_codec: None,
                    color_space: Some("bt709".into()),
                    is_vfr: false,
                    transcript: None,
                    metadata: BTreeMap::new(),
                },
                AssetEntry {
                    path: "Music/Bed.wav".into(),
                    absolute_path: Some("/shoot/Music/Bed.wav".into()),
                    kind: MediaKind::Audio,
                    duration_sec: 30.0,
                    duration_frames: 750,
                    fps: None,
                    width: 0,
                    height: 0,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    start_tc: None,
                    start_tc_frame: 0,
                    has_embedded_tc: false,
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    video_codec: None,
                    audio_codec: Some("Linear PCM".into()),
                    color_space: None,
                    is_vfr: false,
                    transcript: None,
                    metadata: BTreeMap::new(),
                },
            ],
            unpaired_transcripts: Vec::new(),
            timecode_sync_groups: Vec::new(),
            warnings: Vec::new(),
        };

        let patch_json = r#"{
            "schema_version": 1,
            "sequence_patches": [
                {
                    "sequence": "Main_Edit",
                    "add_markers": [
                        { "at": "@clip-hero+2.0", "name": "B-roll Beat", "color": "green" }
                    ],
                    "add_video_tracks": [
                        {
                            "name": "B-Roll",
                            "clips": [
                                { "media": "BRoll/Detail.mov", "in": 1.0, "out": 5.0, "at": "@clip-hero+2.0" }
                            ]
                        }
                    ],
                    "add_audio_tracks": [
                        {
                            "name": "Music",
                            "channels": 2,
                            "bus": "Music",
                            "clips": [
                                { "media": "Music/Bed.wav", "in": 0.0, "out": 20.0, "at": 0.0, "volume_db": -14.0 }
                            ]
                        }
                    ],
                    "retime_subtitles": [
                        {
                            "track": "English",
                            "offset": 0.4,
                            "update_cues": [
                                { "id": "sub-0001", "text": "Updated line" },
                                { "id": "sub-0002", "delete": true }
                            ],
                            "add_cues": [
                                { "at": 6.0, "duration": 2.0, "text": "New closing caption" }
                            ]
                        }
                    ]
                }
            ],
            "append_sequences": [
                {
                    "name": "Selects_Short",
                    "spine": [
                        { "media": "CamA/A001.mov", "in": 2.0, "out": 8.0 }
                    ]
                }
            ]
        }"#;

        let patch: PatchSpec = serde_json::from_str(patch_json).unwrap();
        let rep = apply_patch_to_project(
            &mut project,
            &patch,
            Some(&manifest),
            Some(Path::new("/shoot")),
            None,
            PatchOptions::default(),
        )
        .unwrap();

        assert_eq!(rep.error_count, 0, "diagnostics: {:?}", rep.diagnostics);
        assert_eq!(rep.sequences_patched, 1);
        assert_eq!(rep.sequences_appended, 1);
        assert_eq!(rep.markers_added, 1);
        assert_eq!(rep.video_clips_added, 1);
        assert_eq!(rep.audio_clips_added, 1);
        assert_eq!(rep.assets_added, 2); // Detail.mov + Bed.wav; A001.mov reused!

        // Existing graded clip on Main_Edit V1 must be 100% preserved!
        let main = &project.sequences[0];
        assert_eq!(main.video_tracks.len(), 2);
        let hero = &main.video_tracks[0].clips[0];
        assert_eq!(hero.id, "clip-hero");
        assert_eq!(hero.lumetri_effects.len(), 1);
        assert_eq!(hero.lumetri_effects[0].exposure, Some(0.75));
        assert_eq!(hero.lumetri_effects[0].curves.as_ref().unwrap().luma.len(), 3);
        assert_eq!(hero.lumetri_effects[0].masks.len(), 1);
        assert_eq!(hero.lumetri_effects[0].masks[0].name, "Face Window");

        // B-roll track V2 placed at @clip-hero+2.0 = 50f
        assert_eq!(main.video_tracks[1].name, "B-Roll");
        assert_eq!(main.video_tracks[1].clips[0].start_frame, 50);
        assert_eq!(main.video_tracks[1].clips[0].end_frame, 150);

        // Music track A2 routed into existing Fairlight/Premiere `bus-mx`!
        assert_eq!(main.audio_buses.len(), 3);
        assert_eq!(main.audio_tracks.len(), 2);
        assert_eq!(main.audio_tracks[1].output_bus_id.as_deref(), Some("bus-mx"));

        // Marker added at @clip-hero+2.0 = 50f
        assert_eq!(main.markers.len(), 1);
        assert_eq!(main.markers[0].frame, 50);

        // Subtitles shifted +0.4s (+10f), sub-0001 text updated, sub-0002 deleted, new cue appended
        let cues = &main.subtitle_tracks[0].cues;
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start_frame, 35);
        assert_eq!(cues[0].end_frame, 85);
        assert_eq!(cues[0].text, "Updated line");
        assert_eq!(cues[1].start_frame, 150);
        assert_eq!(cues[1].text, "New closing caption");

        // Appended Selects sequence reuses existing `asset-a001` ID without duplicating!
        assert_eq!(project.sequences.len(), 2);
        let selects = &project.sequences[1];
        assert_eq!(selects.name, "Selects_Short");
        assert_eq!(selects.video_tracks[0].clips[0].media_id, "asset-a001");
        assert_eq!(project.media_assets.len(), 3);
    }

    #[test]
    fn failed_patch_does_not_partially_mutate_project() {
        let mut project = graded_project_with_bus_and_subtitles();
        let original_name = project.name.clone();
        let original_markers = project.sequences[0].markers.len();

        let bad_patch = PatchSpec {
            schema_version: 1,
            project_name: Some("Mutated Name Should Roll Back".into()),
            sequence_patches: vec![SequencePatchSpec {
                sequence: Some("NonExistentSequence".into()),
                ..Default::default()
            }],
            ..Default::default()
        };

        let rep = apply_patch_to_project(
            &mut project,
            &bad_patch,
            None,
            None,
            None,
            PatchOptions::default(),
        )
        .expect("patch returns report");
        assert!(rep.error_count > 0);
        assert_eq!(project.name, original_name);
        assert_eq!(project.sequences[0].markers.len(), original_markers);
    }

    #[test]
    fn patch_references_existing_multicam_and_ducks_under_existing_audio_track() {
        let mut project = graded_project_with_bus_and_subtitles();
        // Add an existing MulticamClip sequence to the project
        let mc_seq = Sequence {
            id: "mc-existing".into(),
            name: "ExistingMC".into(),
            kind: SequenceKind::MulticamClip,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "Cam A".into(),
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
                    id: "mc-c1".into(),
                    name: "A001.mov".into(),
                    media_id: "asset-a001".into(),
                    media_path: "/shoot/CamA/A001.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 500,
                    source_in_frame: 0,
                    source_out_frame: 500,
                    source_fps: Rational::FPS_25,
                    speed_percent: 100.0,
                    enabled: true,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "Cam A".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 2,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "mc-a1".into(),
                    name: "A001.mov".into(),
                    media_id: "asset-a001".into(),
                    media_path: "/shoot/CamA/A001.mov".into(),
                    media_kind: MediaKind::Audio,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 500,
                    source_in_frame: 0,
                    source_out_frame: 500,
                    source_fps: Rational::FPS_25,
                    speed_percent: 100.0,
                    enabled: true,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        project.sequences.push(mc_seq);

        // Give the main sequence an existing dialogue clip on A1 (frames 25..125)
        project.sequences[0].audio_tracks.push(Track {
            index: 1,
            kind: TrackKind::Audio,
            name: "A1".into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: 2,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips: vec![Clip {
                id: "dlg-1".into(),
                name: "Dialogue".into(),
                media_id: "asset-a001".into(),
                media_path: "/shoot/CamA/A001.mov".into(),
                media_kind: MediaKind::Audio,
                source_kind: ClipSourceKind::Media,
                start_frame: 25,
                end_frame: 125,
                source_in_frame: 0,
                source_out_frame: 100,
                source_fps: Rational::FPS_25,
                speed_percent: 100.0,
                enabled: true,
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        });

        let patch_json = r#"{
            "schema_version": 1,
            "append_sequences": [{
                "name": "MC_Cutdown",
                "spine": [{
                    "multicam": "mc-existing",
                    "angle": "Cam A",
                    "in": 0.0,
                    "out": 4.0
                }]
            }],
            "sequence_patches": [{
                "sequence": "Main_Edit",
                "add_audio_tracks": [{
                    "index": 2,
                    "name": "Music",
                    "clips": [{
                        "media": "CamA/A001.mov",
                        "at": 0.0,
                        "in": 0.0,
                        "out": 8.0,
                        "volume_db": -6.0,
                        "duck_under_tracks": ["A1"],
                        "duck_db": -12.0,
                        "duck_ramp": 0.2
                    }]
                }]
            }]
        }"#;
        let patch: PatchSpec = serde_json::from_str(patch_json).unwrap();
        let rep = apply_patch_to_project(
            &mut project,
            &patch,
            None,
            Some(Path::new("/shoot")),
            None,
            PatchOptions {
                strict: true,
                ..Default::default()
            },
        )
        .expect("patch succeeds");

        assert_eq!(rep.error_count, 0, "diagnostics: {:?}", rep.diagnostics);
        assert!(
            !rep.diagnostics
                .iter()
                .any(|d| d.code == "DUCK_TARGET_TRACK_NOT_FOUND"),
            "existing A1 must be found for ducking"
        );
        // Appended sequence references existing multicam
        let cutdown = project
            .sequences
            .iter()
            .find(|s| s.name == "MC_Cutdown")
            .expect("appended multicam sequence");
        assert_eq!(
            cutdown.video_tracks[0].clips[0].source_kind,
            ClipSourceKind::MulticamClip
        );
        assert_eq!(cutdown.video_tracks[0].clips[0].media_id, "mc-existing");

        // Patched Music track received ducking volume keyframes under existing A1
        let music_track = project.sequences[0]
            .audio_tracks
            .iter()
            .find(|t| t.name == "Music")
            .expect("Music track");
        assert!(
            music_track.clips[0].volume_keyframes.len() >= 2,
            "expected ducking keyframes under existing A1"
        );
    }

    #[test]
    fn patch_normalizes_zero_based_track_indices_and_allocates_fresh_audio_track() {
        let mut project = graded_project_with_bus_and_subtitles();
        // Set existing audio tracks cleanly to 0-based indexing (0, 1)
        project.sequences[0].audio_tracks = vec![Track {
            index: 0,
            kind: TrackKind::Audio,
            name: "A1".into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: 2,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips: vec![Clip {
                id: "dlg-1".into(),
                name: "Dialogue".into(),
                media_id: "asset-a001".into(),
                media_path: "/shoot/CamA/A001.mov".into(),
                media_kind: MediaKind::Audio,
                source_kind: ClipSourceKind::Media,
                start_frame: 0,
                end_frame: 100,
                source_in_frame: 0,
                source_out_frame: 100,
                source_fps: Rational::FPS_25,
                speed_percent: 100.0,
                enabled: true,
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        }];
        // Convert existing tracks to 0-based indexing (0, 1) like some NLE readers produce
        project.sequences[0].video_tracks[0].index = 0;
        let mut v_second = project.sequences[0].video_tracks[0].clone();
        v_second.index = 1;
        v_second.name = "V2".into();
        v_second.clips.clear();
        project.sequences[0].video_tracks.push(v_second);

        project.sequences[0].audio_tracks[0].index = 0;
        let mut a_second = project.sequences[0].audio_tracks[0].clone();
        a_second.index = 1;
        a_second.name = "A2".into();
        a_second.clips.clear();
        project.sequences[0].audio_tracks.push(a_second);

        // Add a new video track (no explicit index) with a clip that spawns audio (audio: true, audio_track: None)
        let patch_json = r#"{
            "schema_version": 1,
            "sequence_patches": [{
                "sequence": "Main_Edit",
                "add_video_tracks": [{
                    "name": "B-Roll",
                    "clips": [{
                        "media": "CamA/A001.mov",
                        "at": 0.0,
                        "in": 0.0,
                        "out": 2.0,
                        "audio": true
                    }]
                }]
            }]
        }"#;
        let patch: PatchSpec = serde_json::from_str(patch_json).unwrap();
        let rep = apply_patch_to_project(
            &mut project,
            &patch,
            None,
            Some(Path::new("/shoot")),
            None,
            PatchOptions::default(),
        )
        .expect("patch succeeds");
        assert_eq!(rep.error_count, 0, "diagnostics: {:?}", rep.diagnostics);

        let seq = &project.sequences[0];
        // Existing V1(0), V2(1) stay untouched; new B-Roll track is added as 3rd track (index 2 in 0-based)
        assert_eq!(seq.video_tracks.len(), 3);
        assert_eq!(seq.video_tracks[2].index, 2);
        assert_eq!(seq.video_tracks[2].clips.len(), 1);
        // Existing A1(0), A2(1) stay untouched; newly spawned audio lands on fresh 3rd audio track (index 2)
        assert_eq!(seq.audio_tracks.len(), 3);
        assert_eq!(seq.audio_tracks[0].clips.len(), 1);
        assert_eq!(seq.audio_tracks[1].clips.len(), 0);
        assert_eq!(seq.audio_tracks[2].index, 2);
        assert_eq!(seq.audio_tracks[2].clips.len(), 1);
    }
}
