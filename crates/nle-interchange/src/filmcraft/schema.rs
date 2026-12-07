//! Serde representation of FilmCraft (`.fcproj`) project files (schema v1–v19+).
//!
//! FilmCraft stores projects as UTF-8 JSON with an explicit envelope:
//! ```json
//! {
//!   "format": "filmcraft.project",
//!   "schema_version": 19,
//!   "generator": "...",
//!   "project": { ... },
//!   "view": { ... }
//! }
//! ```
//! Legacy schema v1 files store the bare `project` object with `"version": 1`.
//! All timeline and media times are exact integer ticks at 254,016,000,000 ticks/sec
//! (`nle_core::ADOBE_TICKS_PER_SECOND`).

use nle_core::{BlendMode, EffectCategory, MarkerType, Rational, RetimeInterpolation};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

/// Envelope format identifier written by FilmCraft.
pub const FILMCRAFT_FORMAT_ID: &str = "filmcraft.project";

/// Latest FilmCraft `.fcproj` schema version targeted by this reader/writer.
pub const FILMCRAFT_SCHEMA_VERSION: u32 = 19;

/// Default tick duration of a still image (5 seconds).
pub const DEFAULT_STILL_TICKS: i64 = 5 * nle_core::ADOBE_TICKS_PER_SECOND;

/// Default audio transition duration (1 second).
pub const DEFAULT_AUDIO_TRANSITION_TICKS: i64 = nle_core::ADOBE_TICKS_PER_SECOND;

/// Envelope for schema v2+ `.fcproj` files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FcEnvelope {
    pub format: String,
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    pub project: FcProject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<FcProjectView>,
}

/// Optional UI view state stored beside the project in `.fcproj`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcProjectView {
    #[serde(default)]
    pub open_sequences: Vec<u64>,
    #[serde(default)]
    pub active_sequence: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcProject {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_colors: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_color_names: BTreeMap<String, String>,
    pub settings: FcProjectSettings,
    pub root: FcBin,
    pub items: BTreeMap<u64, FcProjectItem>,
    pub next_id: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub saved_media_paths: BTreeMap<u64, FcSavedMediaPaths>,
}

impl Default for FcProject {
    fn default() -> Self {
        Self {
            name: "Untitled".to_string(),
            custom_colors: Vec::new(),
            custom_color_names: BTreeMap::new(),
            settings: FcProjectSettings::default(),
            root: FcBin {
                id: 0,
                name: "Untitled".to_string(),
                children: Vec::new(),
            },
            items: BTreeMap::new(),
            next_id: 1,
            notes: String::new(),
            saved_media_paths: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcSavedMediaPaths {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcProjectSettings {
    pub renderer: String,
    pub video_display: String,
    pub audio_display_samples: bool,
    pub default_still_duration: i64,
    pub default_transition_duration_frames: i64,
    pub default_audio_transition_duration: i64,
    pub title_safe: (f64, f64),
    pub action_safe: (f64, f64),
    pub capture_format: String,
}

impl Default for FcProjectSettings {
    fn default() -> Self {
        Self {
            renderer: "FilmCraft GPU Acceleration (wgpu)".to_string(),
            video_display: "Timecode".to_string(),
            audio_display_samples: true,
            default_still_duration: DEFAULT_STILL_TICKS,
            default_transition_duration_frames: 24,
            default_audio_transition_duration: DEFAULT_AUDIO_TRANSITION_TICKS,
            title_safe: (20.0, 20.0),
            action_safe: (10.0, 10.0),
            capture_format: "DV".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FcBinEntry {
    Item(u64),
    Bin(FcBin),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcBin {
    pub id: u64,
    pub name: String,
    pub children: Vec<FcBinEntry>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct FcFrameRate {
    pub num: i64,
    pub den: i64,
}

impl Default for FcFrameRate {
    fn default() -> Self {
        Self {
            num: 24000,
            den: 1001,
        }
    }
}

impl FcFrameRate {
    pub fn to_rational(self) -> Rational {
        if self.num > 0 && self.den > 0 {
            Rational::new(self.num, self.den)
        } else {
            Rational::FPS_23_976
        }
    }

    pub fn from_rational(r: Rational) -> Self {
        if r.num > 0 && r.den > 0 {
            Self {
                num: r.num,
                den: r.den,
            }
        } else {
            Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcTimeRange {
    pub start: i64,
    pub duration: i64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcVec2 {
    pub x: f64,
    pub y: f64,
}

/// Deserialize a `Vec2` where `null` coordinates represent FilmCraft's `"auto"` (NaN) points.
fn deserialize_point_or_auto<'de, D: Deserializer<'de>>(d: D) -> Result<FcVec2, D::Error> {
    fn nan_if_null<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        Ok(Option::<f64>::deserialize(d)?.unwrap_or(f64::NAN))
    }
    #[derive(Deserialize)]
    struct RawPoint {
        #[serde(default, deserialize_with = "nan_if_null")]
        x: f64,
        #[serde(default, deserialize_with = "nan_if_null")]
        y: f64,
    }
    let p = RawPoint::deserialize(d)?;
    Ok(FcVec2 { x: p.x, y: p.y })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FcProjectItem {
    pub id: u64,
    pub name: String,
    #[serde(default = "default_label")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_label_color: Option<String>,
    pub kind: FcItemKind,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    #[serde(default)]
    pub created: u64,
}

fn default_label() -> String {
    "Iris".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FcItemKind {
    Media(Box<FcMediaClip>),
    Sequence(Box<FcSequence>),
    Script(serde_json::Value),
    Subclip {
        parent: u64,
        range: FcTimeRange,
        #[serde(default)]
        restrict_trims: bool,
    },
    AdjustmentLayer {
        width: u32,
        height: u32,
        rate: FcFrameRate,
        duration: i64,
    },
    Graphic {
        width: u32,
        height: u32,
        rate: FcFrameRate,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FcMediaRef {
    File { path: String },
    Generator(FcGenerator),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FcGenerator {
    BarsAndTone,
    ColorMatte { color: [f32; 4] },
    BlackVideo,
    TransparentVideo,
    CountingLeader,
    Demo(serde_json::Value),
    Tone { hz: f32, db: f32 },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcAudioChannelMap {
    pub format: String,
    pub clips: Vec<Vec<u16>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcInterpretation {
    pub frame_rate: Option<FcFrameRate>,
    pub par: Option<(u32, u32)>,
    pub ignore_alpha: bool,
    pub invert_alpha: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_channels: Option<FcAudioChannelMap>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FcMediaClip {
    pub media: FcMediaRef,
    pub info: FcMediaInfo,
    #[serde(default)]
    pub interpret: FcInterpretation,
    #[serde(default)]
    pub mark_in: Option<i64>,
    #[serde(default)]
    pub mark_out: Option<i64>,
    #[serde(default)]
    pub markers: Vec<FcMarker>,
    #[serde(default)]
    pub offline: bool,
    #[serde(default)]
    pub proxy: Option<FcMediaRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcColorInfo {
    pub matrix: String,
    pub transfer: String,
    pub primaries: String,
    pub range: String,
}

impl Default for FcColorInfo {
    fn default() -> Self {
        Self {
            matrix: "Bt709".to_string(),
            transfer: "Bt709".to_string(),
            primaries: "Bt709".to_string(),
            range: "Limited".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcVideoStreamInfo {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FcFrameRate,
    pub par: (u32, u32),
    pub codec: String,
    pub pixel_format: String,
    pub color: FcColorInfo,
    pub has_alpha: bool,
    pub bitrate: Option<u64>,
}

impl Default for FcVideoStreamInfo {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            frame_rate: FcFrameRate::default(),
            par: (1, 1),
            codec: String::new(),
            pixel_format: "YUV 4:2:0 8-bit".to_string(),
            color: FcColorInfo::default(),
            has_alpha: false,
            bitrate: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcAudioStreamInfo {
    pub sample_rate: u32,
    pub channels: u32,
    pub codec: String,
    pub bits_per_sample: Option<u32>,
}

impl Default for FcAudioStreamInfo {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            codec: "PCM".to_string(),
            bits_per_sample: Some(24),
        }
    }
}

/// Reads `audio_streams` from a list (schema v13+) or legacy single optional `audio` object (v1–v12).
fn deserialize_audio_streams<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<FcAudioStreamInfo>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Streams {
        Many(Vec<FcAudioStreamInfo>),
        One(Option<FcAudioStreamInfo>),
    }
    Ok(match Streams::deserialize(d)? {
        Streams::Many(v) => v,
        Streams::One(o) => o.into_iter().collect(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMediaInfo {
    pub name: String,
    pub kind: String,
    pub duration: i64,
    pub video: Option<FcVideoStreamInfo>,
    #[serde(
        default,
        alias = "audio",
        deserialize_with = "deserialize_audio_streams"
    )]
    pub audio_streams: Vec<FcAudioStreamInfo>,
    pub container: String,
    pub start_timecode: Option<i64>,
    pub file_size: Option<u64>,
}

impl Default for FcMediaInfo {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: "Movie".to_string(),
            duration: 0,
            video: None,
            audio_streams: Vec::new(),
            container: String::new(),
            start_timecode: None,
            file_size: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcColorPipeline {
    pub working: String,
    pub wide_gamut: bool,
    pub auto_tone_map: bool,
    pub hlg_sdr: String,
}

impl Default for FcColorPipeline {
    fn default() -> Self {
        Self {
            working: "Rec709".to_string(),
            wide_gamut: false,
            auto_tone_map: true,
            hlg_sdr: "Ootf".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcSequenceSettings {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FcFrameRate,
    pub par: (u32, u32),
    pub sample_rate: u32,
    pub drop_frame: bool,
    pub display: String,
    pub preset: String,
    pub audio_master: String,
    pub preview_codec: String,
    pub max_bit_depth: bool,
    pub max_render_quality: bool,
    pub working_space: String,
    pub color: FcColorPipeline,
}

impl Default for FcSequenceSettings {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            frame_rate: FcFrameRate::default(),
            par: (1, 1),
            sample_rate: 48_000,
            drop_frame: false,
            display: "Timecode".to_string(),
            preset: "HD 1080p 23.976".to_string(),
            audio_master: "Stereo".to_string(),
            preview_codec: "ProRes 422".to_string(),
            max_bit_depth: false,
            max_render_quality: false,
            working_space: "Rec. 709".to_string(),
            color: FcColorPipeline::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcSequence {
    pub settings: FcSequenceSettings,
    pub video_tracks: Vec<FcTrack>,
    pub audio_tracks: Vec<FcTrack>,
    pub markers: Vec<FcMarker>,
    pub mark_in: Option<i64>,
    pub mark_out: Option<i64>,
    pub work_area: Option<FcTimeRange>,
    pub start_timecode: i64,
    #[serde(default)]
    pub master_volume_db: f64,
    #[serde(default)]
    pub master_effects: Vec<FcEffectInstance>,
    #[serde(default)]
    pub master_mixer: FcMixerStrip,
    #[serde(default)]
    pub submix_tracks: Vec<FcTrack>,
    #[serde(default)]
    pub caption_tracks: Vec<FcCaptionTrack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<FcMulticamSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<FcMergedClip>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcTrackSend {
    pub target: u64,
    pub level_db: f64,
    pub pan: f64,
    pub pre_fader: bool,
    pub muted: bool,
}

impl Default for FcTrackSend {
    fn default() -> Self {
        Self {
            target: 0,
            level_db: 0.0,
            pan: 0.0,
            pre_fader: false,
            muted: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMixerStrip {
    pub mode: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub lanes: BTreeMap<String, FcParam>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<FcTrackSend>,
    pub output: Option<u64>,
    pub record_arm: bool,
    pub solo_safe: bool,
    pub input_map: String,
}

impl Default for FcMixerStrip {
    fn default() -> Self {
        Self {
            mode: "Read".to_string(),
            lanes: BTreeMap::new(),
            sends: Vec::new(),
            output: None,
            record_arm: false,
            solo_safe: false,
            input_map: "Stereo".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcTrack {
    pub id: u64,
    pub kind: String,
    pub name: String,
    pub items: Vec<FcTrackItem>,
    pub transitions: Vec<FcTransition>,
    pub locked: bool,
    pub sync_lock: bool,
    pub enabled: bool,
    pub muted: bool,
    pub solo: bool,
    pub channels: String,
    pub volume_db: f64,
    pub pan: f64,
    #[serde(default)]
    pub effects: Vec<FcEffectInstance>,
    #[serde(default)]
    pub mixer: FcMixerStrip,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Default for FcTrack {
    fn default() -> Self {
        Self {
            id: 0,
            kind: "Video".to_string(),
            name: String::new(),
            items: Vec::new(),
            transitions: Vec::new(),
            locked: false,
            sync_lock: true,
            enabled: true,
            muted: false,
            solo: false,
            channels: "Stereo".to_string(),
            volume_db: 0.0,
            pan: 0.0,
            effects: Vec::new(),
            mixer: FcMixerStrip::default(),
            label: None,
        }
    }
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

fn is_default_time_interp(v: &str) -> bool {
    v.is_empty() || v == "frameSampling"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcTrackItem {
    pub id: u64,
    pub item: u64,
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_label_color: Option<String>,
    pub start: i64,
    pub duration: i64,
    pub source_in: i64,
    pub speed: f64,
    #[serde(default)]
    pub reverse: bool,
    pub enabled: bool,
    #[serde(default)]
    pub link: Option<u64>,
    #[serde(default)]
    pub group: Option<u64>,
    pub effects: Vec<FcEffectInstance>,
    #[serde(default)]
    pub markers: Vec<FcMarker>,
    #[serde(default)]
    pub gain_db: f64,
    #[serde(default)]
    pub frame_hold: Option<i64>,
    #[serde(default)]
    pub scale_to_frame: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<FcMulticamSel>,
    #[serde(default, skip_serializing_if = "is_default_time_interp")]
    pub time_interpolation: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maintain_pitch: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_filters: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_channels: Vec<u16>,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub audio_stream: usize,
}

impl Default for FcTrackItem {
    fn default() -> Self {
        Self {
            id: 0,
            item: 0,
            name: String::new(),
            label: "Iris".to_string(),
            custom_label_color: None,
            start: 0,
            duration: 0,
            source_in: 0,
            speed: 1.0,
            reverse: false,
            enabled: true,
            link: None,
            group: None,
            effects: Vec::new(),
            markers: Vec::new(),
            gain_db: 0.0,
            frame_hold: None,
            scale_to_frame: false,
            multicam: None,
            time_interpolation: "frameSampling".to_string(),
            maintain_pitch: false,
            hold_filters: false,
            source_channels: Vec::new(),
            audio_stream: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcTransition {
    pub id: u64,
    pub effect: FcEffectInstance,
    pub start: i64,
    pub duration: i64,
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub align: String,
    #[serde(default)]
    pub reverse: bool,
}

impl Default for FcTransition {
    fn default() -> Self {
        Self {
            id: 0,
            effect: FcEffectInstance::default(),
            start: 0,
            duration: 0,
            from: None,
            to: None,
            align: "CenterAtCut".to_string(),
            reverse: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMarker {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_color: Option<String>,
    pub id: u64,
    pub start: i64,
    pub duration: i64,
    pub name: String,
    pub comment: String,
    pub kind: String,
    pub color: String,
}

impl Default for FcMarker {
    fn default() -> Self {
        Self {
            url: String::new(),
            author: String::new(),
            custom_color: None,
            id: 0,
            start: 0,
            duration: 0,
            name: String::new(),
            comment: String::new(),
            kind: "Comment".to_string(),
            color: "Green".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcLayerExtra {
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub uid: u64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcEffectInstance {
    pub effect: String,
    pub enabled: bool,
    pub params: BTreeMap<String, FcParam>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<FcMask>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub post_fader: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub essential: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Box<FcLayerExtra>>,
}

impl Default for FcEffectInstance {
    fn default() -> Self {
        Self {
            effect: String::new(),
            enabled: true,
            params: BTreeMap::new(),
            masks: Vec::new(),
            post_fader: false,
            essential: false,
            layer: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FcParamValue {
    Float(f64),
    Vec2(#[serde(deserialize_with = "deserialize_point_or_auto")] FcVec2),
    Color([f32; 4]),
    Bool(bool),
    Choice(u32),
    Text(String),
    Curve(Vec<[f32; 2]>),
    Path(FcMaskPath),
}

impl FcParamValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(v) if v.is_finite() => Some(*v),
            Self::Choice(c) => Some(*c as f64),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_choice(&self) -> Option<u32> {
        match self {
            Self::Choice(c) => Some(*c),
            _ => None,
        }
    }

    pub fn as_vec2(&self) -> Option<FcVec2> {
        match self {
            Self::Vec2(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_color(&self) -> Option<[f32; 4]> {
        match self {
            Self::Color(c) => Some(*c),
            _ => None,
        }
    }

    pub fn as_curve(&self) -> Option<&[[f32; 2]]> {
        match self {
            Self::Curve(c) => Some(c.as_slice()),
            _ => None,
        }
    }

    pub fn as_path(&self) -> Option<&FcMaskPath> {
        match self {
            Self::Path(p) => Some(p),
            _ => None,
        }
    }

    pub fn format_summary(&self) -> String {
        match self {
            Self::Float(v) => format!("{v:.4}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string(),
            Self::Vec2(v) => format!("{:.4},{:.4}", v.x, v.y),
            Self::Color(c) => format!("{:.4},{:.4},{:.4},{:.4}", c[0], c[1], c[2], c[3]),
            Self::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Self::Choice(c) => c.to_string(),
            Self::Text(s) => s.clone(),
            Self::Curve(pts) => format!("curve({})", pts.len()),
            Self::Path(p) => format!("path({})", p.vertices.len()),
        }
    }
}

fn default_influence() -> f64 {
    1.0 / 3.0
}

fn default_interp() -> String {
    "Linear".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FcKeyframe {
    pub time: i64,
    pub value: FcParamValue,
    #[serde(default = "default_interp")]
    pub interp: String,
    #[serde(default = "default_influence")]
    pub out_influence: f64,
    #[serde(default = "default_influence")]
    pub in_influence: f64,
}

impl FcKeyframe {
    pub fn linear(time: i64, value: FcParamValue) -> Self {
        Self {
            time,
            value,
            interp: "Linear".to_string(),
            out_influence: default_influence(),
            in_influence: default_influence(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FcParam {
    pub value: FcParamValue,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<FcKeyframe>,
}

impl FcParam {
    pub fn static_val(value: FcParamValue) -> Self {
        Self {
            value,
            keyframes: Vec::new(),
        }
    }

    pub fn is_animated(&self) -> bool {
        !self.keyframes.is_empty()
    }
}

fn is_zero_vec2(v: &FcVec2) -> bool {
    v.x == 0.0 && v.y == 0.0
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMaskVertex {
    pub p: FcVec2,
    #[serde(default, skip_serializing_if = "is_zero_vec2")]
    pub t_in: FcVec2,
    #[serde(default, skip_serializing_if = "is_zero_vec2")]
    pub t_out: FcVec2,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMaskPath {
    pub vertices: Vec<FcMaskVertex>,
    #[serde(default = "default_true")]
    pub closed: bool,
}

impl Default for FcMaskPath {
    fn default() -> Self {
        Self {
            vertices: Vec::new(),
            closed: true,
        }
    }
}

fn default_mask_mode() -> String {
    "Add".to_string()
}

fn default_track_method() -> String {
    "PositionScaleRotation".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FcMask {
    pub name: String,
    pub path: FcParam,
    pub feather: FcParam,
    pub opacity: FcParam,
    pub expansion: FcParam,
    #[serde(default)]
    pub inverted: bool,
    #[serde(default = "default_mask_mode")]
    pub mode: String,
    #[serde(default = "default_track_method")]
    pub track_method: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcCaptionStyle {
    pub font: String,
    pub size: f32,
    pub color: [u8; 4],
    pub background: bool,
    pub background_color: [u8; 4],
    pub align: String,
    pub anchor: String,
    pub margin: f32,
    pub line_spacing: f32,
    pub outline: f32,
    pub outline_color: [u8; 4],
    pub font_style: String,
}

impl Default for FcCaptionStyle {
    fn default() -> Self {
        Self {
            font: "Inter".to_string(),
            size: 54.0,
            color: [255, 255, 255, 255],
            background: true,
            background_color: [0, 0, 0, 191],
            align: "Center".to_string(),
            anchor: "Bottom".to_string(),
            margin: 0.08,
            line_spacing: 1.25,
            outline: 0.0,
            outline_color: [0, 0, 0, 255],
            font_style: "SemiBold".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcCaption {
    pub id: u64,
    pub start: i64,
    pub duration: i64,
    pub text: String,
    #[serde(default)]
    pub speaker: Option<String>,
    #[serde(default)]
    pub cue_id: Option<String>,
    #[serde(default)]
    pub settings: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcCaptionTrack {
    pub id: u64,
    pub name: String,
    pub format: String,
    pub language: String,
    pub style: FcCaptionStyle,
    pub enabled: bool,
    pub locked: bool,
    pub sync_lock: bool,
    pub captions: Vec<FcCaption>,
    pub vtt_blocks: Vec<String>,
}

impl Default for FcCaptionTrack {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Subtitle".to_string(),
            format: "Subtitle".to_string(),
            language: "en".to_string(),
            style: FcCaptionStyle::default(),
            enabled: true,
            locked: false,
            sync_lock: true,
            captions: Vec::new(),
            vtt_blocks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcCamera {
    pub name: String,
    pub video_track: Option<u64>,
    #[serde(default)]
    pub audio_tracks: Vec<u64>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<u64>,
}

impl Default for FcCamera {
    fn default() -> Self {
        Self {
            name: String::new(),
            video_track: None,
            audio_tracks: Vec::new(),
            enabled: true,
            source: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMulticamSource {
    pub cameras: Vec<FcCamera>,
    pub audio: String,
    #[serde(default)]
    pub sync: String,
}

impl Default for FcMulticamSource {
    fn default() -> Self {
        Self {
            cameras: Vec::new(),
            audio: "Camera1".to_string(),
            sync: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMulticamSel {
    pub enabled: bool,
    pub angle: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FcMergedClip {
    pub video: Option<u64>,
    pub audio: Vec<u64>,
    #[serde(default)]
    pub sync: String,
}

// ---------- Shared Mapping Helpers ----------

/// FilmCraft's 16 Premiere-ordered label presets.
pub const FC_LABELS: [&str; 16] = [
    "Violet",
    "Iris",
    "Caribbean",
    "Lavender",
    "Cerulean",
    "Forest",
    "Rose",
    "Mango",
    "Purple",
    "Blue",
    "Teal",
    "Magenta",
    "Tan",
    "Green",
    "Brown",
    "Yellow",
];

pub fn fc_label_to_index(label: &str) -> Option<u8> {
    let lower = label.trim().to_ascii_lowercase();
    if let Some(pos) = FC_LABELS
        .iter()
        .position(|l| l.eq_ignore_ascii_case(&lower))
    {
        return Some(pos as u8);
    }
    match lower.as_str() {
        "red" => Some(6),    // Rose
        "orange" => Some(7), // Mango
        "cyan" => Some(10),  // Teal
        "pink" => Some(11),  // Magenta
        _ => None,
    }
}

pub fn index_to_fc_label(index: Option<u8>, name: Option<&str>, fallback: &'static str) -> String {
    if let Some(idx) = index
        && let Some(label) = FC_LABELS.get(idx as usize)
    {
        return (*label).to_string();
    }
    if let Some(n) = name
        && let Some(idx) = fc_label_to_index(n)
    {
        return FC_LABELS[idx as usize].to_string();
    }
    fallback.to_string()
}

/// FilmCraft `opacity.blend` Choice indices (0..=26, matching Premiere UI order).
pub fn fc_blend_choice_to_ir(choice: u32) -> BlendMode {
    match choice {
        0 | 1 => BlendMode::Normal, // 1 = Dissolve (no direct IR equivalent)
        2 => BlendMode::Darken,
        3 => BlendMode::Multiply,
        4 => BlendMode::ColorBurn,
        5 => BlendMode::LinearBurn,
        6 => BlendMode::DarkerColor,
        7 => BlendMode::Lighten,
        8 => BlendMode::Screen,
        9 => BlendMode::ColorDodge,
        10 => BlendMode::LinearDodgeAdd,
        11 => BlendMode::LighterColor,
        12 => BlendMode::Overlay,
        13 => BlendMode::SoftLight,
        14 => BlendMode::HardLight,
        15 => BlendMode::VividLight,
        16 => BlendMode::LinearLight,
        17 => BlendMode::PinLight,
        18 => BlendMode::HardMix,
        19 => BlendMode::Difference,
        20 => BlendMode::Exclusion,
        21 => BlendMode::Subtract,
        22 => BlendMode::Divide,
        23 => BlendMode::Hue,
        24 => BlendMode::Saturation,
        25 => BlendMode::Color,
        26 => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

pub fn ir_blend_to_fc_choice(mode: BlendMode) -> u32 {
    match mode {
        BlendMode::Normal => 0,
        BlendMode::Darken => 2,
        BlendMode::Multiply => 3,
        BlendMode::ColorBurn => 4,
        BlendMode::LinearBurn => 5,
        BlendMode::DarkerColor => 6,
        BlendMode::Lighten => 7,
        BlendMode::Screen => 8,
        BlendMode::ColorDodge => 9,
        BlendMode::LinearDodgeAdd => 10,
        BlendMode::LighterColor => 11,
        BlendMode::Overlay => 12,
        BlendMode::SoftLight => 13,
        BlendMode::HardLight => 14,
        BlendMode::VividLight => 15,
        BlendMode::LinearLight => 16,
        BlendMode::PinLight => 17,
        BlendMode::HardMix => 18,
        BlendMode::Difference => 19,
        BlendMode::Exclusion => 20,
        BlendMode::Subtract => 21,
        BlendMode::Divide => 22,
        BlendMode::Hue => 23,
        BlendMode::Saturation => 24,
        BlendMode::Color => 25,
        BlendMode::Luminosity => 26,
    }
}

pub fn fc_audio_channels_to_u32(channels: &str) -> u32 {
    match channels.trim().to_ascii_lowercase().as_str() {
        "mono" => 1,
        "stereo" => 2,
        "surround51" | "5.1" => 6,
        "adaptive" => 2,
        _ => 2,
    }
}

pub fn u32_to_fc_audio_channels(channels: u32) -> &'static str {
    match channels {
        1 => "Mono",
        6 => "Surround51",
        _ => "Stereo",
    }
}

pub fn fc_time_interp_to_ir(raw: &str) -> RetimeInterpolation {
    match raw.trim().to_ascii_lowercase().as_str() {
        "frameblending" | "frame_blending" | "frame blending" => RetimeInterpolation::FrameBlending,
        "opticalflow" | "optical_flow" | "optical flow" => RetimeInterpolation::OpticalFlow,
        "framesampling" | "frame_sampling" | "frame sampling" => RetimeInterpolation::FrameSampling,
        _ => RetimeInterpolation::Default,
    }
}

pub fn ir_time_interp_to_fc(mode: RetimeInterpolation) -> &'static str {
    match mode {
        RetimeInterpolation::FrameBlending => "frameBlending",
        RetimeInterpolation::OpticalFlow => "opticalFlow",
        RetimeInterpolation::Default | RetimeInterpolation::FrameSampling => "frameSampling",
    }
}

pub fn fc_marker_kind_to_ir(kind: &str) -> MarkerType {
    match kind.trim().to_ascii_lowercase().as_str() {
        "chapter" => MarkerType::Chapter,
        "segmentation" => MarkerType::Segmentation,
        "weblink" | "web_link" => MarkerType::WebLink,
        "flashcue" | "flash_cue" | "cuepoint" => MarkerType::CuePoint,
        _ => MarkerType::Comment,
    }
}

pub fn ir_marker_kind_to_fc(kind: MarkerType) -> &'static str {
    match kind {
        MarkerType::Comment => "Comment",
        MarkerType::Chapter => "Chapter",
        MarkerType::Segmentation => "Segmentation",
        MarkerType::WebLink => "WebLink",
        MarkerType::CuePoint => "FlashCue",
    }
}

pub fn fc_effect_display_and_category(effect_id: &str) -> (String, EffectCategory) {
    match effect_id {
        "lumetri" => ("Color Grading".to_string(), EffectCategory::Color),
        "brightness_contrast" => ("Brightness & Contrast".to_string(), EffectCategory::Color),
        "tint" => ("Tint".to_string(), EffectCategory::Color),
        "color_balance" => ("Color Balance".to_string(), EffectCategory::Color),
        "three_way_color" => (
            "Three-Way Color Corrector".to_string(),
            EffectCategory::Color,
        ),
        "leave_color" => ("Leave Color".to_string(), EffectCategory::Color),
        "change_to_color" => ("Change to Color".to_string(), EffectCategory::Color),
        "black_white" => ("Black & White".to_string(), EffectCategory::Color),
        "color_pass" => ("Color Pass".to_string(), EffectCategory::Color),
        "gamma_correction" => ("Gamma Correction".to_string(), EffectCategory::Color),
        "invert" => ("Invert".to_string(), EffectCategory::Color),
        "levels" => ("Levels".to_string(), EffectCategory::Color),
        "proc_amp" => ("ProcAmp".to_string(), EffectCategory::Color),
        "extract" => ("Extract".to_string(), EffectCategory::Color),
        "gaussian_blur" => ("Gaussian Blur".to_string(), EffectCategory::Blur),
        "directional_blur" => ("Directional Blur".to_string(), EffectCategory::Blur),
        "sharpen" => ("Sharpen".to_string(), EffectCategory::Blur),
        "unsharp_mask" => ("Unsharp Mask".to_string(), EffectCategory::Blur),
        "camera_blur" => ("Camera Blur".to_string(), EffectCategory::Blur),
        "mosaic" => ("Mosaic".to_string(), EffectCategory::Stylize),
        "posterize" => ("Posterize".to_string(), EffectCategory::Stylize),
        "find_edges" => ("Find Edges".to_string(), EffectCategory::Stylize),
        "emboss" => ("Emboss".to_string(), EffectCategory::Stylize),
        "strobe" => ("Strobe Light".to_string(), EffectCategory::Stylize),
        "noise" => ("Noise".to_string(), EffectCategory::Stylize),
        "median" => ("Median".to_string(), EffectCategory::Blur),
        "crop" => ("Crop".to_string(), EffectCategory::Transform),
        "horizontal_flip" => ("Horizontal Flip".to_string(), EffectCategory::Transform),
        "vertical_flip" => ("Vertical Flip".to_string(), EffectCategory::Transform),
        "transform" => ("Transform".to_string(), EffectCategory::Transform),
        "offset" => ("Offset".to_string(), EffectCategory::Transform),
        "mirror" => ("Mirror".to_string(), EffectCategory::Distort),
        "lens_distortion" => ("Lens Distortion".to_string(), EffectCategory::Distort),
        "twirl" => ("Twirl".to_string(), EffectCategory::Distort),
        "wave_warp" => ("Wave Warp".to_string(), EffectCategory::Distort),
        "basic_3d" => ("Basic 3D".to_string(), EffectCategory::Transform),
        "drop_shadow" => ("Drop Shadow".to_string(), EffectCategory::Stylize),
        "bevel_alpha" => ("Bevel Alpha".to_string(), EffectCategory::Stylize),
        "ultra_key" => ("Ultra Key".to_string(), EffectCategory::Keying),
        "track_matte" => ("Track Matte Key".to_string(), EffectCategory::Keying),
        "color_key" => ("Color Key".to_string(), EffectCategory::Keying),
        "luma_key" => ("Luma Key".to_string(), EffectCategory::Keying),
        "warp_stabilizer" => ("Warp Stabilizer".to_string(), EffectCategory::Stabilization),
        "pitch_shifter" => ("Pitch Shifter".to_string(), EffectCategory::Audio),
        "parametric_eq" => ("Parametric Equalizer".to_string(), EffectCategory::Audio),
        "dynamics" => ("Dynamics".to_string(), EffectCategory::Audio),
        "multiband_compressor" => ("Multiband Compressor".to_string(), EffectCategory::Audio),
        "deesser" => ("DeEsser".to_string(), EffectCategory::Audio),
        "hard_limiter" => ("Hard Limiter".to_string(), EffectCategory::Audio),
        "studio_reverb" | "reverb" => ("Studio Reverb".to_string(), EffectCategory::Audio),
        "delay" | "analog_delay" => ("Delay".to_string(), EffectCategory::Audio),
        "denoise" => ("DeNoise".to_string(), EffectCategory::Audio),
        "cross_dissolve" => ("Cross Dissolve".to_string(), EffectCategory::Transition),
        "dip_to_black" => ("Dip to Black".to_string(), EffectCategory::Transition),
        "dip_to_white" => ("Dip to White".to_string(), EffectCategory::Transition),
        "dip_to_color" => ("Dip to Color".to_string(), EffectCategory::Transition),
        "additive_dissolve" => ("Additive Dissolve".to_string(), EffectCategory::Transition),
        "film_dissolve" => ("Film Dissolve".to_string(), EffectCategory::Transition),
        "constant_power" => ("Constant Power".to_string(), EffectCategory::Transition),
        "constant_gain" => ("Constant Gain".to_string(), EffectCategory::Transition),
        "exponential_fade" => ("Exponential Fade".to_string(), EffectCategory::Transition),
        "push" => ("Push".to_string(), EffectCategory::Transition),
        "slide" => ("Slide".to_string(), EffectCategory::Transition),
        "linear_wipe" => ("Linear Wipe".to_string(), EffectCategory::Transition),
        "clock_wipe" => ("Clock Wipe".to_string(), EffectCategory::Transition),
        other => {
            let display = other
                .split('_')
                .filter(|w| !w.is_empty())
                .map(|w| {
                    let mut chars = w.chars();
                    match chars.next() {
                        Some(first) => {
                            let mut s = first.to_uppercase().to_string();
                            s.push_str(chars.as_str());
                            s
                        }
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            (
                if display.is_empty() {
                    other.to_string()
                } else {
                    display
                },
                EffectCategory::Other,
            )
        }
    }
}

/// Map a FilmCraft transition effect ID to canonical IR transition `(name, effect_id)`.
pub fn fc_transition_to_ir(fc_id: &str, is_audio: bool) -> (String, String) {
    match fc_id {
        "cross_dissolve" => ("Cross Dissolve".to_string(), "Cross Dissolve".to_string()),
        "dip_to_black" => ("Dip to Black".to_string(), "Dip to Black".to_string()),
        "dip_to_white" => ("Dip to White".to_string(), "Dip to White".to_string()),
        "dip_to_color" => ("Dip to Color".to_string(), "Dip to Color".to_string()),
        "additive_dissolve" => (
            "Additive Dissolve".to_string(),
            "Additive Dissolve".to_string(),
        ),
        "film_dissolve" => ("Film Dissolve".to_string(), "Film Dissolve".to_string()),
        "constant_power" => ("Constant Power".to_string(), "Constant Power".to_string()),
        "constant_gain" => ("Constant Gain".to_string(), "Constant Gain".to_string()),
        "exponential_fade" => (
            "Exponential Fade".to_string(),
            "Exponential Fade".to_string(),
        ),
        "push" => ("Push".to_string(), "Push".to_string()),
        "slide" => ("Slide".to_string(), "Slide".to_string()),
        "linear_wipe" => ("Wipe".to_string(), "Linear Wipe".to_string()),
        "clock_wipe" => ("Clock Wipe".to_string(), "Clock Wipe".to_string()),
        other => {
            let (display, _) = fc_effect_display_and_category(other);
            if display.is_empty() {
                if is_audio {
                    ("Constant Power".to_string(), "Constant Power".to_string())
                } else {
                    ("Cross Dissolve".to_string(), "Cross Dissolve".to_string())
                }
            } else {
                (display, other.to_string())
            }
        }
    }
}

/// Map a canonical IR transition name/effect_id to a FilmCraft transition effect ID.
pub fn ir_transition_to_fc(name: &str, effect_id: &str, is_audio: bool) -> &'static str {
    let key = format!("{} {}", name, effect_id).to_ascii_lowercase();
    if is_audio {
        if key.contains("exponential") || key.contains("exp") {
            "exponential_fade"
        } else if key.contains("constant gain")
            || key.contains("constant_gain")
            || key.contains("linear")
        {
            "constant_gain"
        } else {
            "constant_power"
        }
    } else if key.contains("dip to black")
        || key.contains("dip_to_black")
        || key.contains("fade to black")
    {
        "dip_to_black"
    } else if key.contains("dip to white") || key.contains("dip_to_white") {
        "dip_to_white"
    } else if key.contains("dip to color") || key.contains("dip_to_color") {
        "dip_to_color"
    } else if key.contains("additive") {
        "additive_dissolve"
    } else if key.contains("film dissolve") || key.contains("film_dissolve") {
        "film_dissolve"
    } else if key.contains("clock") {
        "clock_wipe"
    } else if key.contains("wipe") {
        "linear_wipe"
    } else if key.contains("push") {
        "push"
    } else if key.contains("slide") {
        "slide"
    } else {
        "cross_dissolve"
    }
}

pub fn fc_color_space_to_label(cs: &str) -> String {
    match cs {
        "Rec709" => "Rec. 709".to_string(),
        "Srgb" => "sRGB".to_string(),
        "Rec2020" => "Rec. 2020".to_string(),
        "P3D65" => "P3 D65".to_string(),
        "Rec2100Pq" => "Rec. 2100 PQ".to_string(),
        "Rec2100Hlg" => "Rec. 2100 HLG".to_string(),
        "SLog3SGamut3Cine" => "Sony S-Log3 / S-Gamut3.Cine".to_string(),
        "SLog3SGamut3" => "Sony S-Log3 / S-Gamut3".to_string(),
        "VLogVGamut" => "Panasonic V-Log / V-Gamut".to_string(),
        "CLog2CinemaGamut" => "Canon Log 2 / Cinema Gamut".to_string(),
        "CLog3CinemaGamut" => "Canon Log 3 / Cinema Gamut".to_string(),
        "LogC3Awg3" => "ARRI LogC3 / ARRI Wide Gamut 3".to_string(),
        "LogC4Awg4" => "ARRI LogC4 / ARRI Wide Gamut 4".to_string(),
        "AppleLog" => "Apple Log / Rec. 2020".to_string(),
        "DLogDGamut" => "DJI D-Log / D-Gamut".to_string(),
        "FLogFGamut" => "Fujifilm F-Log / F-Gamut".to_string(),
        "FLog2FGamut" => "Fujifilm F-Log2 / F-Gamut".to_string(),
        "FLog2CFGamutC" => "Fujifilm F-Log2 C / F-Gamut C".to_string(),
        "Linear709" => "Linear (Rec. 709)".to_string(),
        other => other.to_string(),
    }
}

pub fn label_to_fc_color_space(label: &str) -> Option<&'static str> {
    let norm: String = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match norm.as_str() {
        "rec709" | "bt709" | "rec709gamma24" | "rec709scene" => Some("Rec709"),
        "srgb" => Some("Srgb"),
        "rec2020" | "bt2020" => Some("Rec2020"),
        "p3d65" | "displayp3" => Some("P3D65"),
        "rec2100pq" | "pq" | "st2084" => Some("Rec2100Pq"),
        "rec2100hlg" | "hlg" => Some("Rec2100Hlg"),
        "slog3sgamut3cine" | "sonyslog3sgamut3cine" | "slog3cine" => Some("SLog3SGamut3Cine"),
        "slog3sgamut3" | "sonyslog3sgamut3" | "slog3" => Some("SLog3SGamut3"),
        "vlogvgamut" | "panasonicvlogvgamut" | "vlog" => Some("VLogVGamut"),
        "clog2cinemagamut" | "canonlog2cinemagamut" | "clog2" => Some("CLog2CinemaGamut"),
        "clog3cinemagamut" | "canonlog3cinemagamut" | "clog3" => Some("CLog3CinemaGamut"),
        "logc3awg3" | "arrilogc3arriwidegamut3" | "logc3" | "arrilogc" => Some("LogC3Awg3"),
        "logc4awg4" | "arrilogc4arriwidegamut4" | "logc4" => Some("LogC4Awg4"),
        "applelog" | "applelogrec2020" => Some("AppleLog"),
        "dlogdgamut" | "djidlogdgamut" | "dlog" => Some("DLogDGamut"),
        "flogfgamut" | "fujifilmflogfgamut" | "flog" => Some("FLogFGamut"),
        "flog2fgamut" | "fujifilmflog2fgamut" | "flog2" => Some("FLog2FGamut"),
        "flog2cfgamutc" | "fujifilmflog2cfgamutc" | "flog2c" => Some("FLog2CFGamutC"),
        "linear709" | "linearrec709" => Some("Linear709"),
        _ => None,
    }
}
