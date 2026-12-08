use crate::model::{
    AudioBus, BlendMode, Clip, ClipSourceKind, Marker, MediaAsset, NleFormat, Project, Sequence,
    SequenceKind, SubtitleCue, SubtitleTrack, Track, TrackKind, Transition,
};
use crate::time::{Rational, frames_to_timecode, frames_to_timecode_with_df};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionMessage {
    pub severity: Severity,
    pub code: String,
    pub sequence: Option<String>,
    pub clip: Option<String>,
    pub message: String,
}

/// Which media paths a [`PathRelinkRule`] applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RelinkTarget {
    /// Rewrite both primary/HiRes media paths and attached proxy paths (default).
    #[default]
    All,
    /// Rewrite only primary/HiRes media paths (`asset.path`, `clip.media_path`, `bin.media_paths`).
    HiRes,
    /// Rewrite only attached proxy media paths (`asset.proxy_path`).
    Proxy,
}

impl RelinkTarget {
    pub const fn applies_to_hires(self) -> bool {
        matches!(self, Self::All | Self::HiRes)
    }

    pub const fn applies_to_proxy(self) -> bool {
        matches!(self, Self::All | Self::Proxy)
    }

    pub const fn applies_to(self, is_proxy: bool) -> bool {
        if is_proxy {
            self.applies_to_proxy()
        } else {
            self.applies_to_hires()
        }
    }

    pub const fn overlaps(self, other: Self) -> bool {
        (self.applies_to_hires() && other.applies_to_hires())
            || (self.applies_to_proxy() && other.applies_to_proxy())
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "Both",
            Self::HiRes => "HiRes",
            Self::Proxy => "Proxy",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathRelinkRule {
    pub from_prefix: String,
    pub to_prefix: String,
    #[serde(default)]
    pub target: RelinkTarget,
}

impl PathRelinkRule {
    pub fn new(from_prefix: impl Into<String>, to_prefix: impl Into<String>) -> Self {
        Self {
            from_prefix: from_prefix.into(),
            to_prefix: to_prefix.into(),
            target: RelinkTarget::All,
        }
    }

    pub fn with_target(
        from_prefix: impl Into<String>,
        to_prefix: impl Into<String>,
        target: RelinkTarget,
    ) -> Self {
        Self {
            from_prefix: from_prefix.into(),
            to_prefix: to_prefix.into(),
            target,
        }
    }
}

/// Controls how Final Cut Pro's single editable `Notes` field (`<note>` / `FFAnchoredCollection.metadata["notes"]`)
/// maps to/from canonical editorial logging fields (`Description`, `Comments`, `Log Note`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FcpNoteMapping {
    /// Map FCP `Notes` ↔ `Description` (default).
    #[default]
    Description,
    /// Map FCP `Notes` ↔ `Comments`.
    Comments,
    /// Map FCP `Notes` ↔ `Log Note`.
    LogNote,
    /// Combine `Description`, `Comments`, and `Log Note` into labeled lines when exporting to FCP,
    /// and parse labeled lines back into their respective fields when importing from FCP.
    Combine,
}

impl FcpNoteMapping {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Description => "Description",
            Self::Comments => "Comments",
            Self::LogNote => "Log Note",
            Self::Combine => "Combine (Description + Comments + Log Note)",
        }
    }

    /// Format a `MediaAsset`'s canonical metadata into Final Cut Pro's `<note>` string.
    pub fn format_for_fcp(self, meta: &BTreeMap<String, String>) -> Option<String> {
        let get = |k: &str| {
            meta.get(k)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
        };
        match self {
            Self::Description => get("Description").map(str::to_string),
            Self::Comments => get("Comments").map(str::to_string),
            Self::LogNote => get("Log Note").map(str::to_string),
            Self::Combine => {
                let parts: Vec<(&str, &str)> = [
                    ("Description", get("Description")),
                    ("Comments", get("Comments")),
                    ("Log Note", get("Log Note")),
                ]
                .into_iter()
                .filter_map(|(k, v)| v.map(|val| (k, val)))
                .collect();
                match parts.as_slice() {
                    [] => None,
                    [(_, single)] => Some((*single).to_string()),
                    many => Some(
                        many.iter()
                            .map(|(k, v)| format!("{k}: {v}"))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                }
            }
        }
    }

    /// Apply this mapping to an FCP-imported `MediaAsset` whose FCP `Notes` text was read into
    /// `metadata["Description"]`.
    pub fn apply_from_fcp(self, meta: &mut BTreeMap<String, String>) {
        if self == Self::Description {
            return;
        }
        let Some(raw) = meta.remove("Description") else {
            return;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        match self {
            Self::Description => {
                meta.insert("Description".to_string(), trimmed.to_string());
            }
            Self::Comments => {
                meta.entry("Comments".to_string())
                    .or_insert_with(|| trimmed.to_string());
            }
            Self::LogNote => {
                meta.entry("Log Note".to_string())
                    .or_insert_with(|| trimmed.to_string());
            }
            Self::Combine => {
                let mut matched_any = false;
                let mut current_key: Option<&'static str> = None;
                let mut buckets: BTreeMap<&'static str, Vec<&str>> = BTreeMap::new();
                for line in trimmed.lines() {
                    if let Some(rest) = line.strip_prefix("Description:") {
                        matched_any = true;
                        current_key = Some("Description");
                        let v = rest.trim();
                        if !v.is_empty() {
                            buckets.entry("Description").or_default().push(v);
                        }
                    } else if let Some(rest) = line.strip_prefix("Comments:") {
                        matched_any = true;
                        current_key = Some("Comments");
                        let v = rest.trim();
                        if !v.is_empty() {
                            buckets.entry("Comments").or_default().push(v);
                        }
                    } else if let Some(rest) = line.strip_prefix("Log Note:") {
                        matched_any = true;
                        current_key = Some("Log Note");
                        let v = rest.trim();
                        if !v.is_empty() {
                            buckets.entry("Log Note").or_default().push(v);
                        }
                    } else if let Some(k) = current_key {
                        buckets.entry(k).or_default().push(line);
                    }
                }
                if matched_any {
                    for (k, lines) in buckets {
                        let val = lines.join("\n").trim().to_string();
                        if !val.is_empty() {
                            meta.entry(k.to_string()).or_insert(val);
                        }
                    }
                } else {
                    meta.insert("Description".to_string(), trimmed.to_string());
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionOptions {
    pub target_format: NleFormat,
    pub project_name: Option<String>,
    pub selected_sequence_ids: Vec<String>,
    pub include_bins: bool,
    #[serde(default = "default_true")]
    pub include_unused_media: bool,
    pub include_markers: bool,
    pub include_clip_colors: bool,
    pub include_lumetri_grades: bool,
    pub inject_effect_review_markers: bool,
    /// When true, flatten nested sequences, compound clips, and multicam cuts into underlying source media clips.
    #[serde(default)]
    pub flatten_nested_and_multicam: bool,
    pub relink_rules: Vec<PathRelinkRule>,
    /// Optional Adobe Premiere Pro internal `<Project Version="N">` target schema version when writing `.prproj`
    /// (e.g. `43` for Premiere Pro 2025, `42` for 2024; `None` defaults to Premiere Pro 2026 / `45`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premiere_target_version: Option<u32>,
    /// Controls how Final Cut Pro's editable `Notes` field maps to/from `Description`, `Comments`, or `Log Note`.
    #[serde(default)]
    pub fcp_note_mapping: FcpNoteMapping,
}

fn default_true() -> bool {
    true
}

impl Default for ConversionOptions {
    fn default() -> Self {
        Self {
            target_format: NleFormat::DaVinciResolve,
            project_name: None,
            selected_sequence_ids: Vec::new(),
            include_bins: true,
            include_unused_media: true,
            include_markers: true,
            include_clip_colors: true,
            include_lumetri_grades: true,
            inject_effect_review_markers: true,
            flatten_nested_and_multicam: false,
            relink_rules: Vec::new(),
            premiere_target_version: None,
            fcp_note_mapping: FcpNoteMapping::Description,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionReport {
    pub output_path: String,
    pub source_format: NleFormat,
    pub target_format: NleFormat,
    pub sequences_converted: usize,
    pub video_clips_converted: usize,
    pub audio_clips_converted: usize,
    pub media_assets_linked: usize,
    pub bins_created: usize,
    pub markers_written: usize,
    pub grades_attached: usize,
    pub effect_markers_injected: usize,
    pub messages: Vec<ConversionMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: SequenceKind,
    pub width: u32,
    pub height: u32,
    pub fps_label: String,
    #[serde(default)]
    pub interlaced: bool,
    pub duration_tc: String,
    pub duration_frames: i64,
    pub video_track_count: usize,
    pub audio_track_count: usize,
    pub video_clip_count: usize,
    pub audio_clip_count: usize,
    pub marker_count: usize,
    pub effect_count: usize,
    #[serde(default)]
    pub transition_count: usize,
    #[serde(default)]
    pub retimed_clip_count: usize,
    #[serde(default)]
    pub speed_ramp_clip_count: usize,
    #[serde(default)]
    pub nested_clip_count: usize,
    #[serde(default)]
    pub audio_bus_count: usize,
    #[serde(default)]
    pub subtitle_track_count: usize,
    #[serde(default)]
    pub subtitle_cue_count: usize,
    #[serde(default)]
    pub title_clip_count: usize,
    #[serde(default)]
    pub adjustment_layer_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_path: Option<String>,
    pub resolution: String,
    pub fps_label: String,
    pub exists_on_disk: bool,
    #[serde(default)]
    pub proxy_exists_on_disk: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInspection {
    pub name: String,
    pub source_format: NleFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_version: Option<String>,
    pub source_path: Option<String>,
    pub working_color_space: Option<String>,
    pub output_color_space: Option<String>,
    pub bin_count: usize,
    pub media_count: usize,
    pub missing_media_count: usize,
    #[serde(default)]
    pub proxy_count: usize,
    #[serde(default)]
    pub missing_proxy_count: usize,
    pub sequences: Vec<SequenceSummary>,
    pub media_preview: Vec<MediaSummary>,
}

impl ProjectInspection {
    pub fn from_project(project: &Project) -> Self {
        Self::from_project_with_exists_check(project, |p| p.exists())
    }

    /// Build a [`ProjectInspection`] using a caller-supplied existence check predicate
    /// (allowing sandboxed hosts like `nle-mcp` to avoid probing paths outside allowed roots).
    pub fn from_project_with_exists_check<F>(project: &Project, mut check_exists: F) -> Self
    where
        F: FnMut(&Path) -> bool,
    {
        let sequences = project
            .sequences
            .iter()
            .map(|seq| {
                let dur = seq.computed_duration_frames();
                let video_clip_count: usize = seq.video_tracks.iter().map(|t| t.clips.len()).sum();
                let audio_clip_count: usize = seq.audio_tracks.iter().map(|t| t.clips.len()).sum();
                let effect_count: usize = seq
                    .video_tracks
                    .iter()
                    .chain(seq.audio_tracks.iter())
                    .flat_map(|t| t.clips.iter())
                    .map(|c| {
                        c.effects.iter().filter(|e| !e.is_intrinsic).count()
                            + c.lumetri_effects.len()
                    })
                    .sum();
                let transition_count: usize = seq
                    .video_tracks
                    .iter()
                    .chain(seq.audio_tracks.iter())
                    .map(|t| t.transitions.len())
                    .sum();
                let retimed_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| {
                        (c.speed_percent - 100.0).abs() > 0.01
                            || c.reversed
                            || c.speed_keyframes.len() > 2
                    })
                    .count();
                let speed_ramp_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.speed_keyframes.len() > 2)
                    .count();
                let nested_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.source_kind.is_nested_container())
                    .count();
                let title_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.source_kind == ClipSourceKind::Title)
                    .count();
                let adjustment_layer_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.source_kind == ClipSourceKind::AdjustmentLayer)
                    .count();
                let subtitle_track_count = seq.subtitle_tracks.len();
                let subtitle_cue_count: usize =
                    seq.subtitle_tracks.iter().map(|t| t.cues.len()).sum();
                let audio_bus_count = seq.audio_buses.len();
                let interlaced = seq.is_interlaced();
                let drop_frame = seq.drop_frame();
                SequenceSummary {
                    id: seq.id.clone(),
                    name: seq.name.clone(),
                    kind: seq.kind,
                    width: seq.width,
                    height: seq.height,
                    fps_label: seq.frame_rate.label(),
                    interlaced,
                    duration_tc: frames_to_timecode_with_df(dur, seq.frame_rate, drop_frame),
                    duration_frames: dur,
                    video_track_count: seq.video_tracks.len(),
                    audio_track_count: seq.audio_tracks.len(),
                    video_clip_count,
                    audio_clip_count,
                    marker_count: seq.markers.len(),
                    effect_count,
                    transition_count,
                    retimed_clip_count,
                    speed_ramp_clip_count,
                    nested_clip_count,
                    audio_bus_count,
                    subtitle_track_count,
                    subtitle_cue_count,
                    title_clip_count,
                    adjustment_layer_count,
                    color_space: seq
                        .metadata
                        .get("color_space")
                        .cloned()
                        .or_else(|| project.color_config.working_space.clone()),
                }
            })
            .collect();

        let mut missing_media_count = 0usize;
        let mut proxy_count = 0usize;
        let mut missing_proxy_count = 0usize;
        let media_preview: Vec<MediaSummary> = project
            .media_assets
            .iter()
            .map(|asset| {
                let exists = !asset.path.is_empty() && check_exists(Path::new(&asset.path));
                if !exists {
                    missing_media_count += 1;
                }
                let proxy_path = asset
                    .proxy_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(ToString::to_string);
                let proxy_exists_on_disk = if let Some(ref ppath) = proxy_path {
                    proxy_count += 1;
                    let ok = check_exists(Path::new(ppath));
                    if !ok {
                        missing_proxy_count += 1;
                    }
                    ok
                } else {
                    false
                };
                MediaSummary {
                    id: asset.id.clone(),
                    name: asset.name.clone(),
                    path: asset.path.clone(),
                    proxy_path,
                    resolution: if asset.width > 0 && asset.height > 0 {
                        format!("{}×{}", asset.width, asset.height)
                    } else {
                        "Audio / Unknown".to_string()
                    },
                    fps_label: asset.frame_rate.label(),
                    exists_on_disk: exists,
                    proxy_exists_on_disk,
                }
            })
            .collect();

        Self {
            name: project.name.clone(),
            source_format: project.source_format,
            source_version: project.metadata.get("source_version").cloned(),
            source_path: project.source_path.clone(),
            working_color_space: project.color_config.working_space.clone(),
            output_color_space: project.color_config.output_space.clone(),
            bin_count: project.bins.len(),
            media_count: project.media_assets.len(),
            missing_media_count,
            proxy_count,
            missing_proxy_count,
            sequences,
            media_preview,
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn frames_to_sec(frames: i64, fps: Rational) -> f64 {
    let rate = fps.as_f64();
    if rate > 0.0 && rate.is_finite() {
        round3(frames as f64 / rate)
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineMarkerInspection {
    pub frame: i64,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub duration_frames: i64,
    pub time_sec: f64,
    pub tc: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

impl TimelineMarkerInspection {
    fn from_marker(
        m: &Marker,
        seq_fps: Rational,
        seq_start_tc_frame: i64,
        drop_frame: Option<bool>,
    ) -> Self {
        Self {
            frame: m.frame,
            duration_frames: m.duration_frames,
            time_sec: frames_to_sec(m.frame, seq_fps),
            tc: frames_to_timecode_with_df(
                seq_start_tc_frame.saturating_add(m.frame),
                seq_fps,
                drop_frame,
            ),
            name: m.name.clone(),
            comment: m.comment.clone(),
            color: m.color.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineTransitionInspection {
    pub name: String,
    pub start_frame: i64,
    pub end_frame: i64,
    pub duration_frames: i64,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub start_tc: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alignment: String,
}

impl TimelineTransitionInspection {
    fn from_transition(
        t: &Transition,
        seq_fps: Rational,
        seq_start_tc_frame: i64,
        drop_frame: Option<bool>,
    ) -> Self {
        let dur = t.end_frame.saturating_sub(t.start_frame).max(0);
        Self {
            name: t.name.clone(),
            start_frame: t.start_frame,
            end_frame: t.end_frame,
            duration_frames: dur,
            start_sec: frames_to_sec(t.start_frame, seq_fps),
            duration_sec: frames_to_sec(dur, seq_fps),
            start_tc: frames_to_timecode_with_df(
                seq_start_tc_frame.saturating_add(t.start_frame),
                seq_fps,
                drop_frame,
            ),
            alignment: t.alignment.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineClipInspection {
    pub id: String,
    pub name: String,
    pub source_kind: ClipSourceKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_angle: Option<String>,
    pub start_frame: i64,
    pub end_frame: i64,
    pub duration_frames: i64,
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub start_tc: String,
    pub end_tc: String,
    pub source_in_frame: i64,
    pub source_out_frame: i64,
    pub source_in_sec: f64,
    pub source_out_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_in_tc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_out_tc: Option<String>,
    pub source_fps: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub reversed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_speed_ramp: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_channel: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend_mode: Option<BlendMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_db: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_frames: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out_frames: Option<i64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_transform: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_grade: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<TimelineMarkerInspection>,
}

impl TimelineClipInspection {
    fn from_clip(
        clip: &Clip,
        seq_fps: Rational,
        seq_start_tc_frame: i64,
        drop_frame: Option<bool>,
        assets_by_id: &HashMap<&str, &MediaAsset>,
        assets_by_path: &HashMap<&str, &MediaAsset>,
    ) -> Self {
        let dur_frames = clip.duration_frames();
        let src_fps = if clip.source_fps.num > 0 && clip.source_fps.den > 0 {
            clip.source_fps
        } else {
            seq_fps
        };
        let asset = (!clip.media_id.is_empty())
            .then(|| assets_by_id.get(clip.media_id.as_str()).copied())
            .flatten()
            .or_else(|| {
                (!clip.media_path.is_empty())
                    .then(|| assets_by_path.get(clip.media_path.as_str()).copied())
                    .flatten()
            });
        let (source_in_tc, source_out_tc) = if clip.source_kind.is_synthetic() {
            (None, None)
        } else {
            let base_tc = asset
                .map(|a| crate::time::convert_frames(a.source_tc_frame, a.frame_rate, src_fps))
                .unwrap_or(0);
            (
                Some(frames_to_timecode(
                    base_tc.saturating_add(clip.source_in_frame),
                    src_fps,
                )),
                Some(frames_to_timecode(
                    base_tc.saturating_add(clip.source_out_frame),
                    src_fps,
                )),
            )
        };
        let effects: Vec<String> = clip
            .effects
            .iter()
            .filter(|e| !e.is_intrinsic)
            .map(|e| e.display_name.clone())
            .collect();
        // Clip-scoped marker frames are 0-based relative to `clip.start_frame`.
        let clip_tc_base = seq_start_tc_frame.saturating_add(clip.start_frame);
        let markers: Vec<TimelineMarkerInspection> = clip
            .markers
            .iter()
            .map(|m| TimelineMarkerInspection::from_marker(m, seq_fps, clip_tc_base, drop_frame))
            .collect();
        Self {
            id: clip.id.clone(),
            name: clip.name.clone(),
            source_kind: clip.source_kind,
            media_id: clip.media_id.clone(),
            media_path: clip.media_path.clone(),
            active_angle: clip.active_angle.clone(),
            start_frame: clip.start_frame,
            end_frame: clip.end_frame,
            duration_frames: dur_frames,
            start_sec: frames_to_sec(clip.start_frame, seq_fps),
            end_sec: frames_to_sec(clip.end_frame, seq_fps),
            duration_sec: frames_to_sec(dur_frames, seq_fps),
            start_tc: frames_to_timecode_with_df(
                seq_start_tc_frame.saturating_add(clip.start_frame),
                seq_fps,
                drop_frame,
            ),
            end_tc: frames_to_timecode_with_df(
                seq_start_tc_frame.saturating_add(clip.end_frame),
                seq_fps,
                drop_frame,
            ),
            source_in_frame: clip.source_in_frame,
            source_out_frame: clip.source_out_frame,
            source_in_sec: frames_to_sec(clip.source_in_frame, src_fps),
            source_out_sec: frames_to_sec(clip.source_out_frame, src_fps),
            source_in_tc,
            source_out_tc,
            source_fps: src_fps.to_string(),
            enabled: clip.enabled,
            speed_percent: ((clip.speed_percent - 100.0).abs() > 0.01 || clip.reversed)
                .then_some(round3(clip.speed_percent)),
            reversed: clip.reversed,
            has_speed_ramp: clip.speed_keyframes.len() > 2,
            audio_channel: (clip.audio_channel > 0).then_some(clip.audio_channel),
            link_group_id: clip.link_group_id.clone(),
            label_name: clip.label_name.clone(),
            opacity: ((clip.opacity - 100.0).abs() > 0.01).then_some(round3(clip.opacity)),
            blend_mode: (!clip.blend_mode.is_normal()).then_some(clip.blend_mode),
            volume_db: (clip.volume_db.abs() > 0.01).then_some(round3(clip.volume_db)),
            pan: (clip.pan.abs() > 0.01).then_some(round3(clip.pan)),
            fade_in_frames: (clip.fade_in_frames > 0).then_some(clip.fade_in_frames),
            fade_out_frames: (clip.fade_out_frames > 0).then_some(clip.fade_out_frames),
            has_transform: !clip.motion.is_identity(),
            has_grade: !clip.lumetri_effects.is_empty(),
            title_text: clip.title_data.as_ref().map(|t| t.text.clone()),
            effects,
            markers,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineTrackInspection {
    pub index: usize,
    pub name: String,
    pub kind: TrackKind,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub audio_channels: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_bus_id: Option<String>,
    pub clips: Vec<TimelineClipInspection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<TimelineTransitionInspection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<TimelineMarkerInspection>,
}

impl TimelineTrackInspection {
    fn from_track(
        track: &Track,
        fallback_index: usize,
        seq_fps: Rational,
        seq_start_tc_frame: i64,
        drop_frame: Option<bool>,
        assets_by_id: &HashMap<&str, &MediaAsset>,
        assets_by_path: &HashMap<&str, &MediaAsset>,
    ) -> Self {
        let mut clips: Vec<TimelineClipInspection> = track
            .clips
            .iter()
            .map(|c| {
                TimelineClipInspection::from_clip(
                    c,
                    seq_fps,
                    seq_start_tc_frame,
                    drop_frame,
                    assets_by_id,
                    assets_by_path,
                )
            })
            .collect();
        clips.sort_by_key(|c| (c.start_frame, c.end_frame));
        let transitions: Vec<TimelineTransitionInspection> = track
            .transitions
            .iter()
            .map(|t| {
                TimelineTransitionInspection::from_transition(
                    t,
                    seq_fps,
                    seq_start_tc_frame,
                    drop_frame,
                )
            })
            .collect();
        let markers: Vec<TimelineMarkerInspection> = track
            .markers
            .iter()
            .map(|m| {
                TimelineMarkerInspection::from_marker(m, seq_fps, seq_start_tc_frame, drop_frame)
            })
            .collect();
        Self {
            index: fallback_index,
            name: track.name.clone(),
            kind: track.kind,
            enabled: track.enabled,
            locked: track.locked,
            muted: track.muted,
            solo: track.solo,
            audio_channels: if track.kind == TrackKind::Audio {
                track.audio_channels
            } else {
                0
            },
            output_bus_id: track.output_bus_id.clone(),
            clips,
            transitions,
            markers,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineSubtitleCueInspection {
    pub id: String,
    pub start_frame: i64,
    pub end_frame: i64,
    pub start_sec: f64,
    pub end_sec: f64,
    pub start_tc: String,
    pub end_tc: String,
    pub text: String,
    pub enabled: bool,
}

impl TimelineSubtitleCueInspection {
    fn from_cue(
        cue: &SubtitleCue,
        seq_fps: Rational,
        seq_start_tc_frame: i64,
        drop_frame: Option<bool>,
    ) -> Self {
        Self {
            id: cue.id.clone(),
            start_frame: cue.start_frame,
            end_frame: cue.end_frame,
            start_sec: frames_to_sec(cue.start_frame, seq_fps),
            end_sec: frames_to_sec(cue.end_frame, seq_fps),
            start_tc: frames_to_timecode_with_df(
                seq_start_tc_frame.saturating_add(cue.start_frame),
                seq_fps,
                drop_frame,
            ),
            end_tc: frames_to_timecode_with_df(
                seq_start_tc_frame.saturating_add(cue.end_frame),
                seq_fps,
                drop_frame,
            ),
            text: cue.text.clone(),
            enabled: cue.enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineSubtitleTrackInspection {
    pub index: usize,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub enabled: bool,
    pub cues: Vec<TimelineSubtitleCueInspection>,
}

impl TimelineSubtitleTrackInspection {
    fn from_track(
        track: &SubtitleTrack,
        seq_fps: Rational,
        seq_start_tc_frame: i64,
        drop_frame: Option<bool>,
    ) -> Self {
        Self {
            index: track.index,
            name: track.name.clone(),
            language: track.language.clone(),
            enabled: track.enabled,
            cues: track
                .cues
                .iter()
                .map(|c| {
                    TimelineSubtitleCueInspection::from_cue(
                        c,
                        seq_fps,
                        seq_start_tc_frame,
                        drop_frame,
                    )
                })
                .collect(),
        }
    }
}

/// Clip-by-clip timeline structure of a sequence, designed for both agent consumption
/// (`nle-convert inspect --timeline --json`) and human-readable CLI inspection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineInspection {
    pub id: String,
    pub name: String,
    pub kind: SequenceKind,
    pub width: u32,
    pub height: u32,
    pub fps: String,
    pub fps_value: f64,
    pub start_tc: String,
    pub start_tc_frame: i64,
    pub duration_frames: i64,
    pub duration_sec: f64,
    pub duration_tc: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_buses: Vec<AudioBus>,
    pub video_tracks: Vec<TimelineTrackInspection>,
    pub audio_tracks: Vec<TimelineTrackInspection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitle_tracks: Vec<TimelineSubtitleTrackInspection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<TimelineMarkerInspection>,
}

impl TimelineInspection {
    /// Build a clip-by-clip `TimelineInspection` for a single sequence.
    pub fn from_sequence(
        seq: &Sequence,
        assets_by_id: &HashMap<&str, &MediaAsset>,
        assets_by_path: &HashMap<&str, &MediaAsset>,
    ) -> Self {
        let dur = seq.computed_duration_frames();
        let fps = seq.frame_rate;
        let drop_frame = seq.drop_frame();
        let v_zero_based = seq.video_tracks.iter().any(|t| t.index == 0);
        let video_tracks = seq
            .video_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let idx = if v_zero_based { t.index + 1 } else { t.index.max(i + 1) };
                TimelineTrackInspection::from_track(
                    t,
                    idx,
                    fps,
                    seq.start_tc_frame,
                    drop_frame,
                    assets_by_id,
                    assets_by_path,
                )
            })
            .collect();
        let a_zero_based = seq.audio_tracks.iter().any(|t| t.index == 0);
        let audio_tracks = seq
            .audio_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let idx = if a_zero_based { t.index + 1 } else { t.index.max(i + 1) };
                TimelineTrackInspection::from_track(
                    t,
                    idx,
                    fps,
                    seq.start_tc_frame,
                    drop_frame,
                    assets_by_id,
                    assets_by_path,
                )
            })
            .collect();
        let subtitle_tracks = seq
            .subtitle_tracks
            .iter()
            .map(|st| {
                TimelineSubtitleTrackInspection::from_track(st, fps, seq.start_tc_frame, drop_frame)
            })
            .collect();
        let markers = seq
            .markers
            .iter()
            .map(|m| TimelineMarkerInspection::from_marker(m, fps, seq.start_tc_frame, drop_frame))
            .collect();
        Self {
            id: seq.id.clone(),
            name: seq.name.clone(),
            kind: seq.kind,
            width: seq.width,
            height: seq.height,
            fps: fps.to_string(),
            fps_value: round3(fps.as_f64()),
            start_tc: frames_to_timecode_with_df(seq.start_tc_frame, fps, drop_frame),
            start_tc_frame: seq.start_tc_frame,
            duration_frames: dur,
            duration_sec: frames_to_sec(dur, fps),
            duration_tc: frames_to_timecode_with_df(dur, fps, drop_frame),
            audio_buses: seq.audio_buses.clone(),
            video_tracks,
            audio_tracks,
            subtitle_tracks,
            markers,
        }
    }

    /// Build clip-by-clip timeline inspections for all sequences in `project`
    /// (or only those matching `selected_sequence_ids` when non-empty).
    pub fn from_project(project: &Project, selected_sequence_ids: &[String]) -> Vec<Self> {
        let assets_by_id: HashMap<&str, &MediaAsset> = project
            .media_assets
            .iter()
            .map(|a| (a.id.as_str(), a))
            .collect();
        let assets_by_path: HashMap<&str, &MediaAsset> = project
            .media_assets
            .iter()
            .filter(|a| !a.path.is_empty())
            .map(|a| (a.path.as_str(), a))
            .collect();

        project
            .sequences
            .iter()
            .filter(|seq| {
                selected_sequence_ids.is_empty()
                    || selected_sequence_ids.iter().any(|id| id == &seq.id)
            })
            .map(|seq| Self::from_sequence(seq, &assets_by_id, &assets_by_path))
            .collect()
    }
}

/// Pre-normalized relink rule so prefix normalization happens once per rule rather than once per clip/asset.
struct NormalizedRelinkRule<'a> {
    base_len: usize,
    base_lower: String,
    is_root: bool,
    to_raw: &'a str,
    to_clean: &'a str,
    to_uses_backslash: bool,
}

impl<'a> NormalizedRelinkRule<'a> {
    fn from_rule(rule: &'a PathRelinkRule) -> Option<Self> {
        let from_trimmed = rule.from_prefix.trim();
        if from_trimmed.is_empty() {
            return None;
        }
        let norm_from = from_trimmed.replace('\\', "/");
        let base = norm_from.trim_end_matches('/');
        let is_root = base.is_empty();
        let base_lower = base.to_ascii_lowercase();
        let to_raw = rule.to_prefix.trim();
        let to_uses_backslash = to_raw.contains('\\') && !to_raw.contains('/');
        let to_clean = to_raw.trim_end_matches(['/', '\\']);
        Some(Self {
            base_len: base.len(),
            base_lower,
            is_root,
            to_raw,
            to_clean,
            to_uses_backslash,
        })
    }

    fn match_tail<'p>(&self, norm_path: &'p str, norm_path_lower: &str) -> Option<&'p str> {
        if self.is_root {
            return norm_path.starts_with('/').then_some(norm_path);
        }
        if !norm_path_lower.starts_with(&self.base_lower) {
            return None;
        }
        let rest = &norm_path[self.base_len..];
        if rest.is_empty() || rest.starts_with('/') {
            Some(rest)
        } else {
            None
        }
    }

    fn format_rewritten(&self, tail: &str) -> String {
        let formatted_tail = if self.to_uses_backslash {
            std::borrow::Cow::Owned(tail.replace('/', "\\"))
        } else {
            std::borrow::Cow::Borrowed(tail)
        };
        if self.to_clean.is_empty() {
            if !formatted_tail.is_empty() {
                formatted_tail.into_owned()
            } else {
                self.to_raw.to_string()
            }
        } else {
            format!("{}{}", self.to_clean, formatted_tail)
        }
    }
}

/// Preview how `path` would be rewritten by the first matching rule in `rules`, ignoring rule target.
/// Returns `Some(rewritten_path)` if any rule matches, or `None` otherwise.
pub fn preview_relink_path(path: &str, rules: &[PathRelinkRule]) -> Option<String> {
    if path.is_empty() || rules.is_empty() {
        return None;
    }
    let norm_path = path.replace('\\', "/");
    let norm_path_lower = norm_path.to_ascii_lowercase();
    for rule in rules {
        let Some(nr) = NormalizedRelinkRule::from_rule(rule) else {
            continue;
        };
        if let Some(tail) = nr.match_tail(&norm_path, &norm_path_lower) {
            return Some(nr.format_rewritten(tail));
        }
    }
    None
}

/// Preview how a primary/HiRes (`is_proxy = false`) or proxy (`is_proxy = true`) path would be
/// rewritten by the first matching rule in `rules` whose [`RelinkTarget`] applies to that path kind.
pub fn preview_relink_path_for_target(
    path: &str,
    rules: &[PathRelinkRule],
    is_proxy: bool,
) -> Option<String> {
    if path.is_empty() || rules.is_empty() {
        return None;
    }
    let norm_path = path.replace('\\', "/");
    let norm_path_lower = norm_path.to_ascii_lowercase();
    for rule in rules {
        if !rule.target.applies_to(is_proxy) {
            continue;
        }
        let Some(nr) = NormalizedRelinkRule::from_rule(rule) else {
            continue;
        };
        if let Some(tail) = nr.match_tail(&norm_path, &norm_path_lower) {
            return Some(nr.format_rewritten(tail));
        }
    }
    None
}

/// Apply path prefix relinking rules to all media references in a project clone.
/// Matches prefixes case-insensitively on directory boundaries with normalized `/` / `\`
/// separators so Windows and POSIX paths relink reliably across platforms, respecting each
/// rule's [`RelinkTarget`] (`All`, `HiRes`, or `Proxy`).
pub fn apply_relink_rules(project: &mut Project, rules: &[PathRelinkRule]) {
    let hires_rules: Vec<NormalizedRelinkRule<'_>> = rules
        .iter()
        .filter(|r| r.target.applies_to_hires())
        .filter_map(NormalizedRelinkRule::from_rule)
        .collect();
    let proxy_rules: Vec<NormalizedRelinkRule<'_>> = rules
        .iter()
        .filter(|r| r.target.applies_to_proxy())
        .filter_map(NormalizedRelinkRule::from_rule)
        .collect();
    if hires_rules.is_empty() && proxy_rules.is_empty() {
        return;
    }
    let rewrite_with = |path: &mut String, active: &[NormalizedRelinkRule<'_>]| {
        if path.is_empty() || active.is_empty() {
            return;
        }
        let norm_path = path.replace('\\', "/");
        let norm_path_lower = norm_path.to_ascii_lowercase();
        for nr in active {
            if let Some(tail) = nr.match_tail(&norm_path, &norm_path_lower) {
                *path = nr.format_rewritten(tail);
                break;
            }
        }
    };
    for asset in &mut project.media_assets {
        rewrite_with(&mut asset.path, &hires_rules);
        if let Some(ref mut proxy) = asset.proxy_path {
            rewrite_with(proxy, &proxy_rules);
        }
    }
    if !hires_rules.is_empty() {
        for bin in &mut project.bins {
            for p in &mut bin.media_paths {
                rewrite_with(p, &hires_rules);
            }
        }
        for seq in &mut project.sequences {
            for track in seq
                .video_tracks
                .iter_mut()
                .chain(seq.audio_tracks.iter_mut())
            {
                for clip in &mut track.clips {
                    rewrite_with(&mut clip.media_path, &hires_rules);
                }
            }
        }
    }
}

/// Count how many non-empty primary/HiRes media asset paths in `project` match at least one active
/// relink rule targeting HiRes media. Returns `(matched_count, total_non_empty_paths)`.
pub fn count_matching_relink_rules(project: &Project, rules: &[PathRelinkRule]) -> (usize, usize) {
    count_matching_relink_rules_for_target(project, rules, false)
}

/// Count how many non-empty HiRes (`is_proxy = false`) or Proxy (`is_proxy = true`) paths in
/// `project` match at least one active relink rule targeting that kind.
pub fn count_matching_relink_rules_for_target(
    project: &Project,
    rules: &[PathRelinkRule],
    is_proxy: bool,
) -> (usize, usize) {
    let paths: Vec<&str> = if is_proxy {
        project
            .media_assets
            .iter()
            .filter_map(|a| a.proxy_path.as_deref())
            .filter(|p| !p.trim().is_empty())
            .collect()
    } else {
        project
            .media_assets
            .iter()
            .map(|a| a.path.as_str())
            .filter(|p| !p.is_empty())
            .collect()
    };
    let total = paths.len();
    let normalized: Vec<NormalizedRelinkRule<'_>> = rules
        .iter()
        .filter(|r| r.target.applies_to(is_proxy))
        .filter_map(NormalizedRelinkRule::from_rule)
        .collect();
    if normalized.is_empty() {
        return (0, total);
    }
    let matched = paths
        .iter()
        .filter(|p| {
            let norm = p.replace('\\', "/");
            let norm_lower = norm.to_ascii_lowercase();
            normalized
                .iter()
                .any(|nr| nr.match_tail(&norm, &norm_lower).is_some())
        })
        .count();
    (matched, total)
}

/// Suggest the most useful common directory prefix across attached proxy paths from an
/// already-computed `ProjectInspection` without performing any filesystem `stat()` calls.
pub fn detect_common_proxy_prefix_from_inspection(inspection: &ProjectInspection) -> Option<String> {
    let non_empty: Vec<&str> = inspection
        .media_preview
        .iter()
        .filter_map(|m| m.proxy_path.as_deref())
        .filter(|p| !p.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return None;
    }
    let missing: Vec<&str> = inspection
        .media_preview
        .iter()
        .filter(|m| !m.proxy_exists_on_disk)
        .filter_map(|m| m.proxy_path.as_deref())
        .filter(|p| !p.trim().is_empty())
        .collect();
    let candidates = if missing.is_empty() {
        &non_empty
    } else {
        &missing
    };
    detect_common_prefix_from_paths(candidates)
}

/// Suggest the most useful common directory prefix from an already-computed `ProjectInspection`
/// without performing any filesystem `stat()` calls.
pub fn detect_common_media_prefix_from_inspection(inspection: &ProjectInspection) -> Option<String> {
    let non_empty: Vec<&str> = inspection
        .media_preview
        .iter()
        .map(|m| m.path.as_str())
        .filter(|p| !p.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return None;
    }
    let missing: Vec<&str> = inspection
        .media_preview
        .iter()
        .filter(|m| !m.exists_on_disk && !m.path.trim().is_empty())
        .map(|m| m.path.as_str())
        .collect();
    let candidates = if missing.is_empty() {
        &non_empty
    } else {
        &missing
    };
    detect_common_prefix_from_paths(candidates)
}

/// Suggest the most useful common directory prefix across a project's missing media paths
/// (or all media paths if none are missing), preserving POSIX `/` vs Windows `\` style.
pub fn detect_common_media_prefix(project: &Project) -> Option<String> {
    let non_empty: Vec<&str> = project
        .media_assets
        .iter()
        .map(|a| a.path.as_str())
        .filter(|p| !p.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return None;
    }

    let missing: Vec<&str> = non_empty
        .iter()
        .copied()
        .filter(|p| !Path::new(p).exists())
        .collect();
    let candidates = if missing.is_empty() {
        &non_empty
    } else {
        &missing
    };
    detect_common_prefix_from_paths(candidates)
}

fn detect_common_prefix_from_paths(candidates: &[&str]) -> Option<String> {
    // (uses_backslash, is_posix_abs, is_unc, segments)
    let dir_of = |raw: &str| -> (bool, bool, bool, Vec<String>) {
        let uses_bs = raw.contains('\\') && !raw.contains('/');
        let norm = raw.replace('\\', "/");
        let is_unc = norm.starts_with("//");
        let is_posix_abs = !is_unc && norm.starts_with('/');
        let trimmed = norm.trim_end_matches('/');
        let parent = match trimmed.rfind('/') {
            Some(idx) if idx > 0 => &trimmed[..idx],
            _ => "",
        };
        let segs: Vec<String> = parent
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        (uses_bs, is_posix_abs, is_unc, segs)
    };

    let format_prefix = |segs: &[String], uses_bs: bool, is_posix_abs: bool, is_unc: bool| -> String {
        let sep = if uses_bs { "\\" } else { "/" };
        let joined = segs.join(sep);
        if is_unc {
            if uses_bs {
                format!("\\\\{joined}")
            } else {
                format!("//{joined}")
            }
        } else if is_posix_abs && !uses_bs {
            format!("/{joined}")
        } else {
            joined
        }
    };

    let parsed: Vec<(bool, bool, bool, Vec<String>)> =
        candidates.iter().map(|p| dir_of(p)).collect();
    let first = parsed.iter().find(|(_, _, _, segs)| !segs.is_empty())?;
    let uses_bs = parsed.iter().filter(|(b, _, _, _)| *b).count() * 2 > parsed.len();
    let is_unc = first.2;
    let is_posix_abs = first.1 && !uses_bs;

    let mut common_len = first.3.len();
    for (_, _, _, segs) in &parsed {
        if segs.is_empty() {
            common_len = 0;
            break;
        }
        let mut i = 0;
        let max_i = common_len.min(segs.len());
        while i < max_i && first.3[i].eq_ignore_ascii_case(&segs[i]) {
            i += 1;
        }
        common_len = i;
    }

    let chosen_segs: Vec<String> = if common_len > 0 {
        first.3[..common_len].to_vec()
    } else {
        // Fallback when media spans multiple drives/roots: pick the most common root prefix (up to 2 segments).
        // Use BTreeMap so ties break deterministically by lexicographic key across runs.
        let mut counts: std::collections::BTreeMap<String, (usize, Vec<String>, bool, bool, bool)> =
            std::collections::BTreeMap::new();
        for (bs, abs, unc, segs) in &parsed {
            if segs.is_empty() {
                continue;
            }
            let take = segs.len().min(2);
            let slice = segs[..take].to_vec();
            let key = slice
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join("/");
            let entry = counts
                .entry(key)
                .or_insert_with(|| (0, slice, *bs, *abs, *unc));
            entry.0 += 1;
        }
        let best = counts
            .into_iter()
            .max_by(|(ka, va), (kb, vb)| va.0.cmp(&vb.0).then_with(|| kb.cmp(ka)))
            .map(|(_, v)| v)?;
        return Some(format_prefix(&best.1, best.2, best.3, best.4));
    };

    if chosen_segs.is_empty() {
        return None;
    }
    Some(format_prefix(&chosen_segs, uses_bs, is_posix_abs, is_unc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AlphaMode, DataLevels, MediaAsset, MediaKind};
    use crate::time::Rational;
    use std::collections::BTreeMap;

    #[test]
    fn relink_rules_handle_mixed_separators_and_case() {
        let mut project = Project {
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Clip.mov".into(),
                path: "D:/Media/Shoot/Clip.mov".into(),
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
                audio_sample_rate: 48000,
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

        apply_relink_rules(
            &mut project,
            &[PathRelinkRule::new(r"d:\Media", "/Volumes/RAID/Media")],
        );
        assert_eq!(
            project.media_assets[0].path,
            "/Volumes/RAID/Media/Shoot/Clip.mov"
        );

        apply_relink_rules(
            &mut project,
            &[PathRelinkRule::new("/Volumes/RAID/Media", r"E:\Edit\Media")],
        );
        assert_eq!(
            project.media_assets[0].path,
            r"E:\Edit\Media\Shoot\Clip.mov"
        );

        // Must NOT partially match sibling directories sharing a string prefix
        let mut sibling = Project {
            media_assets: vec![MediaAsset {
                path: "/Volumes/MediaBackup/Clip.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                ..project.media_assets[0].clone()
            }],
            ..Default::default()
        };
        let rules = [PathRelinkRule::new("/Volumes/Media/", "/Volumes/RAID")];
        assert_eq!(count_matching_relink_rules(&sibling, &rules), (0, 1));
        apply_relink_rules(&mut sibling, &rules);
        assert_eq!(
            sibling.media_assets[0].path,
            "/Volumes/MediaBackup/Clip.mov"
        );

        // Mismatched trailing slashes should join cleanly with a single separator
        sibling.media_assets[0].path = "/Volumes/Media/Clip.mov".into();
        apply_relink_rules(&mut sibling, &rules);
        assert_eq!(sibling.media_assets[0].path, "/Volumes/RAID/Clip.mov");
    }

    #[test]
    fn relink_rules_respect_hires_proxy_and_all_targets() {
        let mut project = Project {
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Shot01".into(),
                path: "/Volumes/NAS/Media/Clip01.mov".into(),
                proxy_path: Some("/Volumes/NAS/Media/Clip01.mov".into()),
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

        // Proxy-only rule must rewrite ONLY proxy_path and leave HiRes path untouched
        let proxy_only = [PathRelinkRule::with_target(
            "/Volumes/NAS/Media",
            "/Users/editor/LocalProxies",
            RelinkTarget::Proxy,
        )];
        assert_eq!(count_matching_relink_rules_for_target(&project, &proxy_only, false), (0, 1));
        assert_eq!(count_matching_relink_rules_for_target(&project, &proxy_only, true), (1, 1));
        apply_relink_rules(&mut project, &proxy_only);
        assert_eq!(project.media_assets[0].path, "/Volumes/NAS/Media/Clip01.mov");
        assert_eq!(
            project.media_assets[0].proxy_path.as_deref(),
            Some("/Users/editor/LocalProxies/Clip01.mov")
        );

        // HiRes-only rule must rewrite ONLY asset.path and leave proxy_path untouched
        let hires_only = [PathRelinkRule::with_target(
            "/Volumes/NAS/Media",
            "/Volumes/RAID/HiRes",
            RelinkTarget::HiRes,
        )];
        apply_relink_rules(&mut project, &hires_only);
        assert_eq!(project.media_assets[0].path, "/Volumes/RAID/HiRes/Clip01.mov");
        assert_eq!(
            project.media_assets[0].proxy_path.as_deref(),
            Some("/Users/editor/LocalProxies/Clip01.mov")
        );
    }

    #[test]
    fn detects_common_media_prefix_for_posix_and_windows_paths() {
        let mk_asset = |id: &str, path: &str| MediaAsset {
            id: id.into(),
            name: id.into(),
            path: path.into(),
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
        };

        let win_proj = Project {
            media_assets: vec![
                mk_asset("a", r"D:\Project_Alpha\CamA\Clip01.mov"),
                mk_asset("b", r"D:\Project_Alpha\CamB\Clip02.mov"),
            ],
            ..Default::default()
        };
        assert_eq!(
            detect_common_media_prefix(&win_proj).as_deref(),
            Some(r"D:\Project_Alpha")
        );

        let posix_proj = Project {
            media_assets: vec![
                mk_asset("a", "/Volumes/NonExistentRaid/Day1/A001.mov"),
                mk_asset("b", "/Volumes/NonExistentRaid/Day2/B002.mov"),
            ],
            ..Default::default()
        };
        assert_eq!(
            detect_common_media_prefix(&posix_proj).as_deref(),
            Some("/Volumes/NonExistentRaid")
        );

        let (matched, total) = count_matching_relink_rules(
            &posix_proj,
            &[PathRelinkRule::new("/volumes/nonexistentraid", "/Volumes/Local")],
        );
        assert_eq!((matched, total), (2, 2));
    }

    #[test]
    fn builds_clip_by_clip_timeline_inspection_with_source_tc_and_filtering() {
        use crate::model::{MarkerScope, TitleData, TitleKind};

        let project = Project {
            name: "Edit Review".into(),
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "A001.mov".into(),
                path: "/shoot/A001.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
                source_tc_frame: 90_000, // 01:00:00:00
                source_tc_string: "01:00:00:00".into(),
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
            sequences: vec![
                Sequence {
                    id: "seq-1".into(),
                    name: "Main Cut".into(),
                    kind: SequenceKind::Timeline,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 200,
                    start_tc_frame: 90_000, // 01:00:00:00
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
                        clips: vec![
                            Clip {
                                id: "c2".into(),
                                name: "Lower Third".into(),
                                source_kind: ClipSourceKind::Title,
                                start_frame: 100,
                                end_frame: 175,
                                source_fps: Rational::FPS_25,
                                title_data: Some(TitleData {
                                    text: "Host Name".into(),
                                    kind: TitleKind::Basic,
                                    style: Default::default(),
                                }),
                                ..Default::default()
                            },
                            Clip {
                                id: "c1".into(),
                                name: "A001.mov".into(),
                                media_id: "m1".into(),
                                media_path: "/shoot/A001.mov".into(),
                                source_kind: ClipSourceKind::Media,
                                start_frame: 0,
                                end_frame: 100,
                                source_in_frame: 25,
                                source_out_frame: 125,
                                source_fps: Rational::FPS_25,
                                speed_percent: 50.0,
                                ..Default::default()
                            },
                        ],
                        transitions: vec![Transition {
                            name: "Cross Dissolve".into(),
                            effect_id: "AE.ADBE Cross Dissolve".into(),
                            start_frame: 90,
                            end_frame: 110,
                            alignment: "center".into(),
                            ..Default::default()
                        }],
                        markers: Vec::new(),
                    }],
                    audio_tracks: Vec::new(),
                    subtitle_tracks: vec![SubtitleTrack {
                        index: 1,
                        name: "English".into(),
                        language: Some("en".into()),
                        enabled: true,
                        locked: false,
                        style: Default::default(),
                        cues: vec![SubtitleCue {
                            id: "sub-1".into(),
                            start_frame: 25,
                            end_frame: 75,
                            text: "Hello world".into(),
                            enabled: true,
                            style_override: None,
                        }],
                    }],
                    audio_buses: Vec::new(),
                    markers: vec![Marker {
                        frame: 50,
                        duration_frames: 0,
                        name: "B-roll beat".into(),
                        comment: "Insert office wide".into(),
                        color: "green".into(),
                        scope: MarkerScope::Sequence,
                        ..Default::default()
                    }],
                    metadata: BTreeMap::new(),
                },
                Sequence {
                    id: "seq-2".into(),
                    name: "Other".into(),
                    kind: SequenceKind::Timeline,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 50,
                    start_tc_frame: 0,
                    mark_in: None,
                    mark_out: None,
                    video_tracks: Vec::new(),
                    audio_tracks: Vec::new(),
                    subtitle_tracks: Vec::new(),
                    audio_buses: Vec::new(),
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                },
            ],
            ..Default::default()
        };

        let all = TimelineInspection::from_project(&project, &[]);
        assert_eq!(all.len(), 2);

        let filtered = TimelineInspection::from_project(&project, &["seq-1".into()]);
        assert_eq!(filtered.len(), 1);
        let tl = &filtered[0];
        assert_eq!(tl.name, "Main Cut");
        assert_eq!(tl.start_tc, "01:00:00:00");
        assert_eq!(tl.duration_sec, 8.0);
        // Clips should be sorted chronologically (c1 before c2)
        let clips = &tl.video_tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].id, "c1");
        assert_eq!(clips[0].start_tc, "01:00:00:00");
        assert_eq!(clips[0].end_tc, "01:00:04:00");
        assert_eq!(clips[0].source_in_tc.as_deref(), Some("01:00:01:00"));
        assert_eq!(clips[0].source_out_tc.as_deref(), Some("01:00:05:00"));
        assert_eq!(clips[0].speed_percent, Some(50.0));
        assert_eq!(clips[1].id, "c2");
        assert_eq!(clips[1].title_text.as_deref(), Some("Host Name"));
        assert!(clips[1].source_in_tc.is_none());
        assert_eq!(tl.video_tracks[0].transitions.len(), 1);
        assert_eq!(tl.subtitle_tracks[0].cues[0].text, "Hello world");
        assert_eq!(tl.markers[0].tc, "01:00:02:00");
    }

    #[test]
    fn detect_common_prefix_preserves_windows_unc_root() {
        let paths = vec![
            r"\\nas01\PostProd\ShowA\CamA\A001.mov",
            r"\\nas01\PostProd\ShowA\CamB\B001.mov",
        ];
        let prefix = detect_common_prefix_from_paths(&paths).expect("unc prefix");
        assert_eq!(prefix, r"\\nas01\PostProd\ShowA");
    }

    #[test]
    fn clip_markers_offset_from_clip_start_and_prefix_ties_are_deterministic() {
        use crate::model::MarkerScope;

        let clip = Clip {
            id: "c-mk".into(),
            name: "Shot.mov".into(),
            start_frame: 100, // 00:00:04:00
            end_frame: 200,
            source_fps: Rational::FPS_25,
            markers: vec![Marker {
                frame: 25, // +1s into clip -> timeline frame 125 (01:00:05:00)
                duration_frames: 0,
                name: "ClipBeat".into(),
                comment: String::new(),
                color: "blue".into(),
                scope: MarkerScope::Clip,
                ..Default::default()
            }],
            ..Default::default()
        };
        let seq = Sequence {
            id: "seq-mk".into(),
            name: "MarkerSeq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
            start_tc_frame: 90_000, // 01:00:00:00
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
                clips: vec![clip],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let proj = Project {
            sequences: vec![seq],
            ..Default::default()
        };
        let inspected = TimelineInspection::from_project(&proj, &[]);
        let mk = &inspected[0].video_tracks[0].clips[0].markers[0];
        assert_eq!(mk.frame, 25);
        assert_eq!(mk.tc, "01:00:05:00");

        // Equal-count multi-root tie must break deterministically regardless of input order
        let p1 = detect_common_prefix_from_paths(&[
            "/Volumes/DriveB/Clip1.mov",
            "/Volumes/DriveA/Clip2.mov",
        ]);
        let p2 = detect_common_prefix_from_paths(&[
            "/Volumes/DriveA/Clip2.mov",
            "/Volumes/DriveB/Clip1.mov",
        ]);
        assert_eq!(p1, p2);
    }

    #[test]
    fn mixed_fps_asset_source_tc_is_converted_to_clip_source_fps() {
        let asset = MediaAsset {
            id: "a1".into(),
            name: "Camera50p.mov".into(),
            path: "/media/Camera50p.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 500,
            source_tc_frame: 180_000, // 01:00:00:00 @ 50fps
            source_tc_string: "01:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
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
        };
        let audio_clip = Clip {
            name: "Camera50p.mov".into(),
            media_id: "a1".into(),
            media_path: "/media/Camera50p.mov".into(),
            start_frame: 0,
            end_frame: 25,
            source_in_frame: 25,  // +1s @ 25fps
            source_out_frame: 50, // +2s @ 25fps
            source_fps: Rational::FPS_25,
            ..Default::default()
        };
        let seq = Sequence {
            id: "seq-mixed-tc".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 25,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
            audio_tracks: vec![Track {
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
                clips: vec![audio_clip],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let proj = Project {
            media_assets: vec![asset],
            sequences: vec![seq],
            ..Default::default()
        };
        let inspected = TimelineInspection::from_project(&proj, &[]);
        let c = &inspected[0].audio_tracks[0].clips[0];
        assert_eq!(c.source_in_tc.as_deref(), Some("01:00:01:00"));
        assert_eq!(c.source_out_tc.as_deref(), Some("01:00:02:00"));
    }
}
