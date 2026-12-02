use crate::time::{Anchor, FpsSpec, ResolutionSpec, TimeValue};
use nle_core::{TextAlignment, TextStyle, TitleKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn default_schema_version() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

fn default_start_tc() -> String {
    "01:00:00:00".to_string()
}

fn default_still_duration() -> f64 {
    5.0
}

fn default_fps_auto() -> FpsSpec {
    FpsSpec::String("auto".to_string())
}

fn default_res_auto() -> ResolutionSpec {
    ResolutionSpec::String("auto".to_string())
}

fn default_max_chars() -> usize {
    42
}

fn default_max_lines() -> usize {
    2
}

fn default_duck_ramp() -> f64 {
    0.35
}

fn default_channels() -> u32 {
    2
}

/// Top-level declarative rough-cut / timeline specification compiled into `nle_core::Project`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DraftSpec {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// Optional base folder for resolving relative media/transcript paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_root: Option<String>,
    /// Bin layout mode (`"mirror_folders"`, `"flat"`, or explicit nested bin list).
    #[serde(default)]
    pub bins: BinConfig,
    /// Include all scanned/unplaced folder assets in project bins (default: `true`).
    #[serde(default = "default_true")]
    pub include_unused_media: bool,
    /// Optional per-asset metadata, transcript pairing, proxy, or interpret-footage overrides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media_annotations: Vec<MediaAnnotation>,
    /// Reusable synchronized multicam containers (`SequenceKind::MulticamClip`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub multicams: Vec<MulticamSpec>,
    /// Reusable compound clips / nested sequences (`SequenceKind::CompoundClip`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compounds: Vec<SequenceSpec>,
    /// Output editorial timelines (`SequenceKind::Timeline`).
    #[serde(default)]
    pub sequences: Vec<SequenceSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BinConfig {
    Mode(BinMode),
    Custom(Vec<BinSpec>),
}

impl Default for BinConfig {
    fn default() -> Self {
        Self::Mode(BinMode::MirrorFolders)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinMode {
    MirrorFolders,
    Flat,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequences: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<BinSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAnnotation {
    pub media: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps_override: Option<FpsSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_tc_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub par_override: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub good_take: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MulticamSyncMode {
    #[default]
    Timecode,
    Start,
    Offset,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MulticamSpec {
    pub id: String,
    pub name: String,
    #[serde(default = "default_fps_auto")]
    pub fps: FpsSpec,
    #[serde(default = "default_res_auto")]
    pub resolution: ResolutionSpec,
    #[serde(default)]
    pub sync: MulticamSyncMode,
    /// Angle name whose audio should stay active by default when cutting video angles
    /// (e.g. `"Master_WAV"`), or `"follow_video"` for audio-follows-video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_audio_angle: Option<String>,
    /// Optional transcript file (`.srt` or Whisper `.json`) synchronized to the multicam timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    pub angles: Vec<MulticamAngleSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MulticamAngleSpec {
    pub name: String,
    /// Single continuous media file for this angle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// Multiple spanned/stop-start media clips on this angle track.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<AngleClipSpec>,
    /// Explicit sync offset for this angle (applied on top of `sync` mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<TimeValue>,
    /// Include video stream from this angle (defaults to `true` for video/image media, `false` for audio-only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<bool>,
    /// Include audio stream from this angle (defaults to `true` when media has audio channels).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_channels: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AngleClipSpec {
    pub media: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "in")]
    pub source_in: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "out")]
    pub source_out: Option<TimeValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioBusSpec {
    pub id: String,
    pub name: String,
    #[serde(default = "default_channels")]
    pub channels: u32,
    #[serde(default)]
    pub is_main: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(default = "default_fps_auto")]
    pub fps: FpsSpec,
    #[serde(default = "default_res_auto")]
    pub resolution: ResolutionSpec,
    #[serde(default = "default_start_tc")]
    pub start_tc: String,
    #[serde(default = "default_still_duration")]
    pub default_still_duration: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_buses: Vec<AudioBusSpec>,
    /// Ergonomic sequential story track compiled to V1 + linked A1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spine: Vec<SpineItem>,
    /// Explicit video tracks (V1+ if `spine` is empty, or V2+ alongside `spine`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_tracks: Vec<VideoTrackSpec>,
    /// Explicit audio tracks (A1+ if `spine` is empty, or A2+ alongside `spine`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_tracks: Vec<AudioTrackSpec>,
    /// Subtitle / caption track(s) (accepts either a single object or an array).
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_one_or_many"
    )]
    pub subtitles: Vec<SubtitleTrackSpec>,
    /// Sequence-level timeline markers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<MarkerSpec>,
}

fn deserialize_one_or_many<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany<T> {
        One(T),
        Many(Vec<T>),
    }

    match Option::<OneOrMany<T>>::deserialize(deserializer)? {
        None => Ok(Vec::new()),
        Some(OneOrMany::One(x)) => Ok(vec![x]),
        Some(OneOrMany::Many(xs)) => Ok(xs),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SpineItem {
    Gap(GapItem),
    Clip(Box<SpineClipSpec>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GapItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub gap: TimeValue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MulticamAngleCut {
    /// Source time inside the multicam container where the video angle switches.
    pub at: TimeValue,
    pub angle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_angle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpineClipSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Media file relative path (mutually exclusive with `multicam` / `compound`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// Multicam container ID (mutually exclusive with `media` / `compound`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<String>,
    /// Compound clip ID (mutually exclusive with `media` / `multicam`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// Active camera angle name when `multicam` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
    /// Active audio angle name when `multicam` is set (`"follow_video"` or specific angle name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_angle: Option<String>,
    /// Optional multicam angle switch points within `[in, out]` (desugars into contiguous V1 cuts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<MulticamAngleCut>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "in")]
    pub source_in: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "out")]
    pub source_out: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeValue>,
    /// Include video on V1 (default `true` for video/image/multicam/compound, `false` for audio-only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<bool>,
    /// Include linked audio on A1 (default `true` when source has audio).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    /// J-cut / L-cut audio start offset relative to video cut (`< 0` = J-cut pre-lap, `> 0` = delayed audio).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_in_offset: Option<TimeValue>,
    /// J-cut / L-cut audio end offset relative to video cut (`> 0` = L-cut carry-over, `< 0` = early audio trim).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_out_offset: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<TransitionSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_transition_in: Option<TransitionSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<TransformSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_db: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<TimeValue>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<MarkerSpec>,
}

impl Default for SpineClipSpec {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            media: None,
            multicam: None,
            compound: None,
            angle: None,
            audio_angle: None,
            cuts: Vec::new(),
            source_in: None,
            source_out: None,
            duration: None,
            video: None,
            audio: None,
            audio_in_offset: None,
            audio_out_offset: None,
            transition_in: None,
            audio_transition_in: None,
            speed: None,
            transform: None,
            opacity: None,
            blend_mode: None,
            volume_db: None,
            pan: None,
            fade_in: None,
            fade_out: None,
            enabled: true,
            color: None,
            note: None,
            markers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoTrackSpec {
    /// 1-based track index (`1` = V1, `2` = V2, ...). Auto-assigned if omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub clips: Vec<VideoClipSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<MarkerSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoClipSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<TitleSpec>,
    #[serde(default)]
    pub adjustment: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
    /// Optional explicit timeline placement. If omitted, appends sequentially after the previous clip on this track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "in")]
    pub source_in: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "out")]
    pub source_out: Option<TimeValue>,
    /// If true and the source media has audio, also spawn a linked audio clip on the matching/next audio track.
    #[serde(default)]
    pub audio: bool,
    /// Optional explicit audio track index (1-based) when `audio: true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_track: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<TransformSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<TransitionSpec>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<MarkerSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioTrackSpec {
    /// 1-based track index (`1` = A1, `2` = A2, ...). Auto-assigned if omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Channel width (`1` = mono, `2` = stereo, `6` = 5.1). Defaults to `2`.
    #[serde(default = "default_channels")]
    pub channels: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub clips: Vec<AudioClipSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<MarkerSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioClipSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_angle: Option<String>,
    /// Optional 1-based source channel index for extracting a single mono channel from poly-WAV / MXF.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_channel: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "in")]
    pub source_in: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "out")]
    pub source_out: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_db: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_semitones: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<TimeValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<TransitionSpec>,
    /// Auto-duck this clip whenever clips are active on the named audio tracks (e.g. `["A1", "A2"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub duck_under_tracks: Vec<String>,
    /// Shorthand: duck under `A1` by this many dB (negative value, e.g. `-8.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck_under_spine_db: Option<f64>,
    /// Ducking attenuation in dB relative to `volume_db` (negative, e.g. `-8.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck_db: Option<f64>,
    /// Ramp time in seconds for ducking fades (default `0.35`).
    #[serde(default = "default_duck_ramp")]
    pub duck_ramp: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<MarkerSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    CrossDissolve,
    DipToBlack,
    DipToWhite,
    ConstantPower,
    ConstantGain,
    ExponentialFade,
}

impl TransitionKind {
    pub fn canonical_name_and_id(self) -> (&'static str, &'static str) {
        match self {
            Self::CrossDissolve => ("Cross Dissolve", "AE.ADBE Cross Dissolve"),
            Self::DipToBlack => ("Dip to Black", "AE.ADBE Dip to Black"),
            Self::DipToWhite => ("Dip to White", "AE.ADBE Dip to White"),
            Self::ConstantPower => ("Constant Power", "Constant Power"),
            Self::ConstantGain => ("Constant Gain", "Constant Gain"),
            Self::ExponentialFade => ("Exponential Fade", "Exponential Fade"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransitionSpec {
    pub kind: TransitionKind,
    pub duration: TimeValue,
    /// `"center"` (default), `"start"`, or `"end"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TransformSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_left: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_right: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_top: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_bottom: Option<f64>,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitlePreset {
    Center,
    LowerThird,
    UpperThird,
    ChapterCard,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TitleSpec {
    pub text: String,
    #[serde(default)]
    pub kind: TitleKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<TitlePreset>,
    #[serde(default)]
    pub style: TextStyle,
}

impl TitleSpec {
    pub fn resolved_style(&self) -> TextStyle {
        let mut s = self.style.clone();
        if let Some(preset) = self.preset {
            match preset {
                TitlePreset::Center => {
                    s.position_x.get_or_insert(0.5);
                    s.position_y.get_or_insert(0.5);
                    s.font_size.get_or_insert(96.0);
                }
                TitlePreset::LowerThird => {
                    s.position_x.get_or_insert(0.12);
                    s.position_y.get_or_insert(0.84);
                    s.font_size.get_or_insert(56.0);
                    if self.style.alignment == TextAlignment::Center {
                        s.alignment = TextAlignment::Left;
                    }
                }
                TitlePreset::UpperThird => {
                    s.position_x.get_or_insert(0.5);
                    s.position_y.get_or_insert(0.16);
                    s.font_size.get_or_insert(64.0);
                }
                TitlePreset::ChapterCard => {
                    s.position_x.get_or_insert(0.5);
                    s.position_y.get_or_insert(0.5);
                    s.font_size.get_or_insert(110.0);
                    s.shadow_enabled = true;
                }
            }
        }
        s
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleTrackSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub auto_from_transcripts: bool,
    #[serde(default = "default_max_chars")]
    pub max_chars_per_line: usize,
    #[serde(default = "default_max_lines")]
    pub max_lines: usize,
    #[serde(default, skip_serializing_if = "TextStyle::is_empty")]
    pub style: TextStyle,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<SubtitleCueSpec>,
}

impl Default for SubtitleTrackSpec {
    fn default() -> Self {
        Self {
            name: None,
            language: None,
            enabled: true,
            auto_from_transcripts: false,
            max_chars_per_line: default_max_chars(),
            max_lines: default_max_lines(),
            style: TextStyle::default(),
            cues: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleCueSpec {
    pub at: Anchor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeValue>,
    pub text: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkerSpec {
    pub at: Anchor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeValue>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}
