use crate::manifest::{
    AssetEntry, MediaManifest, detect_timecode_sync_groups, normalize_rel_path,
};
use crate::spec::{
    AngleClipSpec, BinConfig, BinMode, DraftSpec, MulticamAngleSpec, MulticamSpec,
    MulticamSyncMode, SequenceSpec, SpineClipSpec, SpineItem, SubtitleTrackSpec,
};
use crate::time::{FpsSpec, ResolutionSpec};
use nle_core::{MediaKind, Rational};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Ordering strategy for clips placed onto the generated starter stringout spine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InitSortOrder {
    /// Lexicographic order by relative path (preserves camera/reel folder ordering).
    #[default]
    Path,
    /// Chronological order by embedded SMPTE timecode (non-TC clips follow in path order).
    Timecode,
}

/// Configuration for [`init_draft_from_manifest`].
#[derive(Debug, Clone)]
pub struct InitDraftOptions {
    /// Optional project name override (defaults to `media_root` folder name).
    pub project_name: Option<String>,
    /// Name of the generated starter stringout sequence (default: `"01_Stringout"`).
    pub sequence_name: String,
    /// Starting SMPTE timecode for the generated sequence (default: `"01:00:00:00"`).
    pub start_tc: String,
    /// Sort order for clips on the starter spine.
    pub sort: InitSortOrder,
    /// Auto-wire overlapping embedded-timecode sync groups into `multicams` (default: `true`).
    pub group_multicams: bool,
    /// Also place standalone still images onto the stringout spine (default: `false`).
    pub include_stills: bool,
    /// Also place standalone audio-only files onto the stringout spine (default: `false`).
    pub include_audio_only: bool,
    /// Automatically attach an `auto_from_transcripts` subtitle track when placed clips have
    /// paired transcripts (default: `true`).
    pub include_subtitles: bool,
    /// Sequence frame rate spec (default: `"auto"`).
    pub fps: FpsSpec,
    /// Sequence resolution spec (default: `"auto"`).
    pub resolution: ResolutionSpec,
}

impl Default for InitDraftOptions {
    fn default() -> Self {
        Self {
            project_name: None,
            sequence_name: "01_Stringout".to_string(),
            start_tc: "01:00:00:00".to_string(),
            sort: InitSortOrder::Path,
            group_multicams: true,
            include_stills: false,
            include_audio_only: false,
            include_subtitles: true,
            fps: FpsSpec::String("auto".to_string()),
            resolution: ResolutionSpec::String("auto".to_string()),
        }
    }
}

fn asset_start_sec(a: &AssetEntry) -> f64 {
    let fps = a.parsed_fps().unwrap_or(Rational::FPS_25).as_f64();
    if fps > 0.0 {
        a.start_tc_frame as f64 / fps
    } else {
        0.0
    }
}

fn asset_span_sec(a: &AssetEntry) -> (f64, f64) {
    let start = asset_start_sec(a);
    let dur = if a.duration_sec > 0.0 {
        a.duration_sec
    } else {
        let fps = a.parsed_fps().unwrap_or(Rational::FPS_25).as_f64();
        if fps > 0.0 && a.duration_frames > 0 {
            a.duration_frames as f64 / fps
        } else {
            0.0
        }
    };
    (start, start + dur)
}

fn spans_overlap(a: (f64, f64), b: (f64, f64)) -> bool {
    // Allow 1-frame (~0.05s) touching tolerance so contiguous spanned clips stay on one angle
    a.0 < b.1 - 0.05 && b.0 < a.1 - 0.05
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "clip".to_string()
    } else {
        trimmed
    }
}

fn unique_label(base: &str, used: &mut BTreeSet<String>) -> String {
    let clean = base.trim();
    let base_name = if clean.is_empty() { "Angle" } else { clean };
    if used.insert(base_name.to_ascii_lowercase()) {
        return base_name.to_string();
    }
    let mut n = 2usize;
    loop {
        let cand = format!("{base_name}_{n}");
        if used.insert(cand.to_ascii_lowercase()) {
            return cand;
        }
        n += 1;
    }
}

fn asset_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

fn asset_parent_label(path: &str) -> Option<String> {
    let norm = normalize_rel_path(path);
    let parent = Path::new(&norm).parent()?;
    let label = parent.file_name()?.to_str()?.trim();
    if label.is_empty() {
        None
    } else {
        Some(label.to_string())
    }
}

struct BuiltMulticam {
    spec: MulticamSpec,
    first_video_angle: String,
    earliest_tc_sec: f64,
    has_transcript: bool,
}

fn build_multicam_from_members(
    mc_index: usize,
    members: &[&AssetEntry],
) -> Option<BuiltMulticam> {
    let has_video = members.iter().any(|a| a.kind == MediaKind::Video);
    if !has_video || members.len() < 2 {
        return None;
    }

    // Group non-overlapping same-kind clips that share a parent folder into spanned angle lanes;
    // split overlapping clips (e.g. multiple cameras dumped into the same folder) into separate angles.
    struct AngleLane<'a> {
        is_video: bool,
        base_name: String,
        members: Vec<&'a AssetEntry>,
    }

    // Sort members deterministically by (kind: video first, parent folder, start_tc, path)
    let mut ordered: Vec<&AssetEntry> = members.to_vec();
    ordered.sort_by(|a, b| {
        let a_vid = a.kind == MediaKind::Video;
        let b_vid = b.kind == MediaKind::Video;
        b_vid
            .cmp(&a_vid)
            .then_with(|| asset_start_sec(a).total_cmp(&asset_start_sec(b)))
            .then_with(|| a.path.cmp(&b.path))
    });

    // Group by (is_video, optional parent folder)
    let mut lanes: Vec<AngleLane<'_>> = Vec::new();
    for asset in &ordered {
        let is_video = asset.kind != MediaKind::Audio;
        let parent = asset_parent_label(&asset.path);
        let span = asset_span_sec(asset);

        // Try to place into an existing same-folder, same-kind lane if it does not overlap
        let mut placed = false;
        if let Some(ref folder) = parent {
            for lane in &mut lanes {
                if lane.is_video == is_video
                    && lane.base_name.eq_ignore_ascii_case(folder)
                    && !lane
                        .members
                        .iter()
                        .any(|m| spans_overlap(asset_span_sec(m), span))
                {
                    lane.members.push(asset);
                    placed = true;
                    break;
                }
            }
        }
        if !placed {
            let base_name = if let Some(ref folder) = parent {
                // If another lane already claimed this folder name (meaning overlapping clips in
                // the same folder), fall back to the file stem so angle names stay informative.
                let folder_taken = lanes
                    .iter()
                    .any(|l| l.is_video == is_video && l.base_name.eq_ignore_ascii_case(folder));
                if folder_taken {
                    asset_stem(&asset.path)
                } else {
                    folder.clone()
                }
            } else {
                asset_stem(&asset.path)
            };
            lanes.push(AngleLane {
                is_video,
                base_name,
                members: vec![asset],
            });
        }
    }

    // Require at least 2 distinct angles (a single camera with stop-start clips isn't a multicam)
    if lanes.len() < 2 {
        return None;
    }

    // Sort lanes: video angles first (by name), then audio-only angles (by name)
    lanes.sort_by(|a, b| {
        b.is_video
            .cmp(&a.is_video)
            .then_with(|| a.base_name.to_ascii_lowercase().cmp(&b.base_name.to_ascii_lowercase()))
    });

    let mut used_angle_names = BTreeSet::new();
    let mut angles: Vec<MulticamAngleSpec> = Vec::with_capacity(lanes.len());
    let mut first_video_angle: Option<String> = None;

    // Track best dedicated audio-only angle for `default_audio_angle`
    let mut best_audio_only: Option<(String, u32, f64, Option<String>)> = None;
    let mut fallback_transcript: Option<String> = None;

    for mut lane in lanes {
        lane.members
            .sort_by(|a, b| asset_start_sec(a).total_cmp(&asset_start_sec(b)).then_with(|| a.path.cmp(&b.path)));
        let angle_name = unique_label(&lane.base_name, &mut used_angle_names);

        if lane.is_video && first_video_angle.is_none() {
            first_video_angle = Some(angle_name.clone());
        }

        let lane_transcript = lane
            .members
            .iter()
            .find_map(|m| m.transcript.clone());
        if fallback_transcript.is_none() && lane_transcript.is_some() {
            fallback_transcript = lane_transcript.clone();
        }

        if !lane.is_video {
            let max_ch = lane
                .members
                .iter()
                .map(|m| m.audio_channels)
                .max()
                .unwrap_or(0);
            let total_dur: f64 = lane.members.iter().map(|m| m.duration_sec).sum();
            if max_ch > 0 {
                let replace = match &best_audio_only {
                    None => true,
                    Some((_, prev_ch, prev_dur, _)) => {
                        max_ch > *prev_ch || (max_ch == *prev_ch && total_dur > *prev_dur)
                    }
                };
                if replace {
                    best_audio_only = Some((
                        angle_name.clone(),
                        max_ch,
                        total_dur,
                        lane_transcript.clone(),
                    ));
                }
            }
        }

        let (media, clips) = if lane.members.len() == 1 {
            (Some(lane.members[0].path.clone()), Vec::new())
        } else {
            (
                None,
                lane.members
                    .iter()
                    .map(|m| AngleClipSpec {
                        media: m.path.clone(),
                        offset: None,
                        source_in: None,
                        source_out: None,
                    })
                    .collect(),
            )
        };

        angles.push(MulticamAngleSpec {
            name: angle_name,
            media,
            clips,
            offset: None,
            video: if lane.is_video { None } else { Some(false) },
            audio: if lane.is_video { None } else { Some(true) },
            audio_channels: None,
        });
    }

    let first_video_angle = first_video_angle?;
    let default_audio_angle = best_audio_only.as_ref().map(|(name, _, _, _)| name.clone());
    let transcript = best_audio_only
        .and_then(|(_, _, _, tr)| tr)
        .or(fallback_transcript);
    let has_transcript = transcript.is_some();

    let earliest_tc_sec = members
        .iter()
        .filter(|m| m.has_embedded_tc)
        .map(|m| asset_start_sec(m))
        .fold(f64::INFINITY, f64::min);

    let mc_id = format!("mc_{mc_index}");
    let mc_name = format!("Multicam_{mc_index:02}");

    Some(BuiltMulticam {
        spec: MulticamSpec {
            id: mc_id,
            name: mc_name,
            fps: FpsSpec::String("auto".to_string()),
            resolution: ResolutionSpec::String("auto".to_string()),
            sync: MulticamSyncMode::Timecode,
            default_audio_angle,
            transcript,
            angles,
        },
        first_video_angle,
        earliest_tc_sec,
        has_transcript,
    })
}

/// Generate a starter stringout/selects [`DraftSpec`] from a scanned [`MediaManifest`].
///
/// - Automatically wires detected overlapping timecode sync groups (with at least 1 video angle
///   and at least 2 distinct angles) into `multicams` using timecode sync, naming dedicated
///   audio-only recorders as `default_audio_angle` and attaching paired transcripts.
/// - Places multicams and remaining video clips sequentially on the starter sequence `spine`
///   with clean deterministic `id`s (ready for symbolic `@id` anchors in `video_tracks` /
///   `audio_tracks` / `markers`).
/// - Automatically attaches an `auto_from_transcripts` subtitle track when any placed clip
///   or multicam has a paired transcript.
/// - Preserves unplaced assets (music beds, B-roll stills, etc.) in project bins via
///   `bins: "mirror_folders"` and `include_unused_media: true`.
pub fn init_draft_from_manifest(
    manifest: &MediaManifest,
    options: &InitDraftOptions,
) -> DraftSpec {
    let project_name = options
        .project_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let root = manifest.media_root.trim();
            if root.is_empty() {
                None
            } else {
                Path::new(root)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            }
        })
        .unwrap_or_else(|| "Draft Project".to_string());

    let by_norm_path: BTreeMap<String, &AssetEntry> = manifest
        .assets
        .iter()
        .map(|a| (normalize_rel_path(&a.path), a))
        .collect();

    // 1. Build multicams from overlapping timecode sync groups
    let mut built_multicams: Vec<BuiltMulticam> = Vec::new();
    let mut consumed_paths: BTreeSet<String> = BTreeSet::new();

    if options.group_multicams {
        let sync_groups = if !manifest.timecode_sync_groups.is_empty() {
            manifest.timecode_sync_groups.clone()
        } else {
            detect_timecode_sync_groups(&manifest.assets)
        };

        for group in &sync_groups {
            let members: Vec<&AssetEntry> = group
                .assets
                .iter()
                .filter_map(|p| by_norm_path.get(&normalize_rel_path(p)).copied())
                .filter(|a| !consumed_paths.contains(&normalize_rel_path(&a.path)))
                .collect();
            if let Some(built) = build_multicam_from_members(built_multicams.len() + 1, &members) {
                for m in &members {
                    consumed_paths.insert(normalize_rel_path(&m.path));
                }
                built_multicams.push(built);
            }
        }
    }

    // 2. Collect standalone (non-multicam) assets eligible for the starter spine
    let remaining: Vec<&AssetEntry> = manifest
        .assets
        .iter()
        .filter(|a| !consumed_paths.contains(&normalize_rel_path(&a.path)))
        .collect();

    let has_any_video_or_mc = !built_multicams.is_empty()
        || remaining
            .iter()
            .any(|a| a.kind == MediaKind::Video && (a.duration_sec > 0.0 || a.duration_frames > 0));
    let has_any_image = remaining.iter().any(|a| a.kind == MediaKind::Image);

    let include_images = options.include_stills || !has_any_video_or_mc;
    let include_audio = options.include_audio_only || (!has_any_video_or_mc && !has_any_image);

    let standalone_assets: Vec<&AssetEntry> = remaining
        .into_iter()
        .filter(|a| match a.kind {
            MediaKind::Video => a.duration_sec > 0.0 || a.duration_frames > 0,
            MediaKind::Image => include_images,
            MediaKind::Audio => include_audio && (a.duration_sec > 0.0 || a.duration_frames > 0),
            MediaKind::Unknown => false,
        })
        .collect();

    // 3. Order spine entries (multicams + standalone assets)
    enum PendingSpine<'a> {
        Multicam(usize),
        Asset(&'a AssetEntry),
    }

    let mut pending: Vec<PendingSpine<'_>> =
        Vec::with_capacity(built_multicams.len() + standalone_assets.len());
    for idx in 0..built_multicams.len() {
        pending.push(PendingSpine::Multicam(idx));
    }
    for asset in standalone_assets {
        pending.push(PendingSpine::Asset(asset));
    }

    match options.sort {
        InitSortOrder::Path => {
            // Multicams first in group order, then standalone assets sorted by normalized path
            pending.sort_by(|a, b| match (a, b) {
                (PendingSpine::Multicam(i), PendingSpine::Multicam(j)) => i.cmp(j),
                (PendingSpine::Multicam(_), PendingSpine::Asset(_)) => std::cmp::Ordering::Less,
                (PendingSpine::Asset(_), PendingSpine::Multicam(_)) => std::cmp::Ordering::Greater,
                (PendingSpine::Asset(x), PendingSpine::Asset(y)) => {
                    normalize_rel_path(&x.path).cmp(&normalize_rel_path(&y.path))
                }
            });
        }
        InitSortOrder::Timecode => {
            // Embedded-TC entries sorted chronologically first; non-TC entries follow in path order
            pending.sort_by(|a, b| {
                let key = |item: &PendingSpine<'_>| -> (u8, f64, String) {
                    match item {
                        PendingSpine::Multicam(idx) => {
                            let mc = &built_multicams[*idx];
                            if mc.earliest_tc_sec.is_finite() {
                                (0, mc.earliest_tc_sec, mc.spec.id.clone())
                            } else {
                                (1, 0.0, mc.spec.id.clone())
                            }
                        }
                        PendingSpine::Asset(asset) => {
                            if asset.has_embedded_tc {
                                (0, asset_start_sec(asset), normalize_rel_path(&asset.path))
                            } else {
                                (1, 0.0, normalize_rel_path(&asset.path))
                            }
                        }
                    }
                };
                let (ka_group, ka_tc, ka_name) = key(a);
                let (kb_group, kb_tc, kb_name) = key(b);
                ka_group
                    .cmp(&kb_group)
                    .then_with(|| ka_tc.total_cmp(&kb_tc))
                    .then_with(|| ka_name.cmp(&kb_name))
            });
        }
    }

    // 4. Emit SpineItems and track whether any placed item has a paired transcript
    let mut used_ids = BTreeSet::new();
    let mut spine: Vec<SpineItem> = Vec::with_capacity(pending.len());
    let mut has_placed_transcript = false;
    let mut clip_counter = 1usize;

    for item in pending {
        match item {
            PendingSpine::Multicam(idx) => {
                let mc = &built_multicams[idx];
                if mc.has_transcript {
                    has_placed_transcript = true;
                }
                let clip_id = unique_label(&mc.spec.id, &mut used_ids);
                spine.push(SpineItem::Clip(Box::new(SpineClipSpec {
                    id: Some(clip_id),
                    name: Some(mc.spec.name.clone()),
                    multicam: Some(mc.spec.id.clone()),
                    angle: Some(mc.first_video_angle.clone()),
                    audio_angle: mc.spec.default_audio_angle.clone(),
                    ..Default::default()
                })));
            }
            PendingSpine::Asset(asset) => {
                if asset.transcript.is_some() {
                    has_placed_transcript = true;
                }
                let stem_slug = slugify_id(&asset_stem(&asset.path));
                let raw_id = format!("clip_{clip_counter:02}_{stem_slug}");
                clip_counter += 1;
                let clip_id = unique_label(&raw_id, &mut used_ids);
                spine.push(SpineItem::Clip(Box::new(SpineClipSpec {
                    id: Some(clip_id),
                    media: Some(asset.path.clone()),
                    video: (asset.kind == MediaKind::Audio).then_some(false),
                    ..Default::default()
                })));
            }
        }
    }

    let subtitles = if options.include_subtitles && has_placed_transcript {
        vec![SubtitleTrackSpec {
            name: Some("Subtitles".to_string()),
            auto_from_transcripts: true,
            ..Default::default()
        }]
    } else {
        Vec::new()
    };

    let sequence = SequenceSpec {
        id: Some("stringout".to_string()),
        name: options.sequence_name.clone(),
        fps: options.fps.clone(),
        resolution: options.resolution.clone(),
        start_tc: options.start_tc.clone(),
        default_still_duration: 5.0,
        audio_buses: Vec::new(),
        spine,
        video_tracks: Vec::new(),
        audio_tracks: Vec::new(),
        subtitles,
        markers: Vec::new(),
    };

    DraftSpec {
        schema_version: 1,
        project_name: Some(project_name),
        media_root: (!manifest.media_root.trim().is_empty()).then(|| manifest.media_root.clone()),
        bins: BinConfig::Mode(BinMode::MirrorFolders),
        include_unused_media: true,
        media_annotations: Vec::new(),
        multicams: built_multicams.into_iter().map(|b| b.spec).collect(),
        compounds: Vec::new(),
        sequences: vec![sequence],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::{CompileOptions, compile_draft};
    use nle_core::frames_to_timecode;
    use std::collections::BTreeMap;

    fn mk_asset(
        path: &str,
        kind: MediaKind,
        dur: f64,
        tc_frame: Option<i64>,
        audio_channels: u32,
        transcript: Option<&str>,
    ) -> AssetEntry {
        AssetEntry {
            path: path.into(),
            absolute_path: Some(format!("/shoot/{path}")),
            kind,
            duration_sec: dur,
            duration_frames: if kind == MediaKind::Image {
                0
            } else {
                (dur * 25.0).round() as i64
            },
            fps: (kind == MediaKind::Video).then(|| "25".into()),
            width: if kind == MediaKind::Audio { 0 } else { 1920 },
            height: if kind == MediaKind::Audio { 0 } else { 1080 },
            pixel_aspect_ratio: None,
            rotation_deg: None,
            start_tc: tc_frame.map(|f| frames_to_timecode(f, Rational::FPS_25)),
            start_tc_frame: tc_frame.unwrap_or(0),
            has_embedded_tc: tc_frame.is_some(),
            audio_channels,
            audio_sample_rate: if audio_channels > 0 { 48_000 } else { 0 },
            video_codec: (kind == MediaKind::Video).then(|| "apcn".into()),
            audio_codec: (audio_channels > 0).then(|| "Linear PCM".into()),
            color_space: (kind == MediaKind::Video).then(|| "bt709".into()),
            is_vfr: false,
            transcript: transcript.map(str::to_string),
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn auto_wires_multicam_spanned_angles_transcript_and_compiles_cleanly() {
        let assets = vec![
            // CamA has two non-overlapping takes within the same recorder roll -> 1 spanned angle
            mk_asset("CamA/A001.mov", MediaKind::Video, 30.0, Some(90_000), 2, None),
            mk_asset("CamA/A002.mov", MediaKind::Video, 30.0, Some(90_875), 2, None),
            // CamB runs continuously across both
            mk_asset("CamB/B001.mov", MediaKind::Video, 65.0, Some(90_000), 2, None),
            // Master 4ch recorder with paired transcript
            mk_asset(
                "Audio/Zoom_Master.wav",
                MediaKind::Audio,
                70.0,
                Some(89_875),
                4,
                Some("Transcripts/Zoom_Master.srt"),
            ),
            // Standalone B-roll (no embedded TC)
            mk_asset("BRoll/Office.mov", MediaKind::Video, 15.0, None, 0, None),
            // Standalone music (excluded from spine by default, kept in bins)
            mk_asset("Music/Bed.wav", MediaKind::Audio, 120.0, None, 2, None),
            // Standalone still (excluded from spine by default)
            mk_asset("Stills/Card.png", MediaKind::Image, 0.0, None, 0, None),
        ];
        let sync_groups = detect_timecode_sync_groups(&assets);
        assert_eq!(sync_groups.len(), 1);

        let manifest = MediaManifest {
            schema_version: 1,
            media_root: "/shoot/Podcast_Ep01".into(),
            assets,
            unpaired_transcripts: Vec::new(),
            timecode_sync_groups: sync_groups,
            warnings: Vec::new(),
        };

        let spec = init_draft_from_manifest(&manifest, &InitDraftOptions::default());
        assert_eq!(spec.project_name.as_deref(), Some("Podcast_Ep01"));
        assert_eq!(spec.multicams.len(), 1);

        let mc = &spec.multicams[0];
        assert_eq!(mc.id, "mc_1");
        assert_eq!(mc.default_audio_angle.as_deref(), Some("Audio"));
        assert_eq!(mc.transcript.as_deref(), Some("Transcripts/Zoom_Master.srt"));
        // 3 angles: CamA (2 spanned clips), CamB (1 clip), Audio (1 audio-only clip)
        assert_eq!(mc.angles.len(), 3);
        assert_eq!(mc.angles[0].name, "CamA");
        assert_eq!(mc.angles[0].clips.len(), 2);
        assert_eq!(mc.angles[1].name, "CamB");
        assert_eq!(mc.angles[1].media.as_deref(), Some("CamB/B001.mov"));
        assert_eq!(mc.angles[2].name, "Audio");
        assert_eq!(mc.angles[2].video, Some(false));
        assert_eq!(mc.angles[2].audio, Some(true));

        let seq = &spec.sequences[0];
        assert_eq!(seq.name, "01_Stringout");
        assert_eq!(seq.spine.len(), 2); // mc_1 + BRoll/Office.mov
        assert_eq!(seq.subtitles.len(), 1);
        assert!(seq.subtitles[0].auto_from_transcripts);

        // Write a real temp .srt so compile_draft also verifies auto-subtitle remapping end-to-end
        let tmp_dir = std::env::temp_dir().join(format!(
            "nle_draft_init_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(tmp_dir.join("Transcripts")).unwrap();
        std::fs::write(
            tmp_dir.join("Transcripts/Zoom_Master.srt"),
            "1\n00:00:02,000 --> 00:00:05,000\nHello from multicam transcript.\n\n",
        )
        .unwrap();

        let compiled = compile_draft(&spec, &manifest, &tmp_dir, CompileOptions::default(), None)
            .unwrap();
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(
            compiled.report.error_count, 0,
            "diagnostics: {:?}",
            compiled.report.diagnostics
        );
        assert_eq!(
            compiled.report.warning_count, 0,
            "diagnostics: {:?}",
            compiled.report.diagnostics
        );
        assert_eq!(compiled.project.sequences[1].subtitle_tracks[0].cues.len(), 1);
        // Unused media (Music/Bed.wav, Stills/Card.png) still included in bins
        assert_eq!(compiled.project.media_assets.len(), 7);
    }

    #[test]
    fn falls_back_to_audio_only_spine_when_no_video_exists_and_respects_timecode_sort() {
        let manifest = MediaManifest {
            schema_version: 1,
            media_root: "/shoot/Podcast_AudioOnly".into(),
            assets: vec![
                mk_asset("Takes/Take_02.wav", MediaKind::Audio, 20.0, Some(91_000), 2, None),
                mk_asset("Takes/Take_01.wav", MediaKind::Audio, 15.0, Some(90_000), 2, None),
            ],
            unpaired_transcripts: Vec::new(),
            timecode_sync_groups: Vec::new(),
            warnings: Vec::new(),
        };

        let spec = init_draft_from_manifest(
            &manifest,
            &InitDraftOptions {
                sort: InitSortOrder::Timecode,
                ..Default::default()
            },
        );
        assert!(spec.multicams.is_empty());
        assert_eq!(spec.sequences[0].spine.len(), 2);
        match &spec.sequences[0].spine[0] {
            SpineItem::Clip(c) => {
                assert_eq!(c.media.as_deref(), Some("Takes/Take_01.wav"));
                assert_eq!(c.video, Some(false));
            }
            _ => panic!("expected clip"),
        }

        let compiled = compile_draft(
            &spec,
            &manifest,
            Path::new("/shoot/Podcast_AudioOnly"),
            CompileOptions::default(),
            None,
        )
        .unwrap();
        assert_eq!(compiled.report.error_count, 0);
    }
}
