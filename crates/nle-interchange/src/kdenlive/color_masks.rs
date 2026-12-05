//! Kdenlive / MLT color grading and vector mask (rotoscoping / alphaspot) conversion helpers,
//! aligned with Kdenlive's `data/effects/*.xml`, `src/assets/keyframes/model/keyframemodel.cpp`,
//! and `src/assets/keyframes/model/rotoscoping/rotohelper.cpp`.

use crate::fcpxml::time::xml_escape;
use nle_core::{
    BezierVertex, ColorCurvePoint, ColorCurves, ColorWheel, LumetriData, MaskBlendMode,
    MaskGeometry, MaskKeyframe, MaskLayer, Rational, mat3_apply_point,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// All single-character MLT 7 keyframe interpolation modifiers from Kdenlive's
/// `KeyframeModel` (`src/assets/keyframes/model/keyframemodel.cpp` `typeMap`):
/// `|`, `!` (discrete), `~` (smooth/loose), `$` (smooth natural), `-` (smooth tight),
/// `a..=z`, `A..=D` (sinusoidal/quadratic/cubic/quartic/quintic/exponential/circular/back/elastic/bounce).
pub(crate) fn is_mlt_keyframe_modifier(ch: char) -> bool {
    matches!(ch, '|' | '!' | '~' | '$' | '-' | 'a'..='z' | 'A'..='D')
}

/// Strip a trailing MLT keyframe interpolation modifier (e.g. `~`, `|`, `$`, `h`, `C`) from
/// the timestamp portion before `=`, returning `(clean_time, modifier_char)`.
/// Note: avoids stripping `-` if the timestamp itself is a negative frame index like `"-1"`.
pub(crate) fn strip_mlt_keyframe_modifier(t_raw: &str) -> (&str, Option<char>) {
    let trimmed = t_raw.trim();
    if let Some(last) = trimmed.chars().last()
        && is_mlt_keyframe_modifier(last)
    {
        let prefix = &trimmed[..trimmed.len() - last.len_utf8()];
        // Only strip if there's an actual timestamp before the modifier (digits/colons/dots)
        if !prefix.is_empty() && prefix.chars().last().is_some_and(|c| c.is_ascii_digit()) {
            return (prefix, Some(last));
        }
    }
    (trimmed, None)
}

// ── ColorWheel ↔ RGB Lift / Gamma / Gain Conversion ──────────────────────────

/// Convert canonical `ColorWheel` (`hue_deg` 0..360, `luma` 0..1 neutral 0.5, `saturation` 0..1)
/// into signed per-channel RGB deltas `[dr, dg, db]`.
pub(crate) fn color_wheel_to_rgb_deltas(w: ColorWheel) -> [f64; 3] {
    let luma_delta = (w.luma - 0.5) * 2.0; // [-1.0..1.0]
    let rad = w.hue_deg.to_radians();
    let sat = w.saturation.clamp(0.0, 1.0);
    let r_c = rad.cos() * sat;
    let g_c = (rad - std::f64::consts::FRAC_PI_3 * 2.0).cos() * sat;
    let b_c = (rad - std::f64::consts::FRAC_PI_3 * 4.0).cos() * sat;
    [
        (luma_delta + r_c) * 0.5,
        (luma_delta + g_c) * 0.5,
        (luma_delta + b_c) * 0.5,
    ]
}

/// Convert signed per-channel RGB deltas `[dr, dg, db]` (relative to neutral `0.0`) back into
/// a canonical `ColorWheel`. Returns `None` if effectively neutral.
pub(crate) fn rgb_deltas_to_color_wheel(deltas: [f64; 3]) -> Option<ColorWheel> {
    if deltas.iter().all(|d| d.abs() < 1e-4) {
        return None;
    }
    let avg = (deltas[0] + deltas[1] + deltas[2]) / 3.0;
    let luma = (0.5 + avg).clamp(0.0, 1.0);
    let cr = deltas[0] - avg;
    let cg = deltas[1] - avg;
    let cb = deltas[2] - avg;
    let x = (2.0 / 3.0) * (cr - 0.5 * cg - 0.5 * cb);
    let y = (2.0 / 3.0) * (0.866_025_403_784_438_6 * (cg - cb));
    let saturation = (x.hypot(y) * 2.0).clamp(0.0, 1.0);
    let hue_deg = if saturation > 1e-5 {
        y.atan2(x).to_degrees().rem_euclid(360.0)
    } else {
        0.0
    };
    let wheel = ColorWheel {
        hue_deg,
        luma,
        saturation,
    };
    (!wheel.is_neutral()).then_some(wheel)
}

// ── Curves Parsers & Formatters ──────────────────────────────────────────────

/// Parse FFmpeg / Kdenlive `avfilter.curves` channel string (`"0/0 0.5/0.6 1/1"` or `";"`-separated)
/// into normalized `ColorCurvePoint`s.
pub(crate) fn parse_avfilter_curve_points(raw: &str) -> Vec<ColorCurvePoint> {
    let mut pts = Vec::new();
    for tok in raw
        .split(|c: char| c.is_ascii_whitespace() || c == ';')
        .filter(|s| !s.is_empty())
    {
        if let Some((xs, ys)) = tok.split_once('/')
            && let (Ok(x), Ok(y)) = (
                xs.trim().replace(',', ".").parse::<f64>(),
                ys.trim().replace(',', ".").parse::<f64>(),
            )
            && x.is_finite()
            && y.is_finite()
        {
            pts.push(ColorCurvePoint {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            });
        }
    }
    pts.sort_by(|a, b| a.x.total_cmp(&b.x));
    pts
}

/// Format `ColorCurvePoint`s into MLT `avfilter.curves` space-separated `"x/y x/y"` format,
/// enforcing Kdenlive's `0.004` minimum X spacing (`assetparametermodel.cpp:452`).
pub(crate) fn format_avfilter_curve_points(pts: &[ColorCurvePoint]) -> String {
    if pts.is_empty() {
        return String::new();
    }
    let mut sorted: Vec<ColorCurvePoint> = pts
        .iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .map(|p| ColorCurvePoint {
            x: p.x.clamp(0.0, 1.0),
            y: p.y.clamp(0.0, 1.0),
        })
        .collect();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));

    const MIN_X_DIST: f64 = 0.004;
    let mut out = Vec::with_capacity(sorted.len());
    let mut prev_x = -1.0_f64;
    for pt in sorted {
        let x = if prev_x >= 0.0 && pt.x - prev_x < MIN_X_DIST {
            (prev_x + MIN_X_DIST).min(1.0)
        } else {
            pt.x
        };
        if prev_x >= 0.0 && (x - prev_x).abs() < 1e-5 {
            continue;
        }
        prev_x = x;
        out.push(format!("{x:.4}/{:.4}", pt.y));
    }
    out.join(" ")
}

/// Parse Kdenlive `frei0r.bezier_curves` (`CubicBezierSpline::toString()`:
/// `"h1x;h1y#px;py#h2x;h2y|..."`) into curve anchor `(px, py)` points.
pub(crate) fn parse_frei0r_bezier_curve(raw: &str) -> Vec<ColorCurvePoint> {
    let mut pts = Vec::new();
    for bpoint in raw.split('|').map(str::trim).filter(|s| !s.is_empty()) {
        let triples: Vec<&str> = bpoint.split('#').collect();
        // BPoint order: [h1, p, h2]
        let anchor = if triples.len() == 3 {
            triples[1]
        } else {
            triples[0]
        };
        if let Some((xs, ys)) = anchor.split_once(';')
            && let (Ok(x), Ok(y)) = (
                xs.trim().replace(',', ".").parse::<f64>(),
                ys.trim().replace(',', ".").parse::<f64>(),
            )
            && x.is_finite()
            && y.is_finite()
        {
            pts.push(ColorCurvePoint {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            });
        }
    }
    pts.sort_by(|a, b| a.x.total_cmp(&b.x));
    pts
}

// ── Rotoscoping & Alphaspot Mask Parsers ─────────────────────────────────────

/// Map Kdenlive `alpha_operation` string (`clear`, `max`, `min`, `add`, `sub`) to `MaskBlendMode`.
pub(crate) fn parse_roto_alpha_op(op: &str) -> MaskBlendMode {
    match op.trim().to_ascii_lowercase().as_str() {
        "sub" | "subtract" => MaskBlendMode::Subtract,
        "min" | "minimum" => MaskBlendMode::Intersect,
        _ => MaskBlendMode::Add,
    }
}

/// Map `MaskBlendMode` to Kdenlive `rotoscoping` `alpha_operation`.
pub(crate) fn mask_blend_to_roto_alpha_op(mode: MaskBlendMode, is_first: bool) -> &'static str {
    if is_first {
        "clear"
    } else {
        match mode {
            MaskBlendMode::Add => "add",
            MaskBlendMode::Subtract => "sub",
            MaskBlendMode::Intersect => "min",
        }
    }
}

fn parse_bpoint_list(val: &Value) -> Vec<BezierVertex> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut verts = Vec::with_capacity(arr.len());
    for item in arr {
        // Kdenlive `RotoHelper::getPoints` skips a leading tracking-flag string if present.
        if item.is_string() {
            continue;
        }
        let Some(triple) = item.as_array() else {
            continue;
        };
        if triple.len() < 3 {
            continue;
        }
        let read_pt = |v: &Value| -> Option<(f64, f64)> {
            let pair = v.as_array()?;
            if pair.len() < 2 {
                return None;
            }
            Some((pair[0].as_f64()?, pair[1].as_f64()?))
        };
        if let (Some((h1x, h1y)), Some((px, py)), Some((h2x, h2y))) = (
            read_pt(&triple[0]),
            read_pt(&triple[1]),
            read_pt(&triple[2]),
        ) {
            let smooth = (h1x - px).hypot(h1y - py) > 1e-5 || (h2x - px).hypot(h2y - py) > 1e-5;
            verts.push(BezierVertex {
                x: px,
                y: py,
                in_x: h1x,
                in_y: h1y,
                out_x: h2x,
                out_y: h2y,
                smooth,
            });
        }
    }
    verts
}

/// Parse a Kdenlive `rotoscoping` or `mask_start-rotoscoping` filter into a canonical `MaskLayer`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_rotoscoping_mask(
    props: &BTreeMap<String, String>,
    prefix: &str,
    entry_in_frame: i64,
    seq_fps: Rational,
    seq_w: f64,
    seq_h: f64,
    disabled: bool,
    name: &str,
) -> Option<MaskLayer> {
    let get = |k: &str| -> Option<&str> {
        let full = format!("{prefix}{k}");
        props
            .get(&full)
            .or_else(|| props.get(k))
            .map(String::as_str)
    };
    let spline_raw = get("spline")?.trim();
    if spline_raw.is_empty() {
        return None;
    }
    let json_val: Value = serde_json::from_str(spline_raw).ok()?;
    let fps_f = seq_fps.as_f64().max(1.0);

    let mut frame_splines: Vec<(i64, Vec<BezierVertex>)> = Vec::new();
    match &json_val {
        Value::Object(map) => {
            for (k, v) in map {
                let frame = k.trim().parse::<i64>().unwrap_or(entry_in_frame);
                let verts = parse_bpoint_list(v);
                if verts.len() >= 3 {
                    frame_splines.push((frame, verts));
                }
            }
            frame_splines.sort_by_key(|(f, _)| *f);
        }
        Value::Array(_) => {
            let verts = parse_bpoint_list(&json_val);
            if verts.len() >= 3 {
                frame_splines.push((entry_in_frame, verts));
            }
        }
        _ => return None,
    }
    if frame_splines.is_empty() {
        return None;
    }

    let base_verts = frame_splines[0].1.clone();
    let geometry = MaskGeometry::Bezier {
        vertices: base_verts,
        closed: true,
    };

    let keyframes = if frame_splines.len() > 1 {
        frame_splines
            .iter()
            .map(|(frame, verts)| {
                let g = MaskGeometry::Bezier {
                    vertices: verts.clone(),
                    closed: true,
                };
                let (cx, cy, rx, ry, rot) = g.bounding_center_and_radii_in_frame(seq_w, seq_h);
                let local_f = if *frame >= entry_in_frame {
                    *frame - entry_in_frame
                } else {
                    (*frame).max(0)
                };
                MaskKeyframe {
                    time_sec: local_f as f64 / fps_f,
                    center_x: cx,
                    center_y: cy,
                    radius_x: rx,
                    radius_y: ry,
                    rotation_deg: rot,
                    feather: None,
                    homography: None,
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let blend_mode = get("alpha_operation")
        .map(parse_roto_alpha_op)
        .unwrap_or(MaskBlendMode::Add);
    let inverted = get("invert").is_some_and(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"));
    let feather_px = get("feather")
        .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
        .unwrap_or(0.0);
    let feather = (feather_px / seq_w.max(1.0)).clamp(0.0, 1.0);

    Some(MaskLayer {
        name: name.to_string(),
        blend_mode,
        inverted,
        enabled: !disabled,
        opacity: 100.0,
        feather,
        expansion: 0.0,
        geometry,
        keyframes,
    })
}

/// Parse a Kdenlive `frei0r.alphaspot` or `mask_start-frei0r.alphaspot` filter into a `MaskLayer`.
pub(crate) fn parse_alphaspot_mask(
    props: &BTreeMap<String, String>,
    prefix: &str,
    entry_in_sec: f64,
    seq_fps: Rational,
    disabled: bool,
    name: &str,
    parse_scalar_kfs: fn(&str, f64, Rational) -> Vec<nle_core::ScalarKeyframe>,
) -> Option<MaskLayer> {
    let get = |k: &str| -> Option<&str> {
        let full = format!("{prefix}{k}");
        props
            .get(&full)
            .or_else(|| props.get(k))
            .map(String::as_str)
    };
    let read_kfs = |k: &str, default_val: f64| -> Vec<nle_core::ScalarKeyframe> {
        get(k)
            .map(|raw| parse_scalar_kfs(raw, entry_in_sec, seq_fps))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                vec![nle_core::ScalarKeyframe {
                    time_sec: 0.0,
                    value: default_val,
                }]
            })
    };

    let shape_val = get("Shape")
        .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
        .unwrap_or(0.0);
    let px_kfs = read_kfs("Position X", 0.5);
    let py_kfs = read_kfs("Position Y", 0.5);
    let sx_kfs = read_kfs("Size X", 0.1);
    let sy_kfs = read_kfs("Size Y", 0.1);
    let tilt_kfs = read_kfs("Tilt", 0.5);
    let tw_kfs = read_kfs("Transition width", 0.2);

    let cx = px_kfs[0].value;
    let cy = py_kfs[0].value;
    let rx = sx_kfs[0].value.clamp(0.001, 1.0);
    let ry = sy_kfs[0].value.clamp(0.001, 1.0);
    let rot_deg = (tilt_kfs[0].value - 0.5) * 360.0;
    let feather = (tw_kfs[0].value * 0.25).clamp(0.0, 1.0);

    let is_ellipse = (shape_val - 0.38).abs() < 0.15;
    let geometry = if is_ellipse {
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
        let corner = |dx: f64, dy: f64| -> (f64, f64) {
            (cx + dx * cos_r - dy * sin_r, cy + dx * sin_r + dy * cos_r)
        };
        MaskGeometry::Quad {
            corners: [
                corner(-rx, -ry),
                corner(rx, -ry),
                corner(rx, ry),
                corner(-rx, ry),
            ],
        }
    };

    // Collect union of animation timestamps if any channel is keyframed
    let mut times: Vec<f64> = Vec::new();
    for list in [&px_kfs, &py_kfs, &sx_kfs, &sy_kfs, &tilt_kfs] {
        if list.len() > 1 {
            for k in list {
                if !times.iter().any(|t| (t - k.time_sec).abs() < 1e-4) {
                    times.push(k.time_sec);
                }
            }
        }
    }
    times.sort_by(|a, b| a.total_cmp(b));

    let eval = |kfs: &[nle_core::ScalarKeyframe], t: f64| -> f64 {
        if kfs.len() == 1 || t <= kfs[0].time_sec {
            return kfs[0].value;
        }
        let last = kfs[kfs.len() - 1];
        if t >= last.time_sec {
            return last.value;
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = w[1].time_sec - w[0].time_sec;
                let a = if dt.abs() > 1e-9 {
                    (t - w[0].time_sec) / dt
                } else {
                    0.0
                };
                return w[0].value + (w[1].value - w[0].value) * a;
            }
        }
        last.value
    };

    let keyframes = if times.len() > 1 {
        times
            .into_iter()
            .map(|t| MaskKeyframe {
                time_sec: t,
                center_x: eval(&px_kfs, t),
                center_y: eval(&py_kfs, t),
                radius_x: eval(&sx_kfs, t).clamp(0.001, 1.0),
                radius_y: eval(&sy_kfs, t).clamp(0.001, 1.0),
                rotation_deg: (eval(&tilt_kfs, t) - 0.5) * 360.0,
                feather: None,
                homography: None,
            })
            .collect()
    } else {
        Vec::new()
    };

    let op_val = get("Operation")
        .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
        .unwrap_or(0.0);
    let blend_mode = if op_val >= 0.85 {
        MaskBlendMode::Subtract
    } else if (op_val - 0.5).abs() < 0.12 {
        MaskBlendMode::Intersect
    } else {
        MaskBlendMode::Add
    };

    let min_v = get("Min")
        .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
        .unwrap_or(0.0);
    let max_v = get("Max")
        .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
        .unwrap_or(1.0);
    let inverted = min_v > max_v;

    Some(MaskLayer {
        name: name.to_string(),
        blend_mode,
        inverted,
        enabled: !disabled,
        opacity: 100.0,
        feather,
        expansion: 0.0,
        geometry,
        keyframes,
    })
}

// ── Rotoscoping Mask Serialization (Writer) ──────────────────────────────────

fn serialize_bezier_verts_json(verts: &[BezierVertex]) -> Value {
    Value::Array(
        verts
            .iter()
            .map(|v| json!([[v.in_x, v.in_y], [v.x, v.y], [v.out_x, v.out_y]]))
            .collect(),
    )
}

fn transform_bezier_verts_for_keyframe(
    base_verts: &[BezierVertex],
    base_bounds: (f64, f64, f64, f64, f64),
    kf: &MaskKeyframe,
    seq_w: f64,
    seq_h: f64,
) -> Vec<BezierVertex> {
    if let Some(h) = &kf.homography {
        return base_verts
            .iter()
            .map(|v| {
                let (x, y) = mat3_apply_point(h, v.x, v.y);
                let (in_x, in_y) = mat3_apply_point(h, v.in_x, v.in_y);
                let (out_x, out_y) = mat3_apply_point(h, v.out_x, v.out_y);
                BezierVertex {
                    x,
                    y,
                    in_x,
                    in_y,
                    out_x,
                    out_y,
                    smooth: v.smooth,
                }
            })
            .collect();
    }

    let (bcx, bcy, brx, bry, brot) = base_bounds;
    let sx = if brx > 1e-6 { kf.radius_x / brx } else { 1.0 };
    let sy = if bry > 1e-6 { kf.radius_y / bry } else { 1.0 };
    let drot = (kf.rotation_deg - brot).to_radians();
    let (sin_r, cos_r) = drot.sin_cos();

    let xform = |x: f64, y: f64| -> (f64, f64) {
        let dx_px = (x - bcx) * sx * seq_w;
        let dy_px = (y - bcy) * sy * seq_h;
        let rx = dx_px * cos_r - dy_px * sin_r;
        let ry = dx_px * sin_r + dy_px * cos_r;
        (kf.center_x + rx / seq_w, kf.center_y + ry / seq_h)
    };

    base_verts
        .iter()
        .map(|v| {
            let (x, y) = xform(v.x, v.y);
            let (in_x, in_y) = xform(v.in_x, v.in_y);
            let (out_x, out_y) = xform(v.out_x, v.out_y);
            BezierVertex {
                x,
                y,
                in_x,
                in_y,
                out_x,
                out_y,
                smooth: v.smooth,
            }
        })
        .collect()
}

/// Build Kdenlive `rotoscoping` `spline` JSON string matching `KeyframeModel::getRotoProperty`
/// (`{"0000": [[[h1x,h1y],[px,py],[h2x,h2y]], ...], ...}`).
pub(crate) fn build_rotoscoping_spline_json(
    mask: &MaskLayer,
    entry_in_f: i64,
    entry_out_f: i64,
    seq_w: f64,
    seq_h: f64,
    seq_fps: Rational,
) -> Option<String> {
    let base_verts = mask.geometry.to_bezier_vertices(seq_w, seq_h)?;
    if base_verts.len() < 3 {
        return None;
    }
    let fps_f = seq_fps.as_f64().max(1.0);
    let max_frame = entry_out_f.max(entry_in_f).max(1) as f64;
    let pad_width = (max_frame.log10().floor() as usize) + 1;

    let mut obj = Map::new();
    if mask.keyframes.len() > 1 {
        let base_bounds = mask.geometry.bounding_center_and_radii_in_frame(seq_w, seq_h);
        for kf in &mask.keyframes {
            let frame = (entry_in_f + (kf.time_sec * fps_f).round() as i64).max(0);
            let verts =
                transform_bezier_verts_for_keyframe(&base_verts, base_bounds, kf, seq_w, seq_h);
            let key = format!("{frame:0>pad_width$}");
            obj.insert(key, serialize_bezier_verts_json(&verts));
        }
    } else {
        let key = format!("{:0>pad_width$}", entry_in_f.max(0));
        obj.insert(key, serialize_bezier_verts_json(&base_verts));
    }

    serde_json::to_string(&Value::Object(obj)).ok()
}

/// Emit Kdenlive `mask_start-rotoscoping` (+ chained `rotoscoping` layers for multi-mask stacks).
/// Returns `true` if at least one vector mask was emitted (meaning caller must emit `mask_apply`
/// after the enclosed effect(s)).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_kdenlive_mask_start_chain(
    out: &mut String,
    masks: &[MaskLayer],
    entry_in_f: i64,
    entry_out_f: i64,
    seq_w: f64,
    seq_h: f64,
    seq_fps: Rational,
    next_filter_idx: &mut usize,
) -> bool {
    let mut emitted_any = false;
    for mask in masks {
        if !mask.enabled || mask.is_ai_mask() {
            continue;
        }
        let Some(spline_json) =
            build_rotoscoping_spline_json(mask, entry_in_f, entry_out_f, seq_w, seq_h, seq_fps)
        else {
            continue;
        };
        let (norm_blend, norm_invert) = mask.normalized_blend_and_invert();
        let alpha_op = mask_blend_to_roto_alpha_op(norm_blend, !emitted_any);
        let invert_flag = if norm_invert { 1 } else { 0 };
        let feather_px = (mask.feather * seq_w).round().clamp(0.0, 500.0) as i64;
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;

        if !emitted_any {
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"filter\">rotoscoping</property>\n\
                 \x20   <property name=\"mlt_service\">mask_start</property>\n\
                 \x20   <property name=\"kdenlive_id\">mask_start-rotoscoping</property>\n\
                 \x20   <property name=\"filter.spline\">{}</property>\n\
                 \x20   <property name=\"filter.mode\">alpha</property>\n\
                 \x20   <property name=\"filter.alpha_operation\">{alpha_op}</property>\n\
                 \x20   <property name=\"filter.invert\">{invert_flag}</property>\n\
                 \x20   <property name=\"filter.feather\">{feather_px}</property>\n\
                 \x20   <property name=\"filter.feather_passes\">1</property>\n\
                 \x20  </filter>\n",
                xml_escape(&spline_json),
            ));
            emitted_any = true;
        } else {
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">rotoscoping</property>\n\
                 \x20   <property name=\"kdenlive_id\">rotoscoping</property>\n\
                 \x20   <property name=\"spline\">{}</property>\n\
                 \x20   <property name=\"mode\">alpha</property>\n\
                 \x20   <property name=\"alpha_operation\">{alpha_op}</property>\n\
                 \x20   <property name=\"invert\">{invert_flag}</property>\n\
                 \x20   <property name=\"feather\">{feather_px}</property>\n\
                 \x20   <property name=\"feather_passes\">1</property>\n\
                 \x20  </filter>\n",
                xml_escape(&spline_json),
            ));
        }
    }
    emitted_any
}

/// Emit Kdenlive `mask_apply` closing filter.
pub(crate) fn emit_kdenlive_mask_apply(out: &mut String, next_filter_idx: &mut usize) {
    let fid = format!("filter{next_filter_idx}");
    *next_filter_idx += 1;
    out.push_str(&format!(
        "   <filter id=\"{fid}\">\n\
         \x20   <property name=\"transition\">qtblend</property>\n\
         \x20   <property name=\"mlt_service\">mask_apply</property>\n\
         \x20   <property name=\"kdenlive_id\">mask_apply</property>\n\
         \x20  </filter>\n"
    ));
}

// ── Structured Color Grade Emitter (LumetriData -> MLT/Kdenlive Filters) ─────

/// Emit native Kdenlive color grading filters for a `LumetriData` grade, wrapping in
/// `mask_start-rotoscoping` / `mask_apply` if the grade carries vector masks.
/// Returns `true` if at least one color filter was emitted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_lumetri_as_kdenlive_filters(
    out: &mut String,
    grade: &LumetriData,
    entry_in_f: i64,
    entry_out_f: i64,
    seq_w: f64,
    seq_h: f64,
    seq_fps: Rational,
    next_filter_idx: &mut usize,
) -> bool {
    let has_exposure = grade.exposure.is_some_and(|v| v.abs() > 1e-4)
        || grade.blacks.is_some_and(|v| v.abs() > 1e-4);
    let has_eq = grade.contrast.is_some_and(|v| v.abs() > 1e-4)
        || grade.saturation.is_some_and(|v| (v - 100.0).abs() > 1e-3);
    let has_temp = grade.temperature.is_some_and(|v| v.abs() > 1e-4);
    let has_vibrance = grade.vibrance.is_some_and(|v| v.abs() > 1e-4);
    let has_sharpen = grade.sharpen.is_some_and(|v| v.abs() > 1e-4);
    let has_hue = grade.hue.is_some_and(|v| v.abs() > 1e-4);
    let has_wheels = grade.shadows_wheel.is_some_and(|w| !w.is_neutral())
        || grade.midtones_wheel.is_some_and(|w| !w.is_neutral())
        || grade.highlights_wheel.is_some_and(|w| !w.is_neutral());
    let has_curves = grade.curves.as_ref().is_some_and(|c| !c.is_empty());

    if !(has_exposure
        || has_eq
        || has_temp
        || has_vibrance
        || has_sharpen
        || has_hue
        || has_wheels
        || has_curves)
    {
        return false;
    }

    let masked = if !grade.masks.is_empty() {
        emit_kdenlive_mask_start_chain(
            out,
            &grade.masks,
            entry_in_f,
            entry_out_f,
            seq_w,
            seq_h,
            seq_fps,
            next_filter_idx,
        )
    } else {
        false
    };

    if has_exposure {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        let exp = grade.exposure.unwrap_or(0.0).clamp(-3.0, 3.0);
        let blk = (grade.blacks.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">avfilter.exposure</property>\n\
             \x20   <property name=\"kdenlive_id\">avfilter.exposure</property>\n\
             \x20   <property name=\"av.exposure\">{exp:.4}</property>\n\
             \x20   <property name=\"av.black\">{blk:.4}</property>\n\
             \x20  </filter>\n"
        ));
    }

    if has_eq {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        let contrast = (1.0 + grade.contrast.unwrap_or(0.0) / 100.0).clamp(0.0, 3.0);
        let sat = (grade.saturation.unwrap_or(100.0) / 100.0).clamp(0.0, 5.0);
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">avfilter.eq</property>\n\
             \x20   <property name=\"kdenlive_id\">avfilter.eq</property>\n\
             \x20   <property name=\"av.contrast\">{contrast:.4}</property>\n\
             \x20   <property name=\"av.brightness\">0</property>\n\
             \x20   <property name=\"av.saturation\">{sat:.4}</property>\n\
             \x20   <property name=\"av.gamma\">1</property>\n\
             \x20  </filter>\n"
        ));
    }

    if has_temp {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        let temp_k = (6500.0 + grade.temperature.unwrap_or(0.0) * 35.0).clamp(1000.0, 40000.0);
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">avfilter.colortemperature</property>\n\
             \x20   <property name=\"kdenlive_id\">avfilter.colortemperature</property>\n\
             \x20   <property name=\"av.temperature\">{temp_k:.1}</property>\n\
             \x20   <property name=\"av.mix\">1</property>\n\
             \x20   <property name=\"av.saturation\">0.5</property>\n\
             \x20   <property name=\"av.pl\">0</property>\n\
             \x20  </filter>\n"
        ));
    }

    if has_hue {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        let hue = grade.hue.unwrap_or(0.0).clamp(-180.0, 180.0);
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">avfilter.huesaturation</property>\n\
             \x20   <property name=\"kdenlive_id\">avfilter.huesaturation</property>\n\
             \x20   <property name=\"av.colors\">a</property>\n\
             \x20   <property name=\"av.hue\">{hue:.2}</property>\n\
             \x20   <property name=\"av.sat\">0</property>\n\
             \x20   <property name=\"av.intensity\">0</property>\n\
             \x20  </filter>\n"
        ));
    }

    if has_vibrance {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        let intensity = (grade.vibrance.unwrap_or(0.0) / 50.0).clamp(-2.0, 2.0);
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">avfilter.vibrance</property>\n\
             \x20   <property name=\"kdenlive_id\">avfilter.vibrance</property>\n\
             \x20   <property name=\"av.intensity\">{intensity:.3}</property>\n\
             \x20  </filter>\n"
        ));
    }

    if has_sharpen {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        let la = (grade.sharpen.unwrap_or(0.0) / 100.0 * 1.5).clamp(-2.0, 5.0);
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">avfilter.unsharp</property>\n\
             \x20   <property name=\"kdenlive_id\">avfilter.unsharp</property>\n\
             \x20   <property name=\"av.lx\">5</property>\n\
             \x20   <property name=\"av.ly\">5</property>\n\
             \x20   <property name=\"av.la\">{la:.3}</property>\n\
             \x20   <property name=\"av.cx\">5</property>\n\
             \x20   <property name=\"av.cy\">5</property>\n\
             \x20   <property name=\"av.ca\">0</property>\n\
             \x20  </filter>\n"
        ));
    }

    if has_wheels {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        let lift = grade
            .shadows_wheel
            .map(color_wheel_to_rgb_deltas)
            .unwrap_or([0.0; 3]);
        let gamma_d = grade
            .midtones_wheel
            .map(color_wheel_to_rgb_deltas)
            .unwrap_or([0.0; 3]);
        let gain_d = grade
            .highlights_wheel
            .map(color_wheel_to_rgb_deltas)
            .unwrap_or([0.0; 3]);
        let gamma = [
            (1.0 + gamma_d[0]).clamp(0.05, 5.0),
            (1.0 + gamma_d[1]).clamp(0.05, 5.0),
            (1.0 + gamma_d[2]).clamp(0.05, 5.0),
        ];
        let gain = [
            (1.0 + gain_d[0]).clamp(0.0, 5.0),
            (1.0 + gain_d[1]).clamp(0.0, 5.0),
            (1.0 + gain_d[2]).clamp(0.0, 5.0),
        ];
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">lift_gamma_gain</property>\n\
             \x20   <property name=\"kdenlive_id\">lift_gamma_gain</property>\n\
             \x20   <property name=\"lift_r\">{:.4}</property>\n\
             \x20   <property name=\"lift_g\">{:.4}</property>\n\
             \x20   <property name=\"lift_b\">{:.4}</property>\n\
             \x20   <property name=\"gamma_r\">{:.4}</property>\n\
             \x20   <property name=\"gamma_g\">{:.4}</property>\n\
             \x20   <property name=\"gamma_b\">{:.4}</property>\n\
             \x20   <property name=\"gain_r\">{:.4}</property>\n\
             \x20   <property name=\"gain_g\">{:.4}</property>\n\
             \x20   <property name=\"gain_b\">{:.4}</property>\n\
             \x20  </filter>\n",
            lift[0], lift[1], lift[2], gamma[0], gamma[1], gamma[2], gain[0], gain[1], gain[2],
        ));
    }

    if let Some(curves) = &grade.curves
        && !curves.is_empty()
    {
        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        out.push_str(&format!(
            "   <filter id=\"{fid}\">\n\
             \x20   <property name=\"mlt_service\">avfilter.curves</property>\n\
             \x20   <property name=\"kdenlive_id\">avfilter.curves</property>\n"
        ));
        if !curves.luma.is_empty() {
            out.push_str(&format!(
                "    <property name=\"av.master\">{}</property>\n",
                format_avfilter_curve_points(&curves.luma)
            ));
        }
        if !curves.red.is_empty() {
            out.push_str(&format!(
                "    <property name=\"av.r\">{}</property>\n",
                format_avfilter_curve_points(&curves.red)
            ));
        }
        if !curves.green.is_empty() {
            out.push_str(&format!(
                "    <property name=\"av.g\">{}</property>\n",
                format_avfilter_curve_points(&curves.green)
            ));
        }
        if !curves.blue.is_empty() {
            out.push_str(&format!(
                "    <property name=\"av.b\">{}</property>\n",
                format_avfilter_curve_points(&curves.blue)
            ));
        }
        out.push_str("   </filter>\n");
    }

    if masked {
        emit_kdenlive_mask_apply(out, next_filter_idx);
    }

    true
}

/// Ensure a `ColorCurves` struct is initialized on `LumetriData` and return a mutable ref.
pub(crate) fn curves_mut(grade: &mut LumetriData) -> &mut ColorCurves {
    grade.curves.get_or_insert_with(ColorCurves::default)
}
