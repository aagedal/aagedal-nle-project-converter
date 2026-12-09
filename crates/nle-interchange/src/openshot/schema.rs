//! OpenShot (`.osp`) JSON project schema types & enum conversions, derived directly
//! from `OpenShot/openshot-qt` (`project_data.py`, `json_data.py`, `direct_text.py`,
//! `assets.py`) and `OpenShot/libopenshot` (`Clip.cpp`, `EffectBase.cpp`, `ReaderBase.cpp`,
//! `Point.cpp`, `Enums.h`, `ChannelLayouts.h`, `Profiles.cpp`, `effects/*`, `audio_effects/*`).

use nle_core::{BlendMode, KeyframeInterpolation, Rational};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};

/// Target OpenShot version stamped when writing `.osp` files.
pub const OPENSHOT_QT_VERSION: &str = "4.3.0";
/// Target libopenshot version stamped when writing `.osp` files.
pub const LIBOPENSHOT_VERSION: &str = "1.3.0";

/// OpenShot `GravityType` (`libopenshot/src/Enums.h`).
pub const GRAVITY_TOP_LEFT: i32 = 0;
pub const GRAVITY_TOP: i32 = 1;
pub const GRAVITY_TOP_RIGHT: i32 = 2;
pub const GRAVITY_LEFT: i32 = 3;
pub const GRAVITY_CENTER: i32 = 4;
pub const GRAVITY_RIGHT: i32 = 5;
pub const GRAVITY_BOTTOM_LEFT: i32 = 6;
pub const GRAVITY_BOTTOM: i32 = 7;
pub const GRAVITY_BOTTOM_RIGHT: i32 = 8;

/// OpenShot `ScaleType` (`libopenshot/src/Enums.h`).
pub const SCALE_CROP: i32 = 0;
pub const SCALE_FIT: i32 = 1;
pub const SCALE_STRETCH: i32 = 2;
pub const SCALE_NONE: i32 = 3;

/// OpenShot `InterpolationType` (`libopenshot/src/Point.h`).
pub const INTERP_BEZIER: i32 = 0;
pub const INTERP_LINEAR: i32 = 1;
pub const INTERP_CONSTANT: i32 = 2;

/// OpenShot `ChannelLayout` (`libopenshot/src/ChannelLayouts.h` / FFmpeg `AV_CH_LAYOUT_*`).
pub const LAYOUT_MONO: i64 = 4; // AV_CH_LAYOUT_MONO
pub const LAYOUT_STEREO: i64 = 3; // AV_CH_LAYOUT_STEREO
pub const LAYOUT_5POINT1: i64 = 63; // AV_CH_LAYOUT_5POINT1 (or 1551 for 5.1 side)

pub fn openshot_interp_to_ir(v: i32) -> KeyframeInterpolation {
    match v {
        INTERP_BEZIER => KeyframeInterpolation::Bezier,
        INTERP_CONSTANT => KeyframeInterpolation::Hold,
        _ => KeyframeInterpolation::Linear,
    }
}

pub fn ir_interp_to_openshot(v: KeyframeInterpolation) -> i32 {
    match v {
        KeyframeInterpolation::Bezier => INTERP_BEZIER,
        KeyframeInterpolation::Linear => INTERP_LINEAR,
        KeyframeInterpolation::Hold => INTERP_CONSTANT,
    }
}

/// Convert OpenShot `CompositeType` (`libopenshot/src/Enums.h`) to canonical [`BlendMode`].
pub fn openshot_composite_to_blend(code: i32) -> BlendMode {
    match code {
        12 => BlendMode::LinearDodgeAdd, // COMPOSITE_PLUS
        13 => BlendMode::Multiply,       // COMPOSITE_MULTIPLY
        14 => BlendMode::Screen,         // COMPOSITE_SCREEN
        15 => BlendMode::Overlay,        // COMPOSITE_OVERLAY
        16 => BlendMode::Darken,         // COMPOSITE_DARKEN
        17 => BlendMode::Lighten,        // COMPOSITE_LIGHTEN
        18 => BlendMode::ColorDodge,     // COMPOSITE_COLOR_DODGE
        19 => BlendMode::ColorBurn,      // COMPOSITE_COLOR_BURN
        20 => BlendMode::HardLight,      // COMPOSITE_HARD_LIGHT
        21 => BlendMode::SoftLight,      // COMPOSITE_SOFT_LIGHT
        22 => BlendMode::Difference,     // COMPOSITE_DIFFERENCE
        23 => BlendMode::Exclusion,      // COMPOSITE_EXCLUSION
        _ => BlendMode::Normal,          // COMPOSITE_SOURCE_OVER (0) and Porter-Duff modes
    }
}

/// Convert canonical [`BlendMode`] to OpenShot `CompositeType` (`libopenshot/src/Enums.h`).
pub fn blend_to_openshot_composite(mode: BlendMode) -> i32 {
    match mode {
        BlendMode::LinearDodgeAdd => 12,
        BlendMode::Multiply => 13,
        BlendMode::Screen => 14,
        BlendMode::Overlay => 15,
        BlendMode::Darken | BlendMode::DarkerColor => 16,
        BlendMode::Lighten | BlendMode::LighterColor => 17,
        BlendMode::ColorDodge => 18,
        BlendMode::ColorBurn | BlendMode::LinearBurn => 19,
        BlendMode::HardLight
        | BlendMode::VividLight
        | BlendMode::LinearLight
        | BlendMode::PinLight
        | BlendMode::HardMix => 20,
        BlendMode::SoftLight => 21,
        BlendMode::Difference | BlendMode::Subtract => 22,
        BlendMode::Exclusion => 23,
        _ => 0,
    }
}

pub fn channels_to_openshot_layout(channels: u32) -> i64 {
    match channels {
        1 => LAYOUT_MONO,
        6 => LAYOUT_5POINT1,
        _ => LAYOUT_STEREO,
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct OsFraction {
    #[serde(default)]
    pub num: i64,
    #[serde(default = "default_den")]
    pub den: i64,
}

fn default_den() -> i64 {
    1
}

impl OsFraction {
    pub fn new(num: i64, den: i64) -> Self {
        Self { num, den: den.max(1) }
    }

    pub fn to_rational(self) -> Option<Rational> {
        if self.num > 0 && self.den > 0 {
            Some(Rational::new(self.num, self.den))
        } else {
            None
        }
    }

    /// Convert to an FPS `Rational`, rejecting implausible values outside `(0.001..=1000.0)`.
    pub fn to_fps_rational(self) -> Option<Rational> {
        if self.num > 0 && self.den > 0 {
            let fps = self.num as f64 / self.den as f64;
            if fps.is_finite() && (0.001..=1000.0).contains(&fps) {
                return Some(Rational::new(self.num, self.den));
            }
        }
        None
    }

    pub fn to_f64(self) -> Option<f64> {
        if self.num > 0 && self.den > 0 {
            Some(self.num as f64 / self.den as f64)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct OsCoordinate {
    #[serde(rename = "X", default)]
    pub x: f64,
    #[serde(rename = "Y", default)]
    pub y: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsPoint {
    #[serde(default)]
    pub co: OsCoordinate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_left: Option<OsCoordinate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_right: Option<OsCoordinate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_type: Option<i32>,
    #[serde(default)]
    pub interpolation: i32,
}

impl OsPoint {
    pub fn new(x: f64, y: f64, interpolation: i32) -> Self {
        let x = if x.is_finite() { x } else { 1.0 };
        let y = if y.is_finite() { y } else { 0.0 };
        let (handle_left, handle_right, handle_type) = if interpolation == INTERP_BEZIER {
            (
                Some(OsCoordinate { x: 0.5, y: 1.0 }),
                Some(OsCoordinate { x: 0.5, y: 0.0 }),
                Some(0),
            )
        } else {
            (None, None, None)
        };
        Self {
            co: OsCoordinate { x, y },
            handle_left,
            handle_right,
            handle_type,
            interpolation,
        }
    }

    pub fn constant(y: f64) -> Self {
        Self::new(1.0, y, INTERP_CONSTANT)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsKeyframe {
    #[serde(rename = "Points", default)]
    pub points: Vec<OsPoint>,
}

impl OsKeyframe {
    pub fn constant(value: f64) -> Self {
        Self {
            points: vec![OsPoint::constant(value)],
        }
    }

    pub fn from_points(points: Vec<OsPoint>) -> Self {
        Self { points }
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Evaluate the keyframe's static/initial value (at `frame_x` if animated, or first point).
    pub fn value_at(&self, frame_x: f64, default: f64) -> f64 {
        if !frame_x.is_finite() || self.points.is_empty() {
            return default;
        }
        let mut pts: Vec<&OsPoint> = self
            .points
            .iter()
            .filter(|p| p.co.x.is_finite() && p.co.y.is_finite())
            .collect();
        if pts.is_empty() {
            return default;
        }
        if pts.len() == 1 {
            return pts[0].co.y;
        }
        pts.sort_by(|a, b| a.co.x.total_cmp(&b.co.x));
        if frame_x <= pts[0].co.x {
            return pts[0].co.y;
        }
        let last = pts[pts.len() - 1];
        if frame_x >= last.co.x {
            return last.co.y;
        }
        for w in pts.windows(2) {
            if frame_x >= w[0].co.x && frame_x <= w[1].co.x {
                if (frame_x - w[1].co.x).abs() < 1e-9 {
                    return w[1].co.y;
                }
                if w[0].interpolation == INTERP_CONSTANT {
                    return w[0].co.y;
                }
                let dx = w[1].co.x - w[0].co.x;
                if !dx.is_finite() || dx.abs() < 1e-9 {
                    return w[1].co.y;
                }
                let t = ((frame_x - w[0].co.x) / dx).clamp(0.0, 1.0);
                let val = w[0].co.y * (1.0 - t) + w[1].co.y * t;
                return if val.is_finite() { val } else { default };
            }
        }
        default
    }
}

/// OpenShot `Color` object (`red`, `green`, `blue`, `alpha` keyframes in `0..=255`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsColor {
    #[serde(default)]
    pub red: OsKeyframe,
    #[serde(default)]
    pub green: OsKeyframe,
    #[serde(default)]
    pub blue: OsKeyframe,
    #[serde(default)]
    pub alpha: OsKeyframe,
}

impl OsColor {
    pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            red: OsKeyframe::constant(f64::from(r)),
            green: OsKeyframe::constant(f64::from(g)),
            blue: OsKeyframe::constant(f64::from(b)),
            alpha: OsKeyframe::constant(f64::from(a)),
        }
    }

    pub fn rgb_u8(&self) -> [u8; 3] {
        [
            self.red.value_at(1.0, 255.0).round().clamp(0.0, 255.0) as u8,
            self.green.value_at(1.0, 255.0).round().clamp(0.0, 255.0) as u8,
            self.blue.value_at(1.0, 255.0).round().clamp(0.0, 255.0) as u8,
        ]
    }
}

/// Top-level `.osp` project JSON structure (`openshot-qt/src/settings/_default.project`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct OsProject {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub fps: Option<OsFraction>,
    #[serde(default)]
    pub display_ratio: Option<OsFraction>,
    #[serde(default)]
    pub pixel_ratio: Option<OsFraction>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub channels: Option<u32>,
    #[serde(default)]
    pub channel_layout: Option<i64>,
    #[serde(default)]
    pub interlaced_frame: Option<bool>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub profile_settings: Option<Value>,
    #[serde(default)]
    pub playhead_position: Option<f64>,
    #[serde(default)]
    pub layers: Vec<OsLayer>,
    #[serde(default)]
    pub files: Vec<Value>,
    #[serde(default)]
    pub clips: Vec<Value>,
    #[serde(default)]
    pub effects: Vec<Value>,
    #[serde(default)]
    pub markers: Vec<OsMarker>,
    #[serde(default)]
    pub version: Option<OsVersion>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsVersion {
    #[serde(rename = "openshot-qt", default)]
    pub openshot_qt: String,
    #[serde(default)]
    pub libopenshot: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsLayer {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub number: Option<i64>,
    #[serde(default)]
    pub y: i64,
    #[serde(default)]
    pub lock: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsMarker {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub vector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Extract an [`OsKeyframe`] from an arbitrary JSON value (handling `{"Points": [...]}` or bare numbers).
pub fn parse_keyframe_value(val: Option<&Value>) -> OsKeyframe {
    let Some(v) = val else {
        return OsKeyframe::default();
    };
    if let Some(n) = v.as_f64() {
        return OsKeyframe::constant(n);
    }
    if let Some(b) = v.as_bool() {
        return OsKeyframe::constant(if b { 1.0 } else { 0.0 });
    }
    serde_json::from_value::<OsKeyframe>(v.clone()).unwrap_or_default()
}

/// Parse an `#RRGGBB`, `#AARRGGBB`, or `rgb(...)` hex color string into `[R, G, B, A]`.
pub fn parse_hex_color(raw: &str) -> Option<[u8; 4]> {
    let s = raw.trim().trim_start_matches('#');
    if !s.is_ascii() {
        return None;
    }
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some([r, g, b, 255])
        }
        8 => {
            // Qt QColor::HexArgb uses #AARRGGBB!
            let a = u8::from_str_radix(&s[0..2], 16).ok()?;
            let r = u8::from_str_radix(&s[2..4], 16).ok()?;
            let g = u8::from_str_radix(&s[4..6], 16).ok()?;
            let b = u8::from_str_radix(&s[6..8], 16).ok()?;
            Some([r, g, b, a])
        }
        _ => None,
    }
}

pub fn format_hex_rgb(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

pub fn format_hex_argb(rgb: [u8; 3], alpha: u8) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", alpha, rgb[0], rgb[1], rgb[2])
}

/// Resolve an OpenShot project path (`@assets/...`, relative path, or absolute path)
/// using the exact convention from `openshot-qt/src/classes/json_data.py` & `assets.py`.
pub fn resolve_openshot_path(raw: &str, project_dir: Option<&Path>, project_stem: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Preserve OpenShot virtual asset namespaces that resolve to OpenShot's install directory.
    if has_virtual_prefix(trimmed, "@transitions")
        || has_virtual_prefix(trimmed, "@colors")
        || has_virtual_prefix(trimmed, "@emojis")
    {
        return trimmed.to_string();
    }
    if has_virtual_prefix(trimmed, "@assets") {
        let rest = &trimmed["@assets".len()..];
        let normalized_suffix = rest.replace('\\', "/");
        let suffix = normalized_suffix.trim_start_matches('/');
        // Prevent path traversal or drive-letter override escaping `{stem}_assets`.
        if suffix.is_empty()
            || is_absolute_any_os(suffix)
            || suffix
                .split('/')
                .any(|seg| seg == ".." || (seg.len() >= 2 && seg.as_bytes()[1] == b':'))
        {
            return trimmed.to_string();
        }
        if let Some(dir) = project_dir {
            let safe_exists = |p: &Path| -> bool {
                let s = p.to_string_lossy();
                !s.starts_with("\\\\")
                    && !s.starts_with("//")
                    && nle_core::local_media_probe_allowed(p)
                    && p.exists()
            };
            let stem_248: String = project_stem.chars().take(248).collect();
            let assets_dir = dir.join(format!("{stem_248}_assets"));
            let candidate = assets_dir.join(suffix);
            if safe_exists(&candidate) {
                return normalize_path_buf(&candidate).to_string_lossy().into_owned();
            }
            // Legacy OpenShot (< 2022) 30-char truncated assets folder fallback.
            let stem_30: String = project_stem.chars().take(30).collect();
            if stem_30 != stem_248 {
                let legacy_candidate = dir.join(format!("{stem_30}_assets")).join(suffix);
                if safe_exists(&legacy_candidate) {
                    return normalize_path_buf(&legacy_candidate)
                        .to_string_lossy()
                        .into_owned();
                }
            }
            return normalize_path_buf(&candidate).to_string_lossy().into_owned();
        }
        return trimmed.to_string();
    }

    // Already absolute (Unix `/...`, Windows `C:\...` / `C:/...`, or UNC `\\...`).
    if is_absolute_any_os(trimmed) {
        return trimmed.to_string();
    }

    // Relative path against project directory (normalize Windows `\` on POSIX).
    if let Some(dir) = project_dir {
        #[cfg(not(windows))]
        let rel = trimmed.replace('\\', "/");
        #[cfg(windows)]
        let rel = trimmed;
        let joined = dir.join(rel);
        return normalize_path_buf(&joined).to_string_lossy().into_owned();
    }
    trimmed.to_string()
}

fn has_virtual_prefix(s: &str, prefix: &str) -> bool {
    match s.strip_prefix(prefix) {
        Some("") => true,
        Some(rest) => rest.starts_with('/') || rest.starts_with('\\'),
        None => false,
    }
}

/// Extract the final path component across both POSIX `/` and Windows `\` separators.
pub fn cross_platform_file_name(path: &str) -> Option<&str> {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let name = trimmed.rsplit(['/', '\\']).next()?;
    if name.is_empty() || name == "." || name == ".." {
        None
    } else {
        Some(name)
    }
}

/// Extract the file stem across both POSIX `/` and Windows `\` separators.
pub fn cross_platform_file_stem(path: &str) -> Option<&str> {
    let name = cross_platform_file_name(path)?;
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => Some(stem),
        _ => Some(name),
    }
}

fn is_absolute_any_os(p: &str) -> bool {
    if p.starts_with('/') || p.starts_with("\\\\") || p.starts_with("//") {
        return true;
    }
    let bytes = p.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn normalize_path_buf(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                None | Some(Component::ParentDir | Component::CurDir) => {
                    out.push(comp);
                }
            },
            other => out.push(other),
        }
    }
    out
}

/// Build an OpenShot `Profile::JsonValue()` object (`libopenshot/src/Profiles.cpp`)
/// plus a standard description matching OpenShot's built-in profile naming.
pub fn build_profile_json(
    width: u32,
    height: u32,
    fps: Rational,
    interlaced: bool,
    par_num: i64,
    par_den: i64,
) -> (String, Value) {
    let fps_f = fps.as_f64();
    let fps_str = if (fps_f - fps_f.round()).abs() < 0.01 {
        format!("{}", fps_f.round() as i64)
    } else {
        format!("{fps_f:.2}")
    };
    let scan = if interlaced { "i" } else { "p" };
    let desc = match (width, height, interlaced) {
        (1920, 1080, false) => format!("FHD 1080p {fps_str} fps"),
        (1280, 720, false) => format!("HD 720p {fps_str} fps"),
        (3840, 2160, false) => format!("4K UHD 2160p {fps_str} fps"),
        (1080, 1920, false) => format!("Vertical FHD 1080x1920 {fps_str} fps"),
        _ => format!("{width}x{height}{scan} {fps_str} fps"),
    };
    let (dar_num, dar_den) = reduce_ratio(
        i64::from(width.max(1)) * par_num.max(1),
        i64::from(height.max(1)) * par_den.max(1),
    );
    let mut m = Map::new();
    m.insert("description".into(), Value::String(desc.clone()));
    m.insert("width".into(), Value::from(width.max(1)));
    m.insert("height".into(), Value::from(height.max(1)));
    m.insert("pixel_format".into(), Value::from(0));
    m.insert(
        "fps".into(),
        serde_json::json!({ "num": fps.num.max(1), "den": fps.den.max(1) }),
    );
    m.insert(
        "pixel_ratio".into(),
        serde_json::json!({ "num": par_num.max(1), "den": par_den.max(1) }),
    );
    m.insert(
        "display_ratio".into(),
        serde_json::json!({ "num": dar_num, "den": dar_den }),
    );
    m.insert("progressive".into(), Value::Bool(!interlaced));
    m.insert("spherical".into(), Value::Bool(false));
    (desc, Value::Object(m))
}

pub fn reduce_ratio(a: i64, b: i64) -> (i64, i64) {
    if a <= 0 || b <= 0 {
        return (16, 9);
    }
    let g = gcd(a.unsigned_abs(), b.unsigned_abs()) as i64;
    (a / g.max(1), b / g.max(1))
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}
