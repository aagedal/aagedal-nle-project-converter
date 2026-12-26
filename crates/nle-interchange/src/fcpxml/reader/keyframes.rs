use super::tracks::parse_f64_pair;
use crate::fcpxml::time::FcpTime;
use nle_core::{
    MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer, PointKeyframe, Rational, ScalarKeyframe,
    SolidColorData,
};
use roxmltree::Node;

pub(super) fn parse_fcpxml_db(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("-inf") || lower == "-∞db" || lower == "-∞" {
        return Some(nle_core::AUDIO_SILENCE_DB);
    }
    let num_str = trimmed
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c.is_whitespace())
        .trim();
    num_str
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(nle_core::AUDIO_SILENCE_DB, 24.0))
}

pub(super) fn parse_fcpxml_fades(node: Node<'_, '_>, seq_fps: Rational) -> (i64, i64) {
    let mut fade_in = node
        .attribute("fadeInOffset")
        .and_then(FcpTime::parse)
        .map(|t| t.to_frames(seq_fps).max(0))
        .unwrap_or(0);
    let mut fade_out = node
        .attribute("fadeOutOffset")
        .and_then(FcpTime::parse)
        .map(|t| t.to_frames(seq_fps).max(0))
        .unwrap_or(0);
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "fadeIn" => {
                if let Some(d) = child.attribute("duration").and_then(FcpTime::parse) {
                    fade_in = d.to_frames(seq_fps).max(0);
                }
            }
            "fadeOut" => {
                if let Some(d) = child.attribute("duration").and_then(FcpTime::parse) {
                    fade_out = d.to_frames(seq_fps).max(0);
                }
            }
            _ => {}
        }
    }
    (fade_in, fade_out)
}

pub(super) fn parse_fcpxml_scalar_keyframes_unclamped<F>(
    param: Node<'_, '_>,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
    parse_val: F,
) -> Vec<ScalarKeyframe>
where
    F: Fn(&str) -> Option<f64>,
{
    let Some(kfa) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
    else {
        return Vec::new();
    };
    let mut raw_kfs: Vec<(f64, f64)> = Vec::new();
    for kf in kfa
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keyframe"))
    {
        let Some(t) = kf.attribute("time").and_then(FcpTime::parse) else {
            continue;
        };
        let Some(v) = kf.attribute("value").and_then(&parse_val) else {
            continue;
        };
        if !v.is_finite() {
            continue;
        }
        raw_kfs.push((t.as_seconds(), v));
    }
    let origin = resolve_unclamped_kf_origin_sec(
        raw_kfs.iter().map(|(t, _)| *t),
        clip_local_start.as_seconds(),
        clip_dur_sec,
    );
    let mut out: Vec<ScalarKeyframe> = raw_kfs
        .into_iter()
        .map(|(t, value)| ScalarKeyframe {
            time_sec: t - origin,
            value,
            interpolation: Default::default(),
        })
        .collect();
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

pub(super) fn resolve_unclamped_kf_origin_sec(
    times: impl Iterator<Item = f64>,
    expected_origin: f64,
    clip_dur_sec: f64,
) -> f64 {
    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    for t in times {
        min_t = min_t.min(t);
        max_t = max_t.max(t);
    }
    if !min_t.is_finite() {
        return expected_origin;
    }
    // For unclamped audio volume curves (sliced later by `slice_db_curve` /
    // `compose_fcp_volume_curves`), keyframes slightly outside `[expected_origin,
    // expected_origin + clip_dur_sec]` are trimmed-off pre/post-roll ramps and must NOT be
    // shifted into `[0, clip_dur_sec]`. Only rebase when `expected_origin == 0.0` or when
    // all keyframes live in an entirely different timecode epoch (> 600s away).
    let outside_epoch =
        max_t < expected_origin - 600.0 || min_t > expected_origin + clip_dur_sec + 600.0;
    let missing_origin =
        expected_origin.abs() < 1e-6 && (max_t < -0.5 || min_t > clip_dur_sec + 0.5);
    if (outside_epoch || missing_origin) && (max_t - min_t) > 1e-4 {
        min_t
    } else {
        expected_origin
    }
}

pub(super) fn parse_fcpxml_scalar_keyframes<F>(
    param: Node<'_, '_>,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
    parse_val: F,
) -> Vec<ScalarKeyframe>
where
    F: Fn(&str) -> Option<f64>,
{
    let Some(kfa) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
    else {
        return Vec::new();
    };
    let mut raw_kfs: Vec<(f64, f64)> = Vec::new();
    for kf in kfa
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keyframe"))
    {
        let Some(t) = kf.attribute("time").and_then(FcpTime::parse) else {
            continue;
        };
        let Some(v) = kf.attribute("value").and_then(&parse_val) else {
            continue;
        };
        if !v.is_finite() {
            continue;
        }
        raw_kfs.push((t.as_seconds(), v));
    }
    let origin = resolve_kf_origin_sec(
        raw_kfs.iter().map(|(t, _)| *t),
        clip_local_start.as_seconds(),
        clip_dur_sec,
    );
    let mut out: Vec<ScalarKeyframe> = raw_kfs
        .into_iter()
        .map(|(t, value)| ScalarKeyframe {
            time_sec: (t - origin).clamp(0.0, clip_dur_sec),
            value,
            interpolation: Default::default(),
        })
        .collect();
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

pub(super) fn resolve_kf_origin_sec(
    times: impl Iterator<Item = f64>,
    expected_origin: f64,
    clip_dur_sec: f64,
) -> f64 {
    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    for t in times {
        min_t = min_t.min(t);
        max_t = max_t.max(t);
    }
    if !min_t.is_finite() {
        return expected_origin;
    }
    // If every keyframe falls well outside [expected_origin, expected_origin + clip_dur_sec]
    // (e.g. due to rate conforming or compound/media TC offset), anchor to min_t so we never
    // collapse an animated track to a single clamped endpoint.
    if (max_t < expected_origin - 0.5 || min_t > expected_origin + clip_dur_sec + 0.5)
        && (max_t - min_t) > 1e-4
    {
        min_t
    } else {
        expected_origin
    }
}

pub(super) fn parse_fcpxml_point_keyframes<F>(
    param: Node<'_, '_>,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
    map_xy: F,
) -> Vec<PointKeyframe>
where
    F: Fn(f64, f64) -> (f64, f64),
{
    let Some(kfa) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
    else {
        return Vec::new();
    };
    let mut raw_kfs: Vec<(f64, f64, f64)> = Vec::new();
    for kf in kfa
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keyframe"))
    {
        let Some(t) = kf.attribute("time").and_then(FcpTime::parse) else {
            continue;
        };
        let Some((rx, ry)) = kf.attribute("value").and_then(parse_f64_pair) else {
            continue;
        };
        let (x, y) = map_xy(rx, ry);
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        raw_kfs.push((t.as_seconds(), x, y));
    }
    let origin = resolve_kf_origin_sec(
        raw_kfs.iter().map(|(t, _, _)| *t),
        clip_local_start.as_seconds(),
        clip_dur_sec,
    );
    let mut out: Vec<PointKeyframe> = raw_kfs
        .into_iter()
        .map(|(t, x, y)| PointKeyframe {
            time_sec: (t - origin).clamp(0.0, clip_dur_sec),
            x,
            y,
            interpolation: Default::default(),
        })
        .collect();
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

pub(super) fn has_keyframe_animation(node: Node<'_, '_>) -> bool {
    node.descendants()
        .any(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
}


pub(super) fn parse_fcpxml_mask_shape(
    mnode: Node<'_, '_>,
    name: &str,
    frame_w: f64,
    frame_h: f64,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
) -> Option<MaskLayer> {
    let enabled = mnode.attribute("enabled").map(|v| v != "0").unwrap_or(true);
    let blend_mode = match mnode
        .attribute("blendMode")
        .unwrap_or("add")
        .to_ascii_lowercase()
        .as_str()
    {
        "subtract" => MaskBlendMode::Subtract,
        "intersect" => MaskBlendMode::Intersect,
        _ => MaskBlendMode::Add,
    };

    let mut rad_x = frame_h * 0.25;
    let mut rad_y = frame_h * 0.25;
    let mut curvature = 1.0_f64;
    let mut feather_px = 0.0_f64;
    let mut invert = false;
    let mut pos_x = 0.0_f64;
    let mut pos_y = 0.0_f64;
    let mut scale_x = 1.0_f64;
    let mut scale_y = 1.0_f64;
    let mut rot_deg = 0.0_f64;

    let mut pos_kfs: Vec<PointKeyframe> = Vec::new();
    let mut scale_kfs: Vec<PointKeyframe> = Vec::new();
    let mut rot_kfs: Vec<ScalarKeyframe> = Vec::new();

    for p in mnode
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("param"))
    {
        let pname = p.attribute("name").unwrap_or("").to_ascii_lowercase();
        let pkey = p.attribute("key").unwrap_or("").trim();
        // FCP 11 omits `value="..."` on `<param>` when `<keyframeAnimation>` is present
        // (even for a single static keyframe), so fall back to the first `<keyframe>` value.
        let val = p
            .attribute("value")
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                p.descendants()
                    .find(|n| n.is_element() && n.has_tag_name("keyframe"))
                    .and_then(|kf| kf.attribute("value"))
            })
            .unwrap_or("")
            .trim();
        match (pname.as_str(), pkey) {
            ("radius", _) | (_, "160") => {
                if let Some((rx, ry)) = parse_f64_pair(val) {
                    rad_x = rx.abs().max(1.0);
                    rad_y = ry.abs().max(1.0);
                }
            }
            ("curvature", _) | (_, "159") => {
                if let Ok(c) = val.trim_end_matches('%').parse::<f64>()
                    && c.is_finite()
                {
                    curvature = if val.ends_with('%') || c > 1.0 {
                        (c / 100.0).clamp(0.0, 1.0)
                    } else {
                        c.clamp(0.0, 1.0)
                    };
                }
            }
            ("feather", _) | (_, "102") => {
                if let Ok(f) = val.parse::<f64>()
                    && f.is_finite()
                {
                    feather_px = f.max(0.0);
                }
            }
            ("invert mask" | "invert", _) => {
                invert = val == "1" || val.eq_ignore_ascii_case("true");
            }
            ("position", _) | (_, "201") => {
                if let Some((x, y)) = parse_f64_pair(val) {
                    pos_x = x;
                    pos_y = y;
                }
                let kfs =
                    parse_fcpxml_point_keyframes(p, clip_local_start, clip_dur_sec, |x, y| (x, y));
                if kfs.len() > 1 {
                    pos_kfs = kfs;
                }
            }
            ("scale", _) | (_, "203") => {
                if let Some((sx, sy)) = parse_f64_pair(val) {
                    scale_x = sx.abs().max(1e-4);
                    scale_y = sy.abs().max(1e-4);
                }
                let kfs =
                    parse_fcpxml_point_keyframes(p, clip_local_start, clip_dur_sec, |x, y| (x, y));
                if kfs.len() > 1 {
                    scale_kfs = kfs;
                }
            }
            ("rotation", _) | (_, "202") => {
                if let Ok(r) = val.parse::<f64>()
                    && r.is_finite()
                {
                    rot_deg = -r;
                }
                let kfs = parse_fcpxml_scalar_keyframes(p, clip_local_start, clip_dur_sec, |s| {
                    s.parse::<f64>().ok().filter(|v| v.is_finite()).map(|r| -r)
                });
                if kfs.len() > 1 {
                    rot_kfs = kfs;
                }
            }
            _ => {}
        }
    }

    let feather = (feather_px / frame_w.max(1.0)).clamp(0.0, 0.5);
    let cx = 0.5 + pos_x / frame_w;
    let cy = 0.5 - pos_y / frame_h;
    let rx = ((rad_x * scale_x) / frame_w).max(1e-4);
    let ry = ((rad_y * scale_y) / frame_h).max(1e-4);

    let geometry = if curvature >= 0.5 {
        MaskGeometry::Ellipse {
            center_x: cx,
            center_y: cy,
            radius_x: rx,
            radius_y: ry,
            rotation_deg: rot_deg,
        }
    } else {
        let rad = rot_deg.to_radians();
        let (sin_r, cos_r) = rad.sin_cos();
        let rot_corner = |dx_n: f64, dy_n: f64| -> (f64, f64) {
            let px = dx_n * frame_w;
            let py = dy_n * frame_h;
            let rpx = px * cos_r - py * sin_r;
            let rpy = px * sin_r + py * cos_r;
            (cx + rpx / frame_w, cy + rpy / frame_h)
        };
        MaskGeometry::Quad {
            corners: [
                rot_corner(-rx, -ry),
                rot_corner(rx, -ry),
                rot_corner(rx, ry),
                rot_corner(-rx, ry),
            ],
        }
    };

    let mut times: Vec<f64> = Vec::new();
    for k in &pos_kfs {
        times.push(k.time_sec);
    }
    for k in &scale_kfs {
        times.push(k.time_sec);
    }
    for k in &rot_kfs {
        times.push(k.time_sec);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let sample_pt = |kfs: &[PointKeyframe], t: f64, def: (f64, f64)| -> (f64, f64) {
        if kfs.is_empty() {
            return def;
        }
        if t <= kfs[0].time_sec {
            return (kfs[0].x, kfs[0].y);
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            let l = kfs.last().unwrap();
            return (l.x, l.y);
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = w[1].time_sec - w[0].time_sec;
                let a = if dt > 1e-9 {
                    (t - w[0].time_sec) / dt
                } else {
                    0.0
                };
                return (
                    w[0].x + (w[1].x - w[0].x) * a,
                    w[0].y + (w[1].y - w[0].y) * a,
                );
            }
        }
        def
    };
    let sample_sc = |kfs: &[ScalarKeyframe], t: f64, def: f64| -> f64 {
        if kfs.is_empty() {
            return def;
        }
        if t <= kfs[0].time_sec {
            return kfs[0].value;
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            return kfs.last().unwrap().value;
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = w[1].time_sec - w[0].time_sec;
                let a = if dt > 1e-9 {
                    (t - w[0].time_sec) / dt
                } else {
                    0.0
                };
                return w[0].value + (w[1].value - w[0].value) * a;
            }
        }
        def
    };

    let mut keyframes = Vec::new();
    if times.len() > 1 {
        for t in times {
            let (px, py) = sample_pt(&pos_kfs, t, (pos_x, pos_y));
            let (sx, sy) = sample_pt(&scale_kfs, t, (scale_x, scale_y));
            let rr = sample_sc(&rot_kfs, t, rot_deg);
            keyframes.push(MaskKeyframe {
                time_sec: t,
                center_x: 0.5 + px / frame_w,
                center_y: 0.5 - py / frame_h,
                radius_x: ((rad_x * sx.abs()) / frame_w).max(1e-4),
                radius_y: ((rad_y * sy.abs()) / frame_h).max(1e-4),
                rotation_deg: rr,
                feather: Some(feather),
                homography: None,
            });
        }
    }

    Some(MaskLayer {
        name: name.to_string(),
        blend_mode,
        inverted: invert,
        enabled,
        opacity: 100.0,
        feather,
        expansion: 0.0,
        geometry,
        keyframes,
    })
}

/// Extract Solid Color generator `<param name="Color" value="r g b [a]"/>` (0..=1 floats),
/// defaulting to opaque black `[0, 0, 0]`.
pub(super) fn parse_fcpxml_solid_color_data(node: Node<'_, '_>) -> SolidColorData {
    for child in node.children().filter(|n| n.is_element() && n.has_tag_name("param")) {
        let name = child.attribute("name").unwrap_or("");
        if name.eq_ignore_ascii_case("Color")
            && let Some(val) = child.attribute("value")
        {
            let nums: Vec<f64> = val
                .split_whitespace()
                .filter_map(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .collect();
            if nums.len() >= 3 {
                let to_u8 = |v: f64| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
                let alpha = nums.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0);
                return SolidColorData {
                    color_rgb: [to_u8(nums[0]), to_u8(nums[1]), to_u8(nums[2])],
                    alpha,
                };
            }
        }
    }
    SolidColorData {
        color_rgb: [0, 0, 0],
        alpha: 1.0,
    }
}

