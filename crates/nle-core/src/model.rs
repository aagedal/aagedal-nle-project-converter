use crate::time::Rational;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Supported NLE project / interchange formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NleFormat {
    PremierePro,
    DaVinciResolve,
    FinalCutPro,
    AvidMediaComposer,
    CapCut,
    Kdenlive,
    FilmCraft,
    OpenShot,
    Shotcut,
    Fcp7Xml,
    OpenTimelineIo,
    Edl,
    Aaf,
    NleProject,
}

impl NleFormat {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::PremierePro => "Adobe Premiere Pro (.prproj)",
            Self::DaVinciResolve => "DaVinci Resolve (.drp)",
            Self::FinalCutPro => "Final Cut Pro (.fcpxml)",
            Self::AvidMediaComposer => "Avid Media Composer (.avp / .avb)",
            Self::CapCut => "CapCut Project (draft_info.json)",
            Self::Kdenlive => "Kdenlive (.kdenlive)",
            Self::FilmCraft => "FilmCraft (.fcproj)",
            Self::OpenShot => "OpenShot (.osp)",
            Self::Shotcut => "Shotcut (.mlt)",
            Self::Fcp7Xml => "FCP7 XML (.xml)",
            Self::OpenTimelineIo => "OpenTimelineIO (.otio)",
            Self::Edl => "CMX 3600 EDL (.edl)",
            Self::Aaf => "AAF (.aaf)",
            Self::NleProject => "Universal NLE Project (.nleproject)",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::PremierePro => "Premiere Pro",
            Self::DaVinciResolve => "DaVinci Resolve",
            Self::FinalCutPro => "Final Cut Pro",
            Self::AvidMediaComposer => "Avid Media Composer",
            Self::CapCut => "CapCut",
            Self::Kdenlive => "Kdenlive",
            Self::FilmCraft => "FilmCraft",
            Self::OpenShot => "OpenShot",
            Self::Shotcut => "Shotcut",
            Self::Fcp7Xml => "FCP7 XML",
            Self::OpenTimelineIo => "OpenTimelineIO",
            Self::Edl => "EDL",
            Self::Aaf => "AAF",
            Self::NleProject => "NLE Project",
        }
    }

    pub fn default_extension(self) -> &'static str {
        match self {
            Self::PremierePro => "prproj",
            Self::DaVinciResolve => "drp",
            Self::FinalCutPro => "fcpxml",
            Self::AvidMediaComposer => "avb",
            Self::CapCut => "json",
            Self::Kdenlive => "kdenlive",
            Self::FilmCraft => "fcproj",
            Self::OpenShot => "osp",
            Self::Shotcut => "mlt",
            Self::Fcp7Xml => "xml",
            Self::OpenTimelineIo => "otio",
            Self::Edl => "edl",
            Self::Aaf => "aaf",
            Self::NleProject => "nleproject",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "prproj" => Some(Self::PremierePro),
            "drp" | "drt" => Some(Self::DaVinciResolve),
            "fcpxml" | "fcpxmld" | "fcpbundle" => Some(Self::FinalCutPro),
            "avp" | "avb" => Some(Self::AvidMediaComposer),
            "kdenlive" => Some(Self::Kdenlive),
            "fcproj" => Some(Self::FilmCraft),
            "osp" => Some(Self::OpenShot),
            "mlt" => Some(Self::Shotcut),
            "xml" => Some(Self::Fcp7Xml),
            "otio" | "otiod" | "otioz" => Some(Self::OpenTimelineIo),
            "edl" => Some(Self::Edl),
            "aaf" => Some(Self::Aaf),
            "nleproject" | "nleprojz" => Some(Self::NleProject),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Video,
    Audio,
    Image,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Video,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectCategory {
    Transform,
    Color,
    Blur,
    Keying,
    Stabilization,
    Distort,
    Stylize,
    Transition,
    Audio,
    Title,
    Plugin,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SequenceKind {
    #[default]
    Timeline,
    CompoundClip,
    MulticamClip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipSourceKind {
    #[default]
    Media,
    NestedSequence,
    CompoundClip,
    MulticamClip,
    Title,
    AdjustmentLayer,
    SolidColor,
}

impl ClipSourceKind {
    /// True for nested containers (`NestedSequence`, `CompoundClip`, `MulticamClip`)
    /// whose `media_id` references another `Sequence` in the project.
    pub fn is_nested_container(self) -> bool {
        matches!(
            self,
            Self::NestedSequence | Self::CompoundClip | Self::MulticamClip
        )
    }

    /// True for synthetic timeline items (`Title`, `AdjustmentLayer`, `SolidColor`) that do not
    /// reference an external media file on disk.
    pub fn is_synthetic(self) -> bool {
        matches!(self, Self::Title | Self::AdjustmentLayer | Self::SolidColor)
    }
}

/// Canonical solid color / matte generator payload attached to clips with
/// `source_kind == ClipSourceKind::SolidColor`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SolidColorData {
    /// Fill color as sRGB `[R, G, B]` (`0..=255`).
    pub color_rgb: [u8; 3],
    /// Alpha opacity in `[0.0..=1.0]` (`1.0` = opaque).
    #[serde(default = "default_alpha_one")]
    pub alpha: f64,
}

fn default_alpha_one() -> f64 {
    1.0
}

impl Default for SolidColorData {
    fn default() -> Self {
        Self {
            color_rgb: [0, 0, 0],
            alpha: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignment {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleKind {
    #[default]
    Basic,
    FusionTextPlus,
    EssentialGraphic,
}

/// Shared typography and layout styling for both on-screen titles and subtitle tracks/cues.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TextStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
    /// Font size in points/pixels at 1080p reference height (e.g. `96.0` for title, `48.0` for subtitle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// Text fill color as sRGB `[R, G, B]` (`0..=255`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_rgb: Option<[u8; 3]>,
    #[serde(default)]
    pub alignment: TextAlignment,
    /// Normalized horizontal anchor position in `[0.0..=1.0]` (`0.5` = center, `+X` right).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_x: Option<f64>,
    /// Normalized vertical anchor position in `[0.0..=1.0]` (`0.5` = center, `+Y` down; ~`0.89` = bottom subtitle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_y: Option<f64>,
    #[serde(default)]
    pub vertical_text: bool,
    #[serde(default)]
    pub background_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_rgb: Option<[u8; 3]>,
    #[serde(default)]
    pub shadow_enabled: bool,
    /// Optional NLE template identifier (e.g. `"Text+"`, `"Yellow with Solid Shadow"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_name: Option<String>,
}

impl TextStyle {
    pub fn is_empty(&self) -> bool {
        self.font_family.is_none()
            && self.font_style.is_none()
            && self.font_size.is_none()
            && self.color_rgb.is_none()
            && self.alignment == TextAlignment::Center
            && self.position_x.is_none()
            && self.position_y.is_none()
            && !self.vertical_text
            && !self.background_enabled
            && self.background_rgb.is_none()
            && !self.shadow_enabled
            && self.template_name.is_none()
    }
}

/// Canonical title/text generator payload attached to clips with `source_kind == ClipSourceKind::Title`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TitleData {
    /// Title text content with canonical `\n` line breaks.
    pub text: String,
    #[serde(default)]
    pub kind: TitleKind,
    #[serde(default)]
    pub style: TextStyle,
}

fn default_true() -> bool {
    true
}

/// Single timed subtitle/caption cue on a `SubtitleTrack`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleCue {
    pub id: String,
    /// 0-based start frame relative to `Sequence.start_tc_frame`.
    pub start_frame: i64,
    /// 0-based exclusive end frame relative to `Sequence.start_tc_frame`.
    pub end_frame: i64,
    /// Cue text with canonical `\n` line breaks.
    pub text: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_override: Option<TextStyle>,
}

impl SubtitleCue {
    pub fn duration_frames(&self) -> i64 {
        self.end_frame.saturating_sub(self.start_frame).max(0)
    }
}

/// Subtitle / caption track on a `Sequence`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleTrack {
    pub index: usize,
    pub name: String,
    /// Optional BCP-47 / ISO language tag (e.g. `"nb-no"`, `"en-us"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub style: TextStyle,
    pub cues: Vec<SubtitleCue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlphaMode {
    #[default]
    Default,
    None,
    Straight,
    Premultiplied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataLevels {
    #[default]
    Auto,
    Video,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    Screen,
    ColorDodge,
    LinearDodgeAdd,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub fn is_normal(self) -> bool {
        self == Self::Normal
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Darken => "Darken",
            Self::Multiply => "Multiply",
            Self::ColorBurn => "Color Burn",
            Self::LinearBurn => "Linear Burn",
            Self::DarkerColor => "Darker Color",
            Self::Lighten => "Lighten",
            Self::Screen => "Screen",
            Self::ColorDodge => "Color Dodge",
            Self::LinearDodgeAdd => "Add",
            Self::LighterColor => "Lighter Color",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft Light",
            Self::HardLight => "Hard Light",
            Self::VividLight => "Vivid Light",
            Self::LinearLight => "Linear Light",
            Self::PinLight => "Pin Light",
            Self::HardMix => "Hard Mix",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Subtract => "Subtract",
            Self::Divide => "Divide",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
        }
    }

    /// Parse FCPXML `<adjust-blend mode="...">` (e.g. `"14 (Overlay)"`, `"Screen"`, `"Add"`)
    /// or any human-readable blend mode name.
    pub fn parse_name(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Extract parenthesized label if present, e.g. "14 (Overlay)" -> "Overlay"
        let inner = if let (Some(l), Some(r)) = (trimmed.find('('), trimmed.rfind(')')) {
            if r > l + 1 {
                &trimmed[l + 1..r]
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        let norm: String = inner
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match norm.as_str() {
            "normal" => Some(Self::Normal),
            "darken" => Some(Self::Darken),
            "multiply" => Some(Self::Multiply),
            "colorburn" => Some(Self::ColorBurn),
            "linearburn" => Some(Self::LinearBurn),
            "darkercolor" => Some(Self::DarkerColor),
            "lighten" => Some(Self::Lighten),
            "screen" => Some(Self::Screen),
            "colordodge" => Some(Self::ColorDodge),
            "add" | "lineardodge" | "lineardodgeadd" => Some(Self::LinearDodgeAdd),
            "lightercolor" => Some(Self::LighterColor),
            "overlay" => Some(Self::Overlay),
            "softlight" => Some(Self::SoftLight),
            "hardlight" => Some(Self::HardLight),
            "vividlight" => Some(Self::VividLight),
            "linearlight" => Some(Self::LinearLight),
            "pinlight" => Some(Self::PinLight),
            "hardmix" => Some(Self::HardMix),
            "difference" => Some(Self::Difference),
            "exclusion" => Some(Self::Exclusion),
            "subtract" => Some(Self::Subtract),
            "divide" => Some(Self::Divide),
            "hue" => Some(Self::Hue),
            "saturation" | "saturate" => Some(Self::Saturation),
            "color" | "colorize" => Some(Self::Color),
            "luminosity" | "luminance" => Some(Self::Luminosity),
            _ => {
                // Fallback: leading numeric FCP OZML blend code (e.g. "14" or "14 (Overlay)")
                trimmed
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<i64>().ok())
                    .and_then(Self::from_fcp_code)
            }
        }
    }

    /// Decode Final Cut Pro OZML / Motion numeric blend mode code.
    pub fn from_fcp_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Normal),
            2 => Some(Self::Subtract),
            3 => Some(Self::Multiply),
            4 => Some(Self::Screen),
            5 => Some(Self::Darken),
            6 => Some(Self::Lighten),
            7 => Some(Self::LinearDodgeAdd),
            14 => Some(Self::Overlay),
            15 => Some(Self::SoftLight),
            16 => Some(Self::HardLight),
            17 => Some(Self::ColorDodge),
            18 => Some(Self::ColorBurn),
            21 => Some(Self::Difference),
            22 => Some(Self::Exclusion),
            23 => Some(Self::Hue),
            24 => Some(Self::Saturation),
            25 => Some(Self::Color),
            26 => Some(Self::Luminosity),
            27 => Some(Self::VividLight),
            28 => Some(Self::LinearLight),
            29 => Some(Self::PinLight),
            30 => Some(Self::HardMix),
            31 => Some(Self::LinearBurn),
            32 => Some(Self::DarkerColor),
            33 => Some(Self::LighterColor),
            34 => Some(Self::Divide),
            _ => None,
        }
    }

    /// FCPXML `<adjust-blend mode="...">` string value.
    pub fn to_fcpxml_mode(self) -> &'static str {
        self.display_name()
    }

    /// Decode DaVinci Resolve `EffectFiltersBA` Filter 2 Param 0 (`CompositeMode`) enum.
    pub fn from_resolve_code(code: u64) -> Option<Self> {
        match code {
            0 => Some(Self::Normal),
            1 | 19 => Some(Self::LinearDodgeAdd),
            2 => Some(Self::Subtract),
            3 => Some(Self::Difference),
            4 => Some(Self::Multiply),
            5 => Some(Self::Screen),
            6 => Some(Self::Overlay),
            7 => Some(Self::HardLight),
            8 => Some(Self::SoftLight),
            9 => Some(Self::Darken),
            10 => Some(Self::Lighten),
            11 => Some(Self::ColorDodge),
            12 => Some(Self::ColorBurn),
            13 => Some(Self::Exclusion),
            14 => Some(Self::Hue),
            15 => Some(Self::Saturation),
            16 => Some(Self::Color),
            17 => Some(Self::Luminosity),
            18 => Some(Self::Divide),
            20 => Some(Self::LinearBurn),
            21 => Some(Self::LinearLight),
            22 => Some(Self::VividLight),
            23 => Some(Self::PinLight),
            24 => Some(Self::HardMix),
            25 => Some(Self::LighterColor),
            26 => Some(Self::DarkerColor),
            _ => None,
        }
    }

    /// Encode to DaVinci Resolve `EffectFiltersBA` Filter 2 Param 0 (`CompositeMode`) enum.
    pub fn to_resolve_code(self) -> u64 {
        match self {
            Self::Normal => 0,
            Self::LinearDodgeAdd => 1,
            Self::Subtract => 2,
            Self::Difference => 3,
            Self::Multiply => 4,
            Self::Screen => 5,
            Self::Overlay => 6,
            Self::HardLight => 7,
            Self::SoftLight => 8,
            Self::Darken => 9,
            Self::Lighten => 10,
            Self::ColorDodge => 11,
            Self::ColorBurn => 12,
            Self::Exclusion => 13,
            Self::Hue => 14,
            Self::Saturation => 15,
            Self::Color => 16,
            Self::Luminosity => 17,
            Self::Divide => 18,
            Self::LinearBurn => 20,
            Self::LinearLight => 21,
            Self::VividLight => 22,
            Self::PinLight => 23,
            Self::HardMix => 24,
            Self::LighterColor => 25,
            Self::DarkerColor => 26,
        }
    }

    /// Decode Premiere Pro `AE.ADBE Opacity` `ParameterID=3` (UI Blend Mode enum).
    pub fn from_premiere_param3(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Normal),
            2 => Some(Self::Darken),
            3 => Some(Self::Multiply),
            4 => Some(Self::ColorBurn),
            5 => Some(Self::LinearBurn),
            6 => Some(Self::DarkerColor),
            7 => Some(Self::Lighten),
            8 => Some(Self::Screen),
            9 => Some(Self::ColorDodge),
            10 => Some(Self::LinearDodgeAdd),
            11 => Some(Self::LighterColor),
            12 => Some(Self::Overlay),
            13 => Some(Self::SoftLight),
            14 => Some(Self::HardLight),
            15 => Some(Self::VividLight),
            16 => Some(Self::LinearLight),
            17 => Some(Self::PinLight),
            18 => Some(Self::HardMix),
            19 => Some(Self::Difference),
            20 => Some(Self::Exclusion),
            21 => Some(Self::Subtract),
            22 => Some(Self::Divide),
            23 => Some(Self::Hue),
            24 => Some(Self::Saturation),
            25 => Some(Self::Color),
            26 => Some(Self::Luminosity),
            _ => None,
        }
    }

    /// Decode Premiere Pro `AE.ADBE Opacity` `ParameterID=2` (legacy internal alphabetical enum).
    pub fn from_premiere_param2(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Color),
            1 => Some(Self::ColorBurn),
            2 => Some(Self::ColorDodge),
            3 => Some(Self::Darken),
            4 => Some(Self::DarkerColor),
            5 => Some(Self::Difference),
            7 => Some(Self::Exclusion),
            8 => Some(Self::HardLight),
            9 => Some(Self::HardMix),
            10 => Some(Self::Hue),
            11 => Some(Self::Lighten),
            12 => Some(Self::LighterColor),
            13 => Some(Self::LinearBurn),
            14 => Some(Self::LinearDodgeAdd),
            15 => Some(Self::LinearLight),
            16 => Some(Self::Luminosity),
            17 => Some(Self::Multiply),
            18 => Some(Self::Normal),
            19 => Some(Self::Overlay),
            20 => Some(Self::PinLight),
            21 => Some(Self::Saturation),
            22 => Some(Self::Screen),
            23 => Some(Self::SoftLight),
            24 => Some(Self::VividLight),
            25 => Some(Self::Subtract),
            26 => Some(Self::Divide),
            _ => None,
        }
    }

    /// Encode to Premiere Pro `AE.ADBE Opacity` `(ParameterID=2, ParameterID=3)` enum pair.
    pub fn to_premiere_params(self) -> (i64, i64) {
        match self {
            Self::Normal => (18, 0),
            Self::Darken => (3, 2),
            Self::Multiply => (17, 3),
            Self::ColorBurn => (1, 4),
            Self::LinearBurn => (13, 5),
            Self::DarkerColor => (4, 6),
            Self::Lighten => (11, 7),
            Self::Screen => (22, 8),
            Self::ColorDodge => (2, 9),
            Self::LinearDodgeAdd => (14, 10),
            Self::LighterColor => (12, 11),
            Self::Overlay => (19, 12),
            Self::SoftLight => (23, 13),
            Self::HardLight => (8, 14),
            Self::VividLight => (24, 15),
            Self::LinearLight => (15, 16),
            Self::PinLight => (20, 17),
            Self::HardMix => (9, 18),
            Self::Difference => (5, 19),
            Self::Exclusion => (7, 20),
            Self::Subtract => (25, 21),
            Self::Divide => (26, 22),
            Self::Hue => (10, 23),
            Self::Saturation => (21, 24),
            Self::Color => (0, 25),
            Self::Luminosity => (16, 26),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetimeInterpolation {
    #[default]
    Default,
    FrameSampling,
    FrameBlending,
    OpticalFlow,
}

/// Control point on a clip's variable speed ramp curve mapping clip-local timeline seconds
/// to source media seconds (0-based from media start).
///
/// Smooth speed-ramp ease transitions around an interior knot `P = (timeline_sec, source_sec)`
/// are represented by `ease_in_sec` (duration along the incoming segment before `P`) and
/// `ease_out_sec` (duration along the outgoing segment after `P`), matching DaVinci Resolve's
/// `MediaTimemapBA` corner-rounding handles, Premiere Pro's `type=7/8` split speed-ramp keyframes,
/// and Final Cut Pro's OZML `Time Map` segment-transition tangents.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SpeedKeyframe {
    pub timeline_sec: f64,
    pub source_sec: f64,
    /// Smooth speed-ramp ease-in duration (seconds >= 0) before this knot along the incoming segment.
    #[serde(default)]
    pub ease_in_sec: f64,
    /// Smooth speed-ramp ease-out duration (seconds >= 0) after this knot along the outgoing segment.
    #[serde(default)]
    pub ease_out_sec: f64,
}

impl SpeedKeyframe {
    /// Sharp (linear corner) speed keyframe with zero easing.
    pub fn linear(timeline_sec: f64, source_sec: f64) -> Self {
        Self {
            timeline_sec,
            source_sec,
            ease_in_sec: 0.0,
            ease_out_sec: 0.0,
        }
    }

    /// Eased speed keyframe with explicit incoming and outgoing transition durations in seconds.
    pub fn eased(timeline_sec: f64, source_sec: f64, ease_in_sec: f64, ease_out_sec: f64) -> Self {
        Self {
            timeline_sec,
            source_sec,
            ease_in_sec: if ease_in_sec.is_finite() {
                ease_in_sec.max(0.0)
            } else {
                0.0
            },
            ease_out_sec: if ease_out_sec.is_finite() {
                ease_out_sec.max(0.0)
            } else {
                0.0
            },
        }
    }
}

/// Compute non-overlapping `(ease_in_sec, ease_out_sec)` durations for each knot in `pts`.
pub fn clamped_speed_ease_handles(pts: &[SpeedKeyframe]) -> Vec<(f64, f64)> {
    let n = pts.len();
    let mut out = vec![(0.0_f64, 0.0_f64); n];
    if n < 3 {
        return out;
    }
    for i in 1..(n - 1) {
        let dt_prev = (pts[i].timeline_sec - pts[i - 1].timeline_sec).max(0.0);
        let dt_next = (pts[i + 1].timeline_sec - pts[i].timeline_sec).max(0.0);
        let ein = if pts[i].ease_in_sec.is_finite() {
            pts[i].ease_in_sec.clamp(0.0, dt_prev)
        } else {
            0.0
        };
        let eout = if pts[i].ease_out_sec.is_finite() {
            pts[i].ease_out_sec.clamp(0.0, dt_next)
        } else {
            0.0
        };
        out[i] = (ein, eout);
    }
    for i in 0..(n - 1) {
        let dt = (pts[i + 1].timeline_sec - pts[i].timeline_sec).max(0.0);
        let sum = out[i].1 + out[i + 1].0;
        if sum > dt && sum > 1e-9 {
            let scale = dt / sum;
            out[i].1 *= scale;
            out[i + 1].0 *= scale;
        }
    }
    out
}

/// Evaluate a canonical `SpeedKeyframe` curve (`timeline_sec -> source_sec`) at `t`,
/// honoring G1 quadratic-Bezier ease transitions at smoothed interior knots.
pub fn eval_speed_curve(pts: &[SpeedKeyframe], t: f64) -> f64 {
    if pts.is_empty() {
        return 0.0;
    }
    if pts.len() == 1 || t <= pts[0].timeline_sec {
        return pts[0].source_sec;
    }
    let last = pts[pts.len() - 1];
    if t >= last.timeline_sec {
        return last.source_sec;
    }

    let eases = clamped_speed_ease_handles(pts);
    for i in 1..(pts.len() - 1) {
        let (ein, eout) = eases[i];
        if ein <= 1e-6 && eout <= 1e-6 {
            continue;
        }
        let xi = pts[i].timeline_sec;
        let yi = pts[i].source_sec;
        let xa = xi - ein;
        let xb = xi + eout;
        if t >= xa && t <= xb {
            let dt_prev = xi - pts[i - 1].timeline_sec;
            let dt_next = pts[i + 1].timeline_sec - xi;
            let s_in = if dt_prev.abs() > 1e-9 {
                (yi - pts[i - 1].source_sec) / dt_prev
            } else {
                0.0
            };
            let s_out = if dt_next.abs() > 1e-9 {
                (pts[i + 1].source_sec - yi) / dt_next
            } else {
                0.0
            };
            let ya = yi - s_in * ein;
            let yb = yi + s_out * eout;
            let a = eout - ein;
            let u = if a.abs() < 1e-9 {
                ((t - xa) / (ein + eout).max(1e-9)).clamp(0.0, 1.0)
            } else {
                let disc = (ein * ein + a * (t - xa)).max(0.0);
                ((-ein + disc.sqrt()) / a).clamp(0.0, 1.0)
            };
            let om = 1.0 - u;
            return om * om * ya + 2.0 * u * om * yi + u * u * yb;
        }
    }

    for w in pts.windows(2) {
        let (t0, y0) = (w[0].timeline_sec, w[0].source_sec);
        let (t1, y1) = (w[1].timeline_sec, w[1].source_sec);
        if t >= t0 && t <= t1 {
            if (t1 - t0).abs() < 1e-9 {
                return y1;
            }
            let alpha = (t - t0) / (t1 - t0);
            return y0 + (y1 - y0) * alpha;
        }
    }
    last.source_sec
}

/// Result of slicing a full-media speed-ramp curve to a clip's visible timeline window.
#[derive(Debug, Clone)]
pub struct SlicedSpeedCurve {
    pub speed_percent: f64,
    pub reversed: bool,
    pub freeze_hold_sec: Option<f64>,
    pub speed_keyframes: Vec<SpeedKeyframe>,
    pub source_start_sec: f64,
    pub source_end_sec: f64,
    pub source_min_sec: f64,
    pub source_max_sec: f64,
}

/// Slice a speed-ramp curve `pts` (in curve-domain seconds) to the visible clip window
/// `[t_start, t_start + clip_dur_sec]`, shifting `timeline_sec` to 0-based clip-local seconds.
///
/// Simplifies collinear linear interior knots and collapses single-segment slices to constant
/// speed or freeze-frame (`speed_keyframes` empty).
pub fn slice_speed_curve(
    pts: &[SpeedKeyframe],
    t_start: f64,
    clip_dur_sec: f64,
) -> Option<SlicedSpeedCurve> {
    if pts.len() < 2 || !clip_dur_sec.is_finite() || clip_dur_sec <= 1e-6 {
        return None;
    }
    let t0 = t_start.max(0.0);
    let t1 = t0 + clip_dur_sec;
    let eases = clamped_speed_ease_handles(pts);

    let y_start = eval_speed_curve(pts, t0);
    let y_end = eval_speed_curve(pts, t1);

    let mut raw: Vec<SpeedKeyframe> = Vec::with_capacity(pts.len());
    raw.push(SpeedKeyframe::linear(0.0, y_start));
    for (idx, pt) in pts.iter().enumerate() {
        if pt.timeline_sec > t0 + 1e-4 && pt.timeline_sec < t1 - 1e-4 {
            let local_t = pt.timeline_sec - t0;
            let (ein, eout) = eases[idx];
            raw.push(SpeedKeyframe::eased(
                local_t,
                pt.source_sec,
                ein.min(local_t),
                eout.min(clip_dur_sec - local_t),
            ));
        }
    }
    raw.push(SpeedKeyframe::linear(clip_dur_sec, y_end));

    // Remove redundant strictly-collinear linear interior knots.
    let mut out: Vec<SpeedKeyframe> = Vec::with_capacity(raw.len());
    for i in 0..raw.len() {
        if i > 0 && i + 1 < raw.len() {
            let p = raw[i];
            if p.ease_in_sec <= 1e-5 && p.ease_out_sec <= 1e-5 {
                let prev = *out.last().unwrap();
                let next = raw[i + 1];
                let dt1 = p.timeline_sec - prev.timeline_sec;
                let dt2 = next.timeline_sec - p.timeline_sec;
                if dt1 > 1e-6 && dt2 > 1e-6 {
                    let s1 = (p.source_sec - prev.source_sec) / dt1;
                    let s2 = (next.source_sec - p.source_sec) / dt2;
                    if (s1 - s2).abs() < 5e-4 {
                        continue;
                    }
                }
            }
        }
        out.push(raw[i]);
    }

    let source_min_sec = out
        .iter()
        .map(|k| k.source_sec)
        .fold(f64::INFINITY, f64::min)
        .max(0.0);
    let source_max_sec = out
        .iter()
        .map(|k| k.source_sec)
        .fold(0.0_f64, f64::max)
        .max(source_min_sec);

    if out.len() <= 2 {
        let dy = y_end - y_start;
        if dy.abs() < 1e-5 {
            return Some(SlicedSpeedCurve {
                speed_percent: 0.0,
                reversed: false,
                freeze_hold_sec: Some(y_start.max(0.0)),
                speed_keyframes: Vec::new(),
                source_start_sec: y_start.max(0.0),
                source_end_sec: y_start.max(0.0),
                source_min_sec,
                source_max_sec,
            });
        }
        let spd = (dy / clip_dur_sec) * 100.0;
        return Some(SlicedSpeedCurve {
            speed_percent: spd,
            reversed: spd < 0.0,
            freeze_hold_sec: None,
            speed_keyframes: Vec::new(),
            source_start_sec: y_start.max(0.0),
            source_end_sec: y_end.max(0.0),
            source_min_sec,
            source_max_sec,
        });
    }

    let avg_speed = ((y_end - y_start) / clip_dur_sec) * 100.0;
    Some(SlicedSpeedCurve {
        speed_percent: avg_speed,
        reversed: avg_speed < 0.0,
        freeze_hold_sec: None,
        speed_keyframes: out,
        source_start_sec: y_start.max(0.0),
        source_end_sec: y_end.max(0.0),
        source_min_sec,
        source_max_sec,
    })
}

/// Interpolation mode for a parameter animation keyframe (`Linear`, `Hold`, or `Bezier` / Easy Ease).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyframeInterpolation {
    #[default]
    Linear,
    Hold,
    Bezier,
}

impl KeyframeInterpolation {
    pub fn is_linear(&self) -> bool {
        matches!(self, Self::Linear)
    }
}

/// Control point on a clip-local scalar parameter animation curve (opacity %, audio volume dB,
/// scale %, rotation degrees). `time_sec` is 0-based seconds from the clip's timeline start.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ScalarKeyframe {
    pub time_sec: f64,
    pub value: f64,
    #[serde(default, skip_serializing_if = "KeyframeInterpolation::is_linear")]
    pub interpolation: KeyframeInterpolation,
}

impl ScalarKeyframe {
    pub fn linear(time_sec: f64, value: f64) -> Self {
        Self {
            time_sec,
            value,
            interpolation: KeyframeInterpolation::Linear,
        }
    }

    pub fn with_interpolation(
        time_sec: f64,
        value: f64,
        interpolation: KeyframeInterpolation,
    ) -> Self {
        Self {
            time_sec,
            value,
            interpolation,
        }
    }
}

/// Control point on a clip-local 2D point animation curve (position or anchor point).
/// `time_sec` is 0-based seconds from the clip's timeline start.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PointKeyframe {
    pub time_sec: f64,
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "KeyframeInterpolation::is_linear")]
    pub interpolation: KeyframeInterpolation,
}

impl PointKeyframe {
    pub fn linear(time_sec: f64, x: f64, y: f64) -> Self {
        Self {
            time_sec,
            x,
            y,
            interpolation: KeyframeInterpolation::Linear,
        }
    }

    pub fn with_interpolation(
        time_sec: f64,
        x: f64,
        y: f64,
        interpolation: KeyframeInterpolation,
    ) -> Self {
        Self {
            time_sec,
            x,
            y,
            interpolation,
        }
    }
}

/// Canonical silence floor in decibels used when converting between linear amplitude
/// (Premiere Pro / FCP7 XML) and decibel gain (DaVinci Resolve / FCPXML).
pub const AUDIO_SILENCE_DB: f64 = -96.0;

/// Convert audio gain in decibels (`0.0` = unity, `<= -96.0` = silence) to linear amplitude.
pub fn db_to_linear(db: f64) -> f64 {
    if !db.is_finite() || db <= AUDIO_SILENCE_DB {
        0.0
    } else {
        10.0_f64.powf(db.clamp(AUDIO_SILENCE_DB, 24.0) / 20.0)
    }
}

/// Convert linear audio amplitude (`1.0` = 0 dB, `0.0` = silence) to decibels.
pub fn linear_to_db(amp: f64) -> f64 {
    if !amp.is_finite() || amp <= 1.585e-5 {
        AUDIO_SILENCE_DB
    } else {
        (20.0 * amp.log10()).clamp(AUDIO_SILENCE_DB, 24.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerScope {
    #[default]
    Sequence,
    Track,
    Clip,
}

/// Kind of marker (Premiere Pro `DVAMarker.mType` ↔ FCP `<marker>` / `<chapter-marker>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerType {
    #[default]
    Comment,
    Chapter,
    Segmentation,
    WebLink,
    CuePoint,
}

impl MarkerType {
    pub fn is_default(&self) -> bool {
        matches!(self, Self::Comment)
    }

    pub fn as_premiere_type(self) -> &'static str {
        match self {
            Self::Comment => "Comment",
            Self::Chapter => "Chapter",
            Self::Segmentation => "Segmentation",
            Self::WebLink => "WebLink",
            Self::CuePoint => "FLVCuePoint",
        }
    }

    pub fn from_premiere_type(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "chapter" => Self::Chapter,
            "segmentation" => Self::Segmentation,
            "weblink" | "web_link" => Self::WebLink,
            "flvcuepoint" | "cuepoint" | "cue_point" => Self::CuePoint,
            _ => Self::Comment,
        }
    }
}

/// Metadata key on `Project.metadata` storing a JSON array of sequence IDs open in the timeline UI.
pub const META_OPEN_SEQUENCE_IDS: &str = "open_sequence_ids";
/// Metadata key on `Project.metadata` storing the currently active/focused sequence ID.
pub const META_ACTIVE_SEQUENCE_ID: &str = "active_sequence_id";
/// Metadata key on `Sequence.metadata` storing explicit drop-frame timecode flag (`"true"` / `"false"`).
pub const META_SEQ_DROP_FRAME: &str = "drop_frame";
/// Metadata key on `Sequence.metadata` storing interlaced field processing flag (`"true"` / `"false"`).
pub const META_SEQ_INTERLACED: &str = "interlaced";
/// Metadata key on `Sequence.metadata` storing sequence audio sample rate in Hz (e.g. `"48000"`, `"96000"`).
pub const META_SEQ_AUDIO_SAMPLE_RATE: &str = "audio_sample_rate";
/// Metadata key on `Sequence.metadata` storing sequence working color space name.
pub const META_SEQ_COLOR_SPACE: &str = "color_space";

/// Value type of a custom project metadata property (e.g. Premiere `Project.Metadata.Schema`
/// `<xmp_property type="text|integer|real|boolean" .../>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomMetadataType {
    #[default]
    Text,
    Integer,
    Real,
    Boolean,
}

impl CustomMetadataType {
    pub fn as_premiere_type(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Integer => "integer",
            Self::Real => "real",
            Self::Boolean => "boolean",
        }
    }

    pub fn from_premiere_type(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "integer" | "int" => Self::Integer,
            "real" | "float" | "double" => Self::Real,
            "boolean" | "bool" => Self::Boolean,
            _ => Self::Text,
        }
    }
}

/// Canonical project representation shared by every NLE reader & writer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub source_format: NleFormat,
    pub source_path: Option<String>,
    pub color_config: ColorConfig,
    pub scale_to_frame_size: bool,
    pub bins: Vec<ProjectBin>,
    pub media_assets: Vec<MediaAsset>,
    pub sequences: Vec<Sequence>,
    pub metadata: BTreeMap<String, String>,
    /// Custom project metadata schema definitions (`property_name -> display_label`),
    /// preserved across NLEs that support custom/third-party clip metadata (Premiere Pro ↔ Resolve).
    #[serde(default)]
    pub custom_metadata_schema: BTreeMap<String, String>,
    /// Optional value types for custom metadata schema properties (`property_name -> CustomMetadataType`).
    /// Defaults to `CustomMetadataType::Text` when omitted.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_metadata_types: BTreeMap<String, CustomMetadataType>,
}

impl Project {
    /// Ordered list of sequence IDs that were open in the source NLE's timeline panel.
    pub fn open_sequence_ids(&self) -> Vec<String> {
        let Some(raw) = self.metadata.get(META_OPEN_SEQUENCE_IDS) else {
            return Vec::new();
        };
        serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
    }

    /// Store the ordered list of open sequence IDs in project metadata.
    pub fn set_open_sequence_ids(&mut self, ids: &[String]) {
        if ids.is_empty() {
            self.metadata.remove(META_OPEN_SEQUENCE_IDS);
        } else if let Ok(json) = serde_json::to_string(ids) {
            self.metadata.insert(META_OPEN_SEQUENCE_IDS.into(), json);
        }
    }

    /// Currently active/focused sequence ID in the source NLE, if known.
    pub fn active_sequence_id(&self) -> Option<&str> {
        self.metadata
            .get(META_ACTIVE_SEQUENCE_ID)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    /// Store the active/focused sequence ID in project metadata.
    pub fn set_active_sequence_id(&mut self, id: Option<&str>) {
        match id.filter(|s| !s.is_empty()) {
            Some(s) => {
                self.metadata
                    .insert(META_ACTIVE_SEQUENCE_ID.into(), s.to_string());
            }
            None => {
                self.metadata.remove(META_ACTIVE_SEQUENCE_ID);
            }
        }
    }
}

impl Default for Project {
    fn default() -> Self {
        Self {
            name: "Untitled Project".to_string(),
            source_format: NleFormat::PremierePro,
            source_path: None,
            color_config: ColorConfig::default(),
            scale_to_frame_size: true,
            bins: Vec::new(),
            media_assets: Vec::new(),
            sequences: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ColorConfig {
    pub working_space: Option<String>,
    pub output_space: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectBin {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub media_paths: Vec<String>,
    pub sequence_ids: Vec<String>,
    /// Optional bin/folder color label name (e.g. Premiere `BE.Prefs.LabelColors.7`, Resolve `FOLDER_COLOR_*`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_name: Option<String>,
    /// Optional canonical label color preset index (`0..=15`, matching `Clip.label_preset_index`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_preset_index: Option<u8>,
    /// Standard project-panel metadata on this bin (e.g. `Hide`, `Description`, `Comments`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Custom / third-party metadata attached to this bin (e.g. external asset manager folder IDs or user schema fields).
    #[serde(default)]
    pub custom_metadata: BTreeMap<String, String>,
}

/// Per-track Clip Attributes audio channel mapping on a `MediaAsset`
/// (e.g. DaVinci Resolve `VirtualAudioTracksBA`: mono/stereo/5.1 layout, stream/channel indices, muted channels).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioTrackMapping {
    /// Mapped track channel width (`1` = mono, `2` = stereo, `6` = 5.1 surround, etc.).
    pub channels: u32,
    /// Ordered source `(stream_index_1based, channel_in_stream_1based)` pairs mapped into this virtual track.
    pub source_channels: Vec<(u32, u32)>,
    /// Whether this virtual audio track is enabled (`false` = muted in Clip Attributes).
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: String,
    pub name: String,
    pub path: String,
    /// Optional linked proxy media file path (e.g. Resolve Media Pool proxy / Premiere Proxy Media).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_path: Option<String>,
    pub media_kind: MediaKind,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    pub duration_frames: i64,
    pub source_tc_frame: i64,
    pub source_tc_string: String,
    pub audio_channels: u32,
    pub audio_sample_rate: u32,
    /// Optional physical audio stream channel layout of the container (e.g. `[1, 1, 1, 1]` for
    /// 4 discrete mono PCM streams in `.mov`/`.mxf`, `[2]` for a single stereo stream, `[1]` for
    /// a mono `.wav`). Empty when unspecified.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_stream_channels: Vec<u32>,
    /// Optional explicit Clip Attributes audio channel mapping (Resolve `VirtualAudioTracksBA`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_track_mappings: Vec<AudioTrackMapping>,
    pub color_space: Option<String>,
    /// Native video codec identifier (e.g. `"avc1"`, `"hvc1"`, `"apcn"`, `"apch"`), if known.
    #[serde(default)]
    pub video_codec: Option<String>,
    /// Native audio codec identifier (e.g. `"Linear PCM"`, `"AAC"`, `"MP3"`, `"FLAC"`), if known.
    #[serde(default)]
    pub audio_codec: Option<String>,
    /// Clip Attributes alpha interpretation (`Default`, `None` / Ignore Alpha, `Straight`, `Premultiplied`).
    #[serde(default)]
    pub alpha_mode: AlphaMode,
    /// Clip Attributes video data levels (`Auto`, `Video` / legal range, `Full` range).
    #[serde(default)]
    pub data_levels: DataLevels,
    /// Optional overridden pixel aspect ratio (`1.0` = square, `1.3333` = anamorphic, etc.).
    #[serde(default)]
    pub pixel_aspect_ratio: Option<f64>,
    /// Container display rotation in clockwise degrees (`0`, `90`, `180`, `270`), when known
    /// (QuickTime/MP4 `tkhd` matrix, Premiere `OriginalImageOrientationType`, Resolve
    /// `BtVideoInfo/Radiometry` `f19`/`f27`). `width` and `height` always store post-rotation
    /// display dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_deg: Option<u16>,
    /// Optional Media Pool / Project Panel clip color label name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_name: Option<String>,
    /// Optional canonical label color preset index (`0..=15`, matching `Clip.label_preset_index`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_preset_index: Option<u8>,
    /// Optional source clip Mark In point (0-based frame offset relative to media start in `frame_rate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark_in: Option<i64>,
    /// Optional source clip Mark Out point (0-based exclusive frame offset relative to media start in `frame_rate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark_out: Option<i64>,
    /// Source clip markers attached to this media asset (0-based frame offsets relative to media start in `frame_rate`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// Standard file/clip metadata (e.g. Description, Comments, Keywords, Scene, Shot, Take,
    /// Good Take, Hide, Rating, Angle, Camera #, Director, Location, Tape Name, etc.).
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    /// Custom / third-party plugin metadata (Premiere private project metadata ↔ Resolve
    /// third-party clip metadata). Not exported to generic interchange formats.
    #[serde(default)]
    pub custom_metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioBus {
    pub id: String,
    pub name: String,
    /// Channel width (1 = mono, 2 = stereo, 6 = 5.1, etc.). Defaults to 2 (stereo).
    #[serde(default = "default_bus_channels")]
    pub channels: u32,
    /// True for the primary/master output bus (e.g. Resolve Main bus / Premiere MasterTrack).
    #[serde(default)]
    pub is_main: bool,
    /// Optional parent bus ID when this bus routes into another bus (e.g. a submix routed to Main).
    #[serde(default)]
    pub parent_bus_id: Option<String>,
}

fn default_bus_channels() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sequence {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: SequenceKind,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    pub duration_frames: i64,
    /// Timeline start timecode offset in sequence frames (e.g. 86400 for 01:00:00:00 @ 24fps).
    /// All clip/transition/marker frame coordinates inside `Sequence` are 0-based relative to this offset.
    #[serde(default)]
    pub start_tc_frame: i64,
    pub mark_in: Option<i64>,
    pub mark_out: Option<i64>,
    pub video_tracks: Vec<Track>,
    pub audio_tracks: Vec<Track>,
    /// Subtitle / caption tracks attached to this sequence.
    #[serde(default)]
    pub subtitle_tracks: Vec<SubtitleTrack>,
    /// Audio mixer buses / submixes (main mix + submix stems) and their bus-to-bus routing.
    #[serde(default)]
    pub audio_buses: Vec<AudioBus>,
    pub markers: Vec<Marker>,
    pub metadata: BTreeMap<String, String>,
}

impl Sequence {
    /// Explicit drop-frame timecode setting (`Some(true)` = DF, `Some(false)` = NDF, `None` = rate default).
    pub fn drop_frame(&self) -> Option<bool> {
        let raw = self.metadata.get(META_SEQ_DROP_FRAME)?.trim();
        if raw.eq_ignore_ascii_case("true") || raw == "1" {
            Some(true)
        } else if raw.eq_ignore_ascii_case("false") || raw == "0" {
            Some(false)
        } else {
            None
        }
    }

    pub fn set_drop_frame(&mut self, drop_frame: Option<bool>) {
        match drop_frame {
            Some(v) => {
                self.metadata
                    .insert(META_SEQ_DROP_FRAME.into(), v.to_string());
            }
            None => {
                self.metadata.remove(META_SEQ_DROP_FRAME);
            }
        }
    }

    /// True if this sequence uses interlaced field processing (e.g. `50i` / `25i` / `59.94i` / `29.97i`).
    pub fn is_interlaced(&self) -> bool {
        self.metadata
            .get(META_SEQ_INTERLACED)
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
    }

    pub fn set_interlaced(&mut self, interlaced: bool) {
        if interlaced {
            self.metadata
                .insert(META_SEQ_INTERLACED.into(), "true".into());
        } else {
            self.metadata.remove(META_SEQ_INTERLACED);
        }
    }

    /// Optional sequence audio sample rate in Hz (e.g. `48000`, `96000`).
    pub fn audio_sample_rate(&self) -> Option<u32> {
        self.metadata
            .get(META_SEQ_AUDIO_SAMPLE_RATE)?
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&hz| hz >= 8_000)
    }

    pub fn set_audio_sample_rate(&mut self, sample_rate: Option<u32>) {
        match sample_rate.filter(|&hz| hz >= 8_000) {
            Some(hz) => {
                self.metadata
                    .insert(META_SEQ_AUDIO_SAMPLE_RATE.into(), hz.to_string());
            }
            None => {
                self.metadata.remove(META_SEQ_AUDIO_SAMPLE_RATE);
            }
        }
    }

    pub fn total_clip_count(&self) -> usize {
        self.video_tracks
            .iter()
            .map(|t| t.clips.len())
            .sum::<usize>()
            + self
                .audio_tracks
                .iter()
                .map(|t| t.clips.len())
                .sum::<usize>()
    }

    pub fn computed_duration_frames(&self) -> i64 {
        let clip_max = self
            .video_tracks
            .iter()
            .chain(self.audio_tracks.iter())
            .flat_map(|t| t.clips.iter())
            .map(|c| c.end_frame)
            .chain(
                self.subtitle_tracks
                    .iter()
                    .flat_map(|t| t.cues.iter())
                    .map(|c| c.end_frame),
            )
            .max()
            .unwrap_or(0);
        self.duration_frames.max(clip_max)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub index: usize,
    pub kind: TrackKind,
    pub name: String,
    pub enabled: bool,
    pub locked: bool,
    pub muted: bool,
    pub solo: bool,
    /// Audio track channel count (0 = unspecified, 1 = mono, 2 = stereo, 6 = 5.1). Ignored for video tracks.
    #[serde(default)]
    pub audio_channels: u32,
    /// Optional ID of the primary `AudioBus` this audio track routes to (`None` = main/master bus).
    #[serde(default)]
    pub output_bus_id: Option<String>,
    /// Optional additional direct output `AudioBus` IDs (Resolve Fairlight multi-bus output `0x40C..0x414`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_output_bus_ids: Vec<String>,
    /// Optional auxiliary/send `AudioBus` IDs (Resolve Fairlight FlexBus sends `0x401..0x40A`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub send_bus_ids: Vec<String>,
    /// Track-level mixer fader gain in decibels (`0.0` = unity 0 dB). Ignored for video tracks.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub volume_db: f64,
    /// Track-level mixer stereo pan/balance in `-100.0..=100.0` (`0.0` = center). Ignored for video tracks.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub pan: f64,
    pub clips: Vec<Clip>,
    pub transitions: Vec<Transition>,
    pub markers: Vec<Marker>,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            index: 1,
            kind: TrackKind::Video,
            name: String::new(),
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
            clips: Vec::new(),
            transitions: Vec::new(),
            markers: Vec::new(),
        }
    }
}

fn is_zero_f64(v: &f64) -> bool {
    !v.is_finite() || v.abs() < 1e-9
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clip {
    pub id: String,
    pub name: String,
    pub media_id: String,
    pub media_path: String,
    pub media_kind: MediaKind,
    #[serde(default)]
    pub source_kind: ClipSourceKind,
    /// Active multicam camera/angle name or ID when `source_kind == ClipSourceKind::MulticamClip`.
    #[serde(default)]
    pub active_angle: Option<String>,
    pub start_frame: i64,
    pub end_frame: i64,
    /// Optional sample-accurate timeline start offset in Adobe ticks (`254,016,000,000` ticks/sec),
    /// 0-based relative to `Sequence.start_tc_frame`, used when an audio clip is trimmed to a
    /// sub-frame position (Premiere "Show Audio Time Units" ↔ Resolve `frame|<f64le>` `<Start>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ticks: Option<i64>,
    /// Optional sample-accurate timeline exclusive end offset in Adobe ticks (`254,016,000,000` ticks/sec),
    /// 0-based relative to `Sequence.start_tc_frame`, used for sub-frame audio trims.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ticks: Option<i64>,
    pub source_in_frame: i64,
    pub source_out_frame: i64,
    pub source_in_ticks: Option<i64>,
    pub source_out_ticks: Option<i64>,
    pub source_fps: Rational,
    pub source_width: u32,
    pub source_height: u32,
    pub speed_percent: f64,
    pub reversed: bool,
    /// Optional multi-point variable speed ramp curve (`timeline_sec -> source_sec`).
    /// Empty for constant-speed / freeze clips.
    #[serde(default)]
    pub speed_keyframes: Vec<SpeedKeyframe>,
    /// Retime frame interpolation mode (`FrameSampling` / `FrameBlending` / `OpticalFlow`).
    #[serde(default)]
    pub retime_interpolation: RetimeInterpolation,
    /// Whether audio pitch preservation is explicitly enabled/disabled for retimed audio clips
    /// (Premiere `MaintainAudioPitch` / `AudioTimeScalerSettings.mp`, FCP `Preserve Pitch`).
    #[serde(default)]
    pub maintain_audio_pitch: Option<bool>,
    pub enabled: bool,
    pub audio_channel: u32,
    /// Optional explicit per-clip 1-based `(stream_1based, chan_in_stream_1based)` source audio
    /// channel routing (e.g. `[(1, 2)]` for a mono clip sourced from Ch 2 of a stereo file, or
    /// `[(3, 1), (4, 1)]` for a stereo clip sourced from discrete mono Streams 3 & 4).
    /// Empty when using legacy `audio_channel` + track-width defaults.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_source_channels: Vec<(u32, u32)>,
    pub link_group_id: Option<String>,
    pub label_name: Option<String>,
    pub label_preset_index: Option<u8>,
    pub motion: MotionTransform,
    pub opacity: f64,
    /// Optional clip-local opacity animation curve (`time_sec -> 0.0..=100.0`).
    #[serde(default)]
    pub opacity_keyframes: Vec<ScalarKeyframe>,
    #[serde(default)]
    pub blend_mode: BlendMode,
    /// Clip-level audio gain in decibels (`0.0` = unity 0 dB, `-96.0` = silent).
    #[serde(default)]
    pub volume_db: f64,
    /// Optional clip-local audio volume animation curve (`time_sec -> dB`).
    #[serde(default)]
    pub volume_keyframes: Vec<ScalarKeyframe>,
    /// Clip-level stereo pan / balance in `-100.0..=100.0` (`-100` = full left, `0` = center, `+100` = full right).
    #[serde(default)]
    pub pan: f64,
    /// Optional clip-local pan / balance animation curve (`time_sec -> -100.0..=100.0`).
    #[serde(default)]
    pub pan_keyframes: Vec<ScalarKeyframe>,
    /// Clip-level audio pitch shift in semitones (`0.0` = neutral, typically `-24.0..=24.0`).
    #[serde(default)]
    pub pitch_semitones: f64,
    /// Clip-level fade-in handle duration in sequence frames (audio volume fade on audio clips,
    /// opacity fade on video clips).
    #[serde(default)]
    pub fade_in_frames: i64,
    /// Clip-level fade-out handle duration in sequence frames (audio volume fade on audio clips,
    /// opacity fade on video clips).
    #[serde(default)]
    pub fade_out_frames: i64,
    /// Optional audio fade-in curve Bezier handle coordinates `(x, y)` (Resolve `Filter 124 Param 99`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_curve: Option<[f64; 2]>,
    /// Optional audio fade-out curve Bezier handle coordinates `(x, y)` (Resolve `Filter 124 Param 100`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out_curve: Option<[f64; 2]>,
    pub lumetri_effects: Vec<LumetriData>,
    pub effects: Vec<EffectInstance>,
    pub markers: Vec<Marker>,
    /// Title text & styling when `source_kind == ClipSourceKind::Title`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_data: Option<TitleData>,
    /// Solid color fill when `source_kind == ClipSourceKind::SolidColor`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_color: Option<SolidColorData>,
}

impl Default for Clip {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            media_id: String::new(),
            media_path: String::new(),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::Media,
            active_angle: None,
            start_frame: 0,
            end_frame: 0,
            start_ticks: None,
            end_ticks: None,
            source_in_frame: 0,
            source_out_frame: 0,
            source_in_ticks: None,
            source_out_ticks: None,
            source_fps: Rational::FPS_25,
            source_width: 0,
            source_height: 0,
            speed_percent: 100.0,
            reversed: false,
            speed_keyframes: Vec::new(),
            retime_interpolation: RetimeInterpolation::Default,
            maintain_audio_pitch: None,
            enabled: true,
            audio_channel: 0,
            audio_source_channels: Vec::new(),
            link_group_id: None,
            label_name: None,
            label_preset_index: None,
            motion: MotionTransform::default(),
            opacity: 100.0,
            opacity_keyframes: Vec::new(),
            blend_mode: BlendMode::Normal,
            volume_db: 0.0,
            volume_keyframes: Vec::new(),
            pan: 0.0,
            pan_keyframes: Vec::new(),
            pitch_semitones: 0.0,
            fade_in_frames: 0,
            fade_out_frames: 0,
            fade_in_curve: None,
            fade_out_curve: None,
            lumetri_effects: Vec::new(),
            effects: Vec::new(),
            markers: Vec::new(),
            title_data: None,
            solid_color: None,
        }
    }
}

impl Clip {
    pub fn duration_frames(&self) -> i64 {
        self.end_frame.saturating_sub(self.start_frame).max(0)
    }
}

/// 4-corner perspective distort offsets (e.g. Final Cut Pro `<adjust-corners>`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CornerPin {
    pub top_left: (f64, f64),
    pub top_right: (f64, f64),
    pub bot_left: (f64, f64),
    pub bot_right: (f64, f64),
}

impl CornerPin {
    pub fn is_identity(&self) -> bool {
        self.top_left.0.abs() < 1e-6
            && self.top_left.1.abs() < 1e-6
            && self.top_right.0.abs() < 1e-6
            && self.top_right.1.abs() < 1e-6
            && self.bot_left.0.abs() < 1e-6
            && self.bot_left.1.abs() < 1e-6
            && self.bot_right.0.abs() < 1e-6
            && self.bot_right.1.abs() < 1e-6
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MotionTransform {
    pub scale: f64,
    pub scale_y: Option<f64>,
    pub position_x: f64,
    pub position_y: f64,
    pub rotation: f64,
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub crop_left: f64,
    pub crop_right: f64,
    pub crop_top: f64,
    pub crop_bottom: f64,
    /// Crop edge softness / feather in `-100.0..=100.0` (`0.0` = sharp edge, negative = inward
    /// softness, positive = outward softness; Resolve `Filter 6 Param 58`, Premiere `AECrop` Edge Feather).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub crop_softness: f64,
    /// 3D perspective X-axis pitch tilt (Resolve `Filter 4 Param 45`).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub pitch: f64,
    /// 3D perspective Y-axis yaw tilt (Resolve `Filter 4 Param 46`).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub yaw: f64,
    /// Optional 4-corner perspective distort offsets (FCPXML `<adjust-corners>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_pin: Option<CornerPin>,
    /// Horizontal mirror flip (`FlipX` in Resolve, `AE.ADBE Horizontal Flip` in Premiere).
    #[serde(default)]
    pub flip_h: bool,
    /// Vertical mirror flip (`FlipY` in Resolve, `AE.ADBE Vertical Flip` in Premiere).
    #[serde(default)]
    pub flip_v: bool,
    pub has_keyframes: bool,
    /// Optional clip-local position animation curve (`x`, `y` normalized like `position_x`/`position_y`).
    #[serde(default)]
    pub position_keyframes: Vec<PointKeyframe>,
    /// Optional clip-local uniform / X scale animation curve (`value` in percent, e.g. `100.0`).
    #[serde(default)]
    pub scale_keyframes: Vec<ScalarKeyframe>,
    /// Optional clip-local non-uniform Y scale animation curve (`value` in percent).
    #[serde(default)]
    pub scale_y_keyframes: Vec<ScalarKeyframe>,
    /// Optional clip-local rotation animation curve (`value` in degrees CW-positive).
    #[serde(default)]
    pub rotation_keyframes: Vec<ScalarKeyframe>,
    /// Optional clip-local anchor point animation curve (`x`, `y` normalized like `anchor_x`/`anchor_y`).
    #[serde(default)]
    pub anchor_keyframes: Vec<PointKeyframe>,
    /// Optional clip-local crop edge animation curves (`value` in percent `0..=100`).
    #[serde(default)]
    pub crop_left_keyframes: Vec<ScalarKeyframe>,
    #[serde(default)]
    pub crop_right_keyframes: Vec<ScalarKeyframe>,
    #[serde(default)]
    pub crop_top_keyframes: Vec<ScalarKeyframe>,
    #[serde(default)]
    pub crop_bottom_keyframes: Vec<ScalarKeyframe>,
}

impl Default for MotionTransform {
    fn default() -> Self {
        Self {
            scale: 100.0,
            scale_y: None,
            position_x: 0.0,
            position_y: 0.0,
            rotation: 0.0,
            anchor_x: 0.0,
            anchor_y: 0.0,
            crop_left: 0.0,
            crop_right: 0.0,
            crop_top: 0.0,
            crop_bottom: 0.0,
            crop_softness: 0.0,
            pitch: 0.0,
            yaw: 0.0,
            corner_pin: None,
            flip_h: false,
            flip_v: false,
            has_keyframes: false,
            position_keyframes: Vec::new(),
            scale_keyframes: Vec::new(),
            scale_y_keyframes: Vec::new(),
            rotation_keyframes: Vec::new(),
            anchor_keyframes: Vec::new(),
            crop_left_keyframes: Vec::new(),
            crop_right_keyframes: Vec::new(),
            crop_top_keyframes: Vec::new(),
            crop_bottom_keyframes: Vec::new(),
        }
    }
}

impl MotionTransform {
    pub fn has_explicit_keyframes(&self) -> bool {
        self.position_keyframes.len() > 1
            || self.scale_keyframes.len() > 1
            || self.scale_y_keyframes.len() > 1
            || self.rotation_keyframes.len() > 1
            || self.anchor_keyframes.len() > 1
            || self.crop_left_keyframes.len() > 1
            || self.crop_right_keyframes.len() > 1
            || self.crop_top_keyframes.len() > 1
            || self.crop_bottom_keyframes.len() > 1
    }

    pub fn has_any_keyframes(&self) -> bool {
        self.has_keyframes || self.has_explicit_keyframes()
    }

    pub fn is_identity(&self) -> bool {
        (self.scale - 100.0).abs() < 1e-6
            && self.scale_y.is_none()
            && self.position_x.abs() < 1e-6
            && self.position_y.abs() < 1e-6
            && self.rotation.abs() < 1e-6
            && self.anchor_x.abs() < 1e-6
            && self.anchor_y.abs() < 1e-6
            && self.crop_left.abs() < 1e-6
            && self.crop_right.abs() < 1e-6
            && self.crop_top.abs() < 1e-6
            && self.crop_bottom.abs() < 1e-6
            && self.crop_softness.abs() < 1e-6
            && self.pitch.abs() < 1e-6
            && self.yaw.abs() < 1e-6
            && self.corner_pin.as_ref().is_none_or(CornerPin::is_identity)
            && !self.flip_h
            && !self.flip_v
            && !self.has_any_keyframes()
    }
}

/// Single three-way color wheel value in Premiere Lumetri HSL polar coordinates.
/// Neutral is `hue_deg = 0.0`, `luma = 0.5`, `saturation = 0.0`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorWheel {
    /// Hue angle in degrees `[0.0, 360.0)` (`0° = Red, 120° = Green, 240° = Blue`).
    pub hue_deg: f64,
    /// Luminance slider `[0.0, 1.0]`, neutral `0.5`.
    pub luma: f64,
    /// Chroma radius / saturation `[0.0, 1.0]`, neutral `0.0`.
    pub saturation: f64,
}

impl Default for ColorWheel {
    fn default() -> Self {
        Self {
            hue_deg: 0.0,
            luma: 0.5,
            saturation: 0.0,
        }
    }
}

impl ColorWheel {
    pub fn is_neutral(&self) -> bool {
        (self.luma - 0.5).abs() < 1e-6 && self.saturation.abs() < 1e-6
    }
}

/// Single control point on a normalized `[0.0..=1.0]` tone/color curve (`x` = input, `y` = output).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorCurvePoint {
    pub x: f64,
    pub y: f64,
}

/// Custom RGB + Luma tone curves (Resolve Color Page Custom Curves `0x8600_0506..0509` ↔ Lumetri RGB Curves).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorCurves {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub luma: Vec<ColorCurvePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub red: Vec<ColorCurvePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub green: Vec<ColorCurvePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blue: Vec<ColorCurvePoint>,
}

impl ColorCurves {
    pub fn is_empty(&self) -> bool {
        self.luma.is_empty()
            && self.red.is_empty()
            && self.green.is_empty()
            && self.blue.is_empty()
    }
}

/// Hue / Saturation / Luma secondary curves (Premiere Lumetri `PID=42, 106, 108, 110, 112`,
/// Resolve Color Page Hue vs Hue / Hue vs Sat / Hue vs Lum / Lum vs Sat / Sat vs Sat,
/// FCP Hue/Saturation Curves).
///
/// Control points store `x ∈ [0.0, 1.0]` along the horizontal axis and `y ∈ [-1.0, 1.0]`
/// as the signed vertical delta from neutral (`0.0`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HueSatCurves {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hue_vs_sat: Vec<ColorCurvePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hue_vs_hue: Vec<ColorCurvePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hue_vs_luma: Vec<ColorCurvePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub luma_vs_sat: Vec<ColorCurvePoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sat_vs_sat: Vec<ColorCurvePoint>,
    /// Resolve Color Page `Sat vs Lum` secondary curve (`0x8600_0405`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sat_vs_luma: Vec<ColorCurvePoint>,
}

impl HueSatCurves {
    pub fn is_empty(&self) -> bool {
        self.hue_vs_sat.is_empty()
            && self.hue_vs_hue.is_empty()
            && self.hue_vs_luma.is_empty()
            && self.luma_vs_sat.is_empty()
            && self.sat_vs_sat.is_empty()
            && self.sat_vs_luma.is_empty()
    }
}

/// Single zone in Resolve's HDR Color Wheels palette (`Global`, `Light`, `Shadow`, etc.).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HdrZoneData {
    pub name: String,
    #[serde(default)]
    pub exposure: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
}

/// Resolve HDR Color Wheels node settings (`0x8600_0301..0309`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HdrGradeData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zones: Vec<HdrZoneData>,
}

impl HdrGradeData {
    pub fn is_empty(&self) -> bool {
        self.contrast.is_none()
            && self.pivot.is_none()
            && self.saturation.is_none()
            && self.zones.is_empty()
    }
}

/// Single hue slice in Resolve's ColorSlice palette (`Skin`, `Red`, `Yellow`, `Green`, `Cyan`, `Blue`, `Magenta`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorSliceEntry {
    pub density: f64,
    pub saturation: f64,
    pub hue: f64,
}

/// Resolve ColorSlice palette settings (`0x8600_0600..0607`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorSliceData {
    #[serde(default)]
    pub globals: [f64; 6],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slices: Vec<ColorSliceEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tail_bytes: Vec<u8>,
}

impl ColorSliceData {
    pub fn is_empty(&self) -> bool {
        self.slices.is_empty() && self.globals.iter().all(|v| v.abs() < 1e-6)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LumetriData {
    pub order: usize,
    pub display_name: String,
    pub exposure: Option<f64>,
    pub contrast: Option<f64>,
    pub saturation: Option<f64>,
    /// Primary Hue rotation in degrees `[-180.0..=180.0]` (`0.0` = neutral, Resolve UI `50.0`).
    #[serde(default)]
    pub hue: Option<f64>,
    pub temperature: Option<f64>,
    pub tint: Option<f64>,
    pub highlights: Option<f64>,
    pub shadows: Option<f64>,
    pub whites: Option<f64>,
    pub blacks: Option<f64>,
    /// Creative Vibrance (`-100..100`) ↔ Resolve Primary Color Boost (`-100..100`).
    #[serde(default)]
    pub vibrance: Option<f64>,
    /// Creative Sharpen (`-100..100`) ↔ Resolve Primary Mid/Detail (`-100..100`).
    #[serde(default)]
    pub sharpen: Option<f64>,
    /// Color Wheels & Match Shadows wheel ↔ Resolve Primary Lift wheel.
    #[serde(default)]
    pub shadows_wheel: Option<ColorWheel>,
    /// Color Wheels & Match Midtones wheel ↔ Resolve Primary Gamma wheel.
    #[serde(default)]
    pub midtones_wheel: Option<ColorWheel>,
    /// Color Wheels & Match Highlights wheel ↔ Resolve Primary Gain wheel.
    #[serde(default)]
    pub highlights_wheel: Option<ColorWheel>,
    /// Optional Resolve Primary Offset RGB `[dR, dG, dB]` in DRX space (`(ui - 25.0) / 25.0`).
    #[serde(default)]
    pub offset_rgb: Option<[f64; 3]>,
    /// Optional Custom RGB + Luma curves (Resolve Custom Curves `0x8600_0506..0509` ↔ Lumetri RGB Curves `PID=39`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curves: Option<ColorCurves>,
    /// Optional Hue/Saturation/Luma curves (Premiere Lumetri `PID=42/106/108/110/112` ↔ Resolve/FCP Hue/Sat curves).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue_sat_curves: Option<HueSatCurves>,
    /// Optional Resolve Color Page Blur/Sharpen radius delta `[R, G, B]` from neutral `0.50`
    /// (negative = Sharpen, e.g. `-0.02` = UI `0.48`; positive = Blur).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_radius_rgb: Option<[f64; 3]>,
    /// Optional Resolve HDR Color Wheels node data (`0x8600_0301..0309`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr_grade: Option<HdrGradeData>,
    /// Optional Resolve ColorSlice hue/density/saturation palette (`0x8600_0600..0607`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_slice: Option<ColorSliceData>,
    /// Optional masks (Resolve Color Page Power Windows ↔ Premiere Lumetri `AE.ADBE AEMask2`
    /// effect masks, including tracked keyframes and negative/occlusion subtraction masks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<crate::mask::MaskLayer>,
    pub is_animated: bool,
    pub unmapped_controls: Vec<String>,
}

impl LumetriData {
    pub fn has_primary_adjustments(&self) -> bool {
        self.exposure.is_some_and(|v| v.abs() > 1e-6)
            || self.contrast.is_some_and(|v| v.abs() > 1e-6)
            || self.saturation.is_some_and(|v| (v - 100.0).abs() > 1e-6)
            || self.hue.is_some_and(|v| v.abs() > 1e-6)
            || self.temperature.is_some_and(|v| v.abs() > 1e-6)
            || self.tint.is_some_and(|v| v.abs() > 1e-6)
            || self.highlights.is_some_and(|v| v.abs() > 1e-6)
            || self.shadows.is_some_and(|v| v.abs() > 1e-6)
            || self.whites.is_some_and(|v| v.abs() > 1e-6)
            || self.blacks.is_some_and(|v| v.abs() > 1e-6)
            || self.vibrance.is_some_and(|v| v.abs() > 1e-6)
            || self.sharpen.is_some_and(|v| v.abs() > 1e-6)
            || self.shadows_wheel.is_some_and(|w| !w.is_neutral())
            || self.midtones_wheel.is_some_and(|w| !w.is_neutral())
            || self.highlights_wheel.is_some_and(|w| !w.is_neutral())
            || self
                .offset_rgb
                .is_some_and(|rgb| rgb.iter().any(|v| v.abs() > 1e-6))
            || self.curves.as_ref().is_some_and(|c| !c.is_empty())
            || self.hue_sat_curves.as_ref().is_some_and(|c| !c.is_empty())
            || self
                .blur_radius_rgb
                .is_some_and(|rgb| rgb.iter().any(|v| v.abs() > 1e-6))
            || self.hdr_grade.as_ref().is_some_and(|h| !h.is_empty())
            || self.color_slice.as_ref().is_some_and(|cs| !cs.is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectInstance {
    pub id: String,
    pub match_name: String,
    pub display_name: String,
    pub category: EffectCategory,
    pub media_kind: TrackKind,
    pub enabled: bool,
    pub is_intrinsic: bool,
    pub is_animated: bool,
    pub parameters: Vec<EffectParameter>,
    /// Optional masks (positive shapes, negative/occlusion subtraction masks, tracked paths,
    /// or AI masks) restricting where this effect applies on the clip.
    #[serde(default)]
    pub masks: Vec<crate::mask::MaskLayer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectParameter {
    pub id: String,
    pub name: String,
    pub value: String,
    pub is_animated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Transition {
    pub name: String,
    pub effect_id: String,
    pub start_frame: i64,
    pub end_frame: i64,
    pub alignment: String,
    /// Optional structured transition settings (`direction`, `motion_blur`, `border`, `feather`,
    /// `ease`, `dip_color`, `fade_curve`, etc.) preserved across formats.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Marker {
    pub frame: i64,
    pub duration_frames: i64,
    pub name: String,
    pub comment: String,
    pub color: String,
    pub scope: MarkerScope,
    /// Marker kind (`Comment` default; `Chapter` ↔ FCP `<chapter-marker>` / Premiere `"Chapter"`;
    /// `Segmentation`, `WebLink`, `CuePoint` for Premiere DVAMarker preservation).
    #[serde(default, skip_serializing_if = "MarkerType::is_default")]
    pub marker_type: MarkerType,
    /// Optional marker keywords (DaVinci Resolve marker keywords `f2` ↔ FCP range `<keyword>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// Optional extra marker properties (e.g. Premiere `WebLink` `location`/`target`,
    /// `FLVCuePoint` `cue_point_type` and custom cue key/value parameters).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_zero_f64_treats_non_finite_and_tiny_values_as_zero() {
        assert!(is_zero_f64(&0.0));
        assert!(is_zero_f64(&-0.0));
        assert!(is_zero_f64(&1e-12));
        assert!(is_zero_f64(&f64::NAN));
        assert!(is_zero_f64(&f64::INFINITY));
        assert!(is_zero_f64(&f64::NEG_INFINITY));
        assert!(!is_zero_f64(&1.0));
        assert!(!is_zero_f64(&-15.5));

        let motion = MotionTransform {
            crop_softness: f64::NAN,
            pitch: f64::INFINITY,
            yaw: f64::NEG_INFINITY,
            ..Default::default()
        };
        let json = serde_json::to_string(&motion).expect("serialize motion with non-finite fields");
        assert!(!json.contains("crop_softness"));
        assert!(!json.contains("pitch"));
        assert!(!json.contains("yaw"));
    }
}
