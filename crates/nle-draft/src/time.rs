use nle_core::{Rational, timecode_to_frames};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Flexible time value accepted anywhere in a `DraftSpec`.
///
/// - Numeric (`12.5`): elapsed seconds.
/// - String `"MM:SS(.mmm)"` / `"HH:MM:SS(.mmm)"`: elapsed seconds.
/// - String `"HH:MM:SS:FF"` / `"HH;MM;SS;FF"`: SMPTE timecode.
/// - Tagged object `{ "sec": 12.5 }`, `{ "frames": 300 }`, `{ "tc": "01:00:12:05" }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TimeValue {
    Seconds(f64),
    String(String),
    Explicit(ExplicitTime),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplicitTime {
    Sec(f64),
    Frames(i64),
    Tc(String),
}

/// Maximum absolute frame count accepted by DraftSpec/PatchSpec time resolution (~3+ years at 100fps),
/// preventing `i64` overflow/wraparound in downstream cursor and endpoint math.
const MAX_DRAFT_FRAMES: i64 = 1_000_000_000_000;

fn validate_frame_range(f: i64) -> Result<i64, String> {
    if (-MAX_DRAFT_FRAMES..=MAX_DRAFT_FRAMES).contains(&f) {
        Ok(f)
    } else {
        Err(format!("Frame count {f} exceeds supported range (±{MAX_DRAFT_FRAMES})"))
    }
}

impl TimeValue {
    /// Resolve this time value as a relative duration / elapsed offset in frames at `fps`.
    ///
    /// For SMPTE timecode strings without a source base, returns the absolute frame count
    /// represented by the timecode.
    pub fn to_relative_frames(&self, fps: Rational) -> Result<i64, String> {
        match self {
            Self::Seconds(s) => seconds_to_frames(*s, fps),
            Self::Explicit(ExplicitTime::Sec(s)) => seconds_to_frames(*s, fps),
            Self::Explicit(ExplicitTime::Frames(f)) => validate_frame_range(*f),
            Self::Explicit(ExplicitTime::Tc(tc)) => timecode_to_frames(tc, fps)
                .ok_or_else(|| format!("Invalid SMPTE timecode '{tc}'"))
                .and_then(validate_frame_range),
            Self::String(raw) => parse_time_string_to_frames(raw, fps, None),
        }
    }

    /// Resolve this time value as a source offset relative to an asset whose embedded
    /// start timecode is `asset_start_tc_frame` at `asset_fps`.
    ///
    /// - Numbers, `{ "sec": ... }`, `{ "frames": ... }`, and `HH:MM:SS.mmm` strings are
    ///   treated as elapsed offsets from the start of the file (`0`).
    /// - SMPTE timecode strings (`HH:MM:SS:FF` / `HH;MM;SS;FF`) and `{ "tc": ... }` subtract
    ///   `asset_start_tc_frame` so camera TC logs map cleanly to 0-based source frames.
    pub fn to_source_frames(
        &self,
        asset_fps: Rational,
        asset_start_tc_frame: i64,
    ) -> Result<i64, String> {
        match self {
            Self::Seconds(s) => seconds_to_frames(*s, asset_fps),
            Self::Explicit(ExplicitTime::Sec(s)) => seconds_to_frames(*s, asset_fps),
            Self::Explicit(ExplicitTime::Frames(f)) => validate_frame_range(*f),
            Self::Explicit(ExplicitTime::Tc(tc)) => {
                let abs = timecode_to_frames(tc, asset_fps)
                    .ok_or_else(|| format!("Invalid SMPTE timecode '{tc}'"))?;
                validate_frame_range(abs.saturating_sub(asset_start_tc_frame))
            }
            Self::String(raw) => {
                parse_time_string_to_frames(raw, asset_fps, Some(asset_start_tc_frame))
            }
        }
    }

    /// Resolve this time value to seconds (used for durations like fades / ramps / stills).
    pub fn to_seconds(&self, fps: Rational) -> Result<f64, String> {
        let fps_rate = || -> Result<f64, String> {
            let rate = fps.as_f64();
            if rate.is_finite() && rate > 0.0 {
                Ok(rate)
            } else {
                Err("FPS must be positive and finite".into())
            }
        };
        match self {
            Self::Seconds(s) => {
                if s.is_finite() {
                    Ok(*s)
                } else {
                    Err("Time value must be finite".into())
                }
            }
            Self::Explicit(ExplicitTime::Sec(s)) => {
                if s.is_finite() {
                    Ok(*s)
                } else {
                    Err("Time value must be finite".into())
                }
            }
            Self::Explicit(ExplicitTime::Frames(f)) => Ok(*f as f64 / fps_rate()?),
            Self::Explicit(ExplicitTime::Tc(tc)) => {
                let rate = fps_rate()?;
                let f = timecode_to_frames(tc, fps)
                    .ok_or_else(|| format!("Invalid SMPTE timecode '{tc}'"))?;
                Ok(f as f64 / rate)
            }
            Self::String(raw) => {
                let trimmed = raw.trim();
                if let Some(f_str) = trimmed.strip_suffix('f')
                    && let Ok(f) = f_str.trim().parse::<i64>()
                {
                    return Ok(f as f64 / fps_rate()?);
                }
                if let Some(sec) = parse_hms_seconds(trimmed) {
                    return Ok(sec);
                }
                if let Some(s_str) = trimmed.strip_suffix('s')
                    && let Ok(sec) = s_str.trim().parse::<f64>()
                    && sec.is_finite()
                {
                    return Ok(sec);
                }
                if let Ok(sec) = trimmed.parse::<f64>()
                    && sec.is_finite()
                {
                    return Ok(sec);
                }
                let rate = fps_rate()?;
                let frames = timecode_to_frames(trimmed, fps)
                    .ok_or_else(|| format!("Invalid time string '{raw}'"))?;
                Ok(frames as f64 / rate)
            }
        }
    }
}

pub fn seconds_to_frames(sec: f64, fps: Rational) -> Result<i64, String> {
    if !sec.is_finite() {
        return Err("Time value in seconds must be finite".into());
    }
    let prod = (sec * fps.as_f64()).round();
    if !prod.is_finite() || prod.abs() > MAX_DRAFT_FRAMES as f64 {
        return Err(format!("Time value {sec}s exceeds supported frame range"));
    }
    Ok(prod as i64)
}

fn parse_time_string_to_frames(
    raw: &str,
    fps: Rational,
    subtract_tc_base: Option<i64>,
) -> Result<i64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty time string".into());
    }
    // Check for explicit frame suffix e.g. "120f"
    if let Some(f_str) = trimmed.strip_suffix('f')
        && let Ok(f) = f_str.trim().parse::<i64>()
    {
        return validate_frame_range(f);
    }
    // Check for plain numeric or "12.5s"
    if let Some(s_str) = trimmed.strip_suffix('s')
        && let Ok(sec) = s_str.trim().parse::<f64>()
        && sec.is_finite()
    {
        return seconds_to_frames(sec, fps);
    }
    if let Ok(sec) = trimmed.parse::<f64>()
        && sec.is_finite()
    {
        return seconds_to_frames(sec, fps);
    }
    // Check for 4-part SMPTE timecode (HH:MM:SS:FF or HH;MM;SS;FF) — must NOT contain '.'
    if !trimmed.contains('.') {
        let sep_count = trimmed.chars().filter(|&c| c == ':' || c == ';').count();
        if sep_count == 3 {
            let abs = timecode_to_frames(trimmed, fps)
                .ok_or_else(|| format!("Invalid SMPTE timecode '{raw}'"))?;
            return validate_frame_range(match subtract_tc_base {
                Some(base) => abs.saturating_sub(base),
                None => abs,
            });
        }
    }
    // Check for HMS elapsed time ("MM:SS", "MM:SS.mmm", "HH:MM:SS", "HH:MM:SS.mmm", optional leading '-')
    if let Some(sec) = parse_hms_seconds(trimmed) {
        return seconds_to_frames(sec, fps);
    }
    Err(format!(
        "Unrecognized time string '{raw}' (expected seconds, MM:SS.mmm, HH:MM:SS.mmm, or SMPTE HH:MM:SS:FF)"
    ))
}

/// Parse elapsed `[-][HH:]MM:SS[.mmm]` (also accepts `,` as decimal separator like SRT).
pub fn parse_hms_seconds(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    let (sign, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (-1.0, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (1.0, r)
    } else {
        (1.0, trimmed)
    };
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let normalized_sec = parts.last()?.replace(',', ".");
    let seconds: f64 = normalized_sec.parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let total = if parts.len() == 2 {
        let minutes: f64 = parts[0].parse().ok()?;
        if !minutes.is_finite() || minutes < 0.0 {
            return None;
        }
        minutes * 60.0 + seconds
    } else {
        let hours: f64 = parts[0].parse().ok()?;
        let minutes: f64 = parts[1].parse().ok()?;
        if !hours.is_finite() || !minutes.is_finite() || hours < 0.0 || minutes < 0.0 {
            return None;
        }
        hours * 3600.0 + minutes * 60.0 + seconds
    };
    if !total.is_finite() {
        return None;
    }
    Some(sign * total)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorEdge {
    #[default]
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnchorRef {
    /// ID of a spine clip/gap (or previously named clip).
    #[serde(rename = "ref")]
    pub target: String,
    #[serde(default)]
    pub edge: AnchorEdge,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<TimeValue>,
}

/// Timeline placement anchor: either an absolute timeline time or a symbolic reference
/// to a named clip/gap (`{ "ref": "hook", "edge": "start", "offset": 1.5 }`),
/// or shorthand string `"@hook"`, `"@hook.end"`, `"@hook+1.5"`, `"@hook.end-0.5"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Anchor {
    Ref(AnchorRef),
    Time(TimeValue),
}

/// Resolved timeline frame span of a named item for symbolic anchor lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSpan {
    pub start_frame: i64,
    pub end_frame: i64,
}

impl Anchor {
    /// Returns `true` when this anchor references a symbolic sequence-timeline anchor
    /// (`{ "ref": ... }` or `"@id..."`), as opposed to a plain time/frame value.
    pub fn is_symbolic(&self) -> bool {
        matches!(self, Self::Ref(_))
            || matches!(self, Self::Time(TimeValue::String(s)) if s.trim().starts_with('@'))
    }

    pub fn resolve(
        &self,
        fps: Rational,
        seq_start_tc_frame: i64,
        anchors: &BTreeMap<String, ResolvedSpan>,
    ) -> Result<i64, String> {
        match self {
            Self::Ref(r) => {
                let span = anchors.get(&r.target).ok_or_else(|| {
                    format!(
                        "Unknown anchor ref '{}' (available: {})",
                        r.target,
                        if anchors.is_empty() {
                            "none".to_string()
                        } else {
                            anchors.keys().cloned().collect::<Vec<_>>().join(", ")
                        }
                    )
                })?;
                let base = match r.edge {
                    AnchorEdge::Start => span.start_frame,
                    AnchorEdge::End => span.end_frame,
                };
                let delta = match &r.offset {
                    Some(tv) => tv.to_relative_frames(fps)?,
                    None => 0,
                };
                Ok(base.saturating_add(delta))
            }
            Self::Time(TimeValue::String(s)) if s.trim().starts_with('@') => {
                resolve_at_shorthand(s.trim(), fps, anchors)
            }
            Self::Time(tv) => tv.to_source_frames(fps, seq_start_tc_frame),
        }
    }
}

/// Split `"@id"`, `"@id.end"`, `"@id+1.5"`, `"@id.end-0.5"` (supporting hyphenated IDs such as
/// `"clip-1"` or UUIDs) into `(target_id, edge, optional_offset_str)`.
pub(crate) fn split_at_shorthand<'a>(
    s: &'a str,
    anchors: &BTreeMap<String, ResolvedSpan>,
) -> (&'a str, AnchorEdge, Option<&'a str>) {
    let body = s.trim().trim_start_matches('@');
    let strip_edge = |raw: &'a str| -> (&'a str, AnchorEdge) {
        if let Some(base) = raw.strip_suffix(".end") {
            (base, AnchorEdge::End)
        } else if let Some(base) = raw.strip_suffix(".start") {
            (base, AnchorEdge::Start)
        } else {
            (raw, AnchorEdge::Start)
        }
    };

    // Prefer an exact anchor match first so hyphenated IDs ending in digits (e.g. `@clip-1`)
    // are never mistaken for `@clip` with offset `-1`.
    let (whole_target, whole_edge) = strip_edge(body);
    if anchors.contains_key(whole_target) {
        return (whole_target, whole_edge, None);
    }

    // Otherwise check for a trailing numeric `+N` / `-N` offset (scanning from the right so
    // hyphens inside the clip ID or UUID are preserved).
    if let Some(idx) = body.rfind(['+', '-'])
        && idx > 0
    {
        let suffix = &body[idx..];
        if suffix.trim().parse::<f64>().is_ok_and(f64::is_finite) {
            let (target, edge) = strip_edge(&body[..idx]);
            return (target, edge, Some(suffix));
        }
    }

    (whole_target, whole_edge, None)
}

/// Parse `"@id"`, `"@id.end"`, `"@id+1.5"`, `"@id.end-0.5"` shorthand anchors.
fn resolve_at_shorthand(
    s: &str,
    fps: Rational,
    anchors: &BTreeMap<String, ResolvedSpan>,
) -> Result<i64, String> {
    let (target, edge, offset_str) = split_at_shorthand(s, anchors);
    let span = anchors
        .get(target)
        .ok_or_else(|| format!("Unknown anchor ref '{target}' in '{s}'"))?;
    let base = match edge {
        AnchorEdge::Start => span.start_frame,
        AnchorEdge::End => span.end_frame,
    };
    let delta = if let Some(off) = offset_str {
        let sec: f64 = off
            .trim()
            .parse()
            .map_err(|_| format!("Invalid offset '{off}' in anchor '{s}'"))?;
        seconds_to_frames(sec, fps)?
    } else {
        0
    };
    Ok(base.saturating_add(delta))
}

/// Frame rate specification (`"auto"`, numeric `23.976` / `25`, rational string `"24000/1001"`,
/// or `{ "num": 24000, "den": 1001 }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FpsSpec {
    Number(f64),
    String(String),
    Rational { num: i64, den: i64 },
}

impl FpsSpec {
    pub fn is_auto(&self) -> bool {
        matches!(self, Self::String(s) if s.trim().eq_ignore_ascii_case("auto"))
    }

    pub fn resolve(&self) -> Result<Option<Rational>, String> {
        match self {
            Self::Number(n) => {
                if !n.is_finite() || *n <= 0.0 {
                    return Err(format!("FPS must be positive and finite, got {n}"));
                }
                Ok(Some(Rational::from_fps_approx(*n)))
            }
            Self::Rational { num, den } => {
                if *num <= 0 || *den <= 0 {
                    return Err(format!("Rational FPS must be positive, got {num}/{den}"));
                }
                Ok(Some(Rational::new(*num, *den)))
            }
            Self::String(s) => {
                let t = s.trim();
                if t.is_empty() || t.eq_ignore_ascii_case("auto") {
                    return Ok(None);
                }
                if let Some((n, d)) = t.split_once('/') {
                    let num: i64 = n
                        .trim()
                        .parse()
                        .map_err(|_| format!("Invalid rational FPS '{s}'"))?;
                    let den: i64 = d
                        .trim()
                        .parse()
                        .map_err(|_| format!("Invalid rational FPS '{s}'"))?;
                    if num <= 0 || den <= 0 {
                        return Err(format!("Rational FPS must be positive, got '{s}'"));
                    }
                    return Ok(Some(Rational::new(num, den)));
                }
                let f: f64 = t
                    .parse()
                    .map_err(|_| format!("Invalid FPS string '{s}'"))?;
                if !f.is_finite() || f <= 0.0 {
                    return Err(format!("FPS must be positive, got '{s}'"));
                }
                Ok(Some(Rational::from_fps_approx(f)))
            }
        }
    }
}

/// Resolution specification (`"auto"`, presets like `"1080p"`, `"4k"`, `"vertical_1080p"`,
/// `"1920x1080"`, or `{ "width": 1920, "height": 1080 }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ResolutionSpec {
    String(String),
    Dimensions { width: u32, height: u32 },
}

impl ResolutionSpec {
    pub fn resolve(&self) -> Result<Option<(u32, u32)>, String> {
        match self {
            Self::Dimensions { width, height } => {
                if *width == 0 || *height == 0 {
                    return Err(format!("Resolution must be non-zero, got {width}x{height}"));
                }
                Ok(Some((*width, *height)))
            }
            Self::String(s) => {
                let norm = s.trim().to_ascii_lowercase();
                if norm.is_empty() || norm == "auto" {
                    return Ok(None);
                }
                let preset = match norm.as_str() {
                    "720p" | "hd720" => Some((1280, 720)),
                    "1080p" | "hd" | "fhd" | "1080" => Some((1920, 1080)),
                    "2k" | "dci_2k" => Some((2048, 1080)),
                    "1440p" | "qhd" => Some((2560, 1440)),
                    "4k" | "uhd" | "2160p" => Some((3840, 2160)),
                    "dci_4k" => Some((4096, 2160)),
                    "vertical_720p" => Some((720, 1280)),
                    "vertical_1080p" | "vertical" | "reels" | "shorts" | "tiktok" => {
                        Some((1080, 1920))
                    }
                    "vertical_4k" => Some((2160, 3840)),
                    "square_1080" | "square" => Some((1080, 1080)),
                    _ => None,
                };
                if let Some(dims) = preset {
                    return Ok(Some(dims));
                }
                if let Some((w, h)) = norm.split_once('x') {
                    let width: u32 = w
                        .trim()
                        .parse()
                        .map_err(|_| format!("Invalid resolution '{s}'"))?;
                    let height: u32 = h
                        .trim()
                        .parse()
                        .map_err(|_| format!("Invalid resolution '{s}'"))?;
                    if width == 0 || height == 0 {
                        return Err(format!("Resolution must be non-zero, got '{s}'"));
                    }
                    return Ok(Some((width, height)));
                }
                Err(format!(
                    "Unrecognized resolution '{s}' (expected 'auto', '1080p', '4k', 'vertical_1080p', 'WxH', or {{width, height}})"
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_time_values_accurately() {
        assert_eq!(
            TimeValue::Seconds(2.5)
                .to_relative_frames(Rational::FPS_25)
                .unwrap(),
            63
        );
        assert_eq!(
            TimeValue::String("00:01:10.500".into())
                .to_relative_frames(Rational::FPS_25)
                .unwrap(),
            1763
        );
        assert_eq!(
            TimeValue::String("01:02.0".into())
                .to_relative_frames(Rational::FPS_24)
                .unwrap(),
            1488
        );
        // SMPTE timecode subtracts asset start TC when resolving source frames
        let base_1h = 90_000; // 01:00:00:00 @ 25fps
        assert_eq!(
            TimeValue::String("01:00:10:05".into())
                .to_source_frames(Rational::FPS_25, base_1h)
                .unwrap(),
            255
        );
        // Elapsed HMS does NOT subtract asset start TC
        assert_eq!(
            TimeValue::String("00:00:10.200".into())
                .to_source_frames(Rational::FPS_25, base_1h)
                .unwrap(),
            255
        );
        assert_eq!(
            TimeValue::Explicit(ExplicitTime::Frames(42))
                .to_source_frames(Rational::FPS_25, base_1h)
                .unwrap(),
            42
        );
    }

    #[test]
    fn resolves_symbolic_and_shorthand_anchors() {
        let mut map = BTreeMap::new();
        map.insert(
            "hook".into(),
            ResolvedSpan {
                start_frame: 0,
                end_frame: 250,
            },
        );
        let a1 = Anchor::Ref(AnchorRef {
            target: "hook".into(),
            edge: AnchorEdge::End,
            offset: Some(TimeValue::Seconds(-1.0)),
        });
        assert_eq!(a1.resolve(Rational::FPS_25, 0, &map).unwrap(), 225);

        let a2 = Anchor::Time(TimeValue::String("@hook+2.0".into()));
        assert_eq!(a2.resolve(Rational::FPS_25, 0, &map).unwrap(), 50);

        let a3 = Anchor::Time(TimeValue::String("@hook.end-0.4".into()));
        assert_eq!(a3.resolve(Rational::FPS_25, 0, &map).unwrap(), 240);

        // Hyphenated IDs (including trailing digits & UUIDs) resolve unambiguously
        map.insert(
            "clip-1".into(),
            ResolvedSpan {
                start_frame: 100,
                end_frame: 200,
            },
        );
        map.insert(
            "550e8400-e29b-41d4-a716-446655440000".into(),
            ResolvedSpan {
                start_frame: 300,
                end_frame: 400,
            },
        );
        assert_eq!(
            Anchor::Time(TimeValue::String("@clip-1".into()))
                .resolve(Rational::FPS_25, 0, &map)
                .unwrap(),
            100
        );
        assert_eq!(
            Anchor::Time(TimeValue::String("@clip-1+1.0".into()))
                .resolve(Rational::FPS_25, 0, &map)
                .unwrap(),
            125
        );
        assert_eq!(
            Anchor::Time(TimeValue::String("@clip-1.end-0.4".into()))
                .resolve(Rational::FPS_25, 0, &map)
                .unwrap(),
            190
        );
        assert_eq!(
            Anchor::Time(TimeValue::String(
                "@550e8400-e29b-41d4-a716-446655440000+2.0".into()
            ))
            .resolve(Rational::FPS_25, 0, &map)
            .unwrap(),
            350
        );

        // to_seconds rejects zero/invalid FPS and repeated 's' suffixes
        assert!(
            TimeValue::Explicit(ExplicitTime::Frames(10))
                .to_seconds(Rational::ZERO)
                .is_err()
        );
        assert!(
            TimeValue::String("10sss".into())
                .to_seconds(Rational::FPS_25)
                .is_err()
        );
        assert!(
            (TimeValue::String("10.5s".into())
                .to_seconds(Rational::FPS_25)
                .unwrap()
                - 10.5)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn resolves_fps_and_resolution_specs() {
        assert_eq!(
            FpsSpec::Number(23.976).resolve().unwrap(),
            Some(Rational::FPS_23_976)
        );
        assert_eq!(
            FpsSpec::String("24000/1001".into()).resolve().unwrap(),
            Some(Rational::FPS_23_976)
        );
        assert_eq!(FpsSpec::String("auto".into()).resolve().unwrap(), None);

        assert_eq!(
            ResolutionSpec::String("4k".into()).resolve().unwrap(),
            Some((3840, 2160))
        );
        assert_eq!(
            ResolutionSpec::String("vertical_1080p".into())
                .resolve()
                .unwrap(),
            Some((1080, 1920))
        );
        assert_eq!(
            ResolutionSpec::String("2048x1152".into())
                .resolve()
                .unwrap(),
            Some((2048, 1152))
        );
    }

    #[test]
    fn time_value_to_seconds_supports_frame_suffix() {
        let secs = TimeValue::String("120f".into())
            .to_seconds(Rational::FPS_25)
            .unwrap();
        assert!((secs - 4.8).abs() < 1e-6);
        assert!(parse_hms_seconds("1e308:00:00").is_none());
        assert!(parse_hms_seconds("1e308:00").is_none());
    }
}
