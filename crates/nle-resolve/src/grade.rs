use crate::binary::{
    ProtoField, ProtoValue, decode_flag_prefixed_hex, decode_protobuf, encode_protobuf, hex_encode,
};
use nle_core::{
    ColorCurvePoint, ColorCurves, ColorSliceData, ColorSliceEntry, ColorWheel, HdrGradeData,
    HdrZoneData, LumetriData,
};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

// ── Resolve 21.2 Primary Corrector (Corrector 1) DRX Parameter IDs ────
// Verified directly against live DaVinci Resolve Studio 21.2 `.drp` exports.
const DRX_HUE_ID: u64 = 0x0600_0004; // 100_663_300: (ui - 50.0) / 50.0 = deg / 180.0, neutral 0.0
const DRX_SATURATION_ID: u64 = 0x0600_0005; // 100_663_301: ui / 50.0, neutral 1.0
const DRX_LIFT_R_ID: u64 = 0x0600_0018; // 100_663_320: ui * 2.0, neutral 0.0
const DRX_LIFT_G_ID: u64 = 0x0600_0019; // 100_663_321: ui * 2.0, neutral 0.0
const DRX_LIFT_B_ID: u64 = 0x0600_001A; // 100_663_322: ui * 2.0, neutral 0.0
const DRX_LIFT_Y_ID: u64 = 0x0600_001B; // 100_663_323: ui * 2.0, neutral 0.0
const DRX_GAIN_R_ID: u64 = 0x0600_001D; // 100_663_325: ui * 1.0, neutral 1.0
const DRX_GAIN_G_ID: u64 = 0x0600_001E; // 100_663_326: ui * 1.0, neutral 1.0
const DRX_GAIN_B_ID: u64 = 0x0600_001F; // 100_663_327: ui * 1.0, neutral 1.0
const DRX_GAIN_Y_ID: u64 = 0x0600_0020; // 100_663_328: ui * 1.0, neutral 1.0
const DRX_GAMMA_R_ID: u64 = 0x0600_0022; // 100_663_330: ui * 4.0, neutral 0.0
const DRX_GAMMA_G_ID: u64 = 0x0600_0023; // 100_663_331: ui * 4.0, neutral 0.0
const DRX_GAMMA_B_ID: u64 = 0x0600_0024; // 100_663_332: ui * 4.0, neutral 0.0
const DRX_GAMMA_Y_ID: u64 = 0x0600_0025; // 100_663_333: ui * 4.0, neutral 0.0
const DRX_OFFSET_R_ID: u64 = 0x0600_007D; // 100_663_421: (ui - 25.0) / 25.0, neutral 0.0
const DRX_OFFSET_G_ID: u64 = 0x0600_007E; // 100_663_422: (ui - 25.0) / 25.0, neutral 0.0
const DRX_OFFSET_B_ID: u64 = 0x0600_007F; // 100_663_423: (ui - 25.0) / 25.0, neutral 0.0
#[allow(dead_code)]
const DRX_LUM_MIX_ID: u64 = 0x8600_000B; // 2_248_146_955: ui / 100.0, neutral 1.0
// Color Page Blur / Sharpen radius deltas from neutral 0.50 (negative = sharpen, positive = blur)
const DRX_BLUR_R_ID: u64 = 0x8600_0052;
const DRX_BLUR_G_ID: u64 = 0x8600_0053;
const DRX_BLUR_B_ID: u64 = 0x8600_0054;
const DRX_BLUR_EN_ID: u64 = 0x8600_0136; // f2 = varint(2)
// Custom RGB/Luma Curves enable flags (`f2 = varint(4)`) and control points (`f8` message)
const DRX_CURVE_R_EN_ID: u64 = 0x8600_00BB;
const DRX_CURVE_G_EN_ID: u64 = 0x8600_00BD;
const DRX_CURVE_B_EN_ID: u64 = 0x8600_00BE;
const DRX_CURVE_Y_EN_ID: u64 = 0x8600_00BF;
const DRX_CURVE_R_ID: u64 = 0x8600_0506;
const DRX_CURVE_G_ID: u64 = 0x8600_0507;
const DRX_CURVE_B_ID: u64 = 0x8600_0508;
const DRX_CURVE_Y_ID: u64 = 0x8600_0509;
// Hue / Saturation / Luma Secondary Curves (`0x8600_00CF = 2` enable + `0x8600_0400..0404` cubic Bezier `f8`)
const DRX_HUE_CURVES_EN_ID: u64 = 0x8600_00CF;
const DRX_HUE_VS_HUE_FLAG_ID: u64 = 0x8600_00B7;
const DRX_HUE_VS_SAT_FLAG_ID: u64 = 0x8600_00B8;
const DRX_HUE_VS_LUM_FLAG_ID: u64 = 0x8600_00B9;
const DRX_HUE_VS_LUM_EN2_ID: u64 = 0x8600_0118;
const DRX_LUM_VS_SAT_FLAG_ID: u64 = 0x8600_00BA;
const DRX_SAT_VS_SAT_FLAG_ID: u64 = 0x8600_0103;
const DRX_SAT_VS_LUM_FLAG_ID: u64 = 0x8600_0202;
const DRX_HUE_VS_HUE_ID: u64 = 0x8600_0400;
const DRX_HUE_VS_SAT_ID: u64 = 0x8600_0401;
const DRX_HUE_VS_LUM_ID: u64 = 0x8600_0402;
const DRX_LUM_VS_SAT_ID: u64 = 0x8600_0403;
const DRX_SAT_VS_SAT_ID: u64 = 0x8600_0404;
const DRX_SAT_VS_LUM_ID: u64 = 0x8600_0405;
// RGB Mixer 3x3 matrix deltas (`0x8600_00C2..00CA`)
const DRX_RGB_MIXER_START_ID: u64 = 0x8600_00C2;
const DRX_RGB_MIXER_END_ID: u64 = 0x8600_00CA;
const DRX_CONTRAST_ID: u64 = 0x8600_00C1; // 2_248_147_137: ui * 1.0, neutral 1.0
const DRX_HIGHLIGHTS_ID: u64 = 0x8600_0110; // 2_248_147_216: ui * 1.0, neutral 0.0
const DRX_SHADOWS_ID: u64 = 0x8600_0111; // 2_248_147_217: ui * 1.0, neutral 0.0
const DRX_COLOR_BOOST_ID: u64 = 0x8600_0112; // 2_248_147_218: ui * 1.0, neutral 0.0
const DRX_MID_DETAIL_ID: u64 = 0x8600_0113; // 2_248_147_219: ui * 1.0, neutral 0.0
const DRX_TEMP_ID: u64 = 0x8600_0115; // 2_248_147_221: ui * 1.0, neutral 0.0
const DRX_TINT_ID: u64 = 0x8600_0116; // 2_248_147_222: ui * 1.0, neutral 0.0
// HDR Color Wheels (Node tool flag `0xC000_00DB: f4 = 1`)
const DRX_HDR_CONTRAST_ID: u64 = 0x8600_0301;
const DRX_HDR_PIVOT_ID: u64 = 0x8600_0302;
const DRX_HDR_SAT_ID: u64 = 0x8600_0303;
const DRX_HDR_ZONES_ID: u64 = 0x8600_0305; // f16 = repeated f1 zone messages
const DRX_HDR_EN_ID: u64 = 0x8600_0309; // f2 = varint(4)
const DRX_TOOL_HDR_WHEELS: u64 = 0xC000_00DB;
// ColorSlice (Node tool flag `0xC000_00DC: f4 = 1`)
const DRX_CSLICE_G0_ID: u64 = 0x8600_0600;
const DRX_CSLICE_SLICES_ID: u64 = 0x8600_0606; // f24 = repeated f1 slice messages
const DRX_CSLICE_TAIL_ID: u64 = 0x8600_0607; // f12 = { f1: bytes }
const DRX_TOOL_COLOR_SLICE: u64 = 0xC000_00DC;

// ── Inspector Stabilization (Corrector 10) ────────────────────────────
const DRX_STAB_CORRECTOR_ID: u64 = 10;
const DRX_STAB_MODE_PARAM_ID: u64 = 0x1030_0016; // 271_581_206
const DRX_STAB_OPTS_PARAM_ID: u64 = 0x1030_001D; // 271_581_213

const VERSION_TABLE_FIELDS_BLOB: &str = "00000001000000010000002200410063007400690076006500560065007200730069006f006e0054007900700065000000020000000000";

// Rec.709 luminance weights matching Resolve's Primaries Y channel and Premiere's BasicCorrection3.
const LUMA_R: f64 = 0.2126;
const LUMA_G: f64 = 0.7152;
const LUMA_B: f64 = 0.0722;

// Premiere Lumetri <-> Resolve Primaries calibration scales.
// Premiere BasicCorrection3 applies Exposure (`pow(2, exp)`) in linearized gamma-2.2 space,
// whereas Resolve Primary Gain operates in gamma-encoded display space (`gain = 2^(exp / 2.2)`).
// Premiere's Color Wheels have a soft shadow/highlight roll-off, whereas Resolve Lift/Gamma
// directly shift the black floor and midtone exponent, so Lift/Gamma need finer scales.
const EXPOSURE_GAMMA: f64 = 2.2;
const LIFT_CHROMA_SCALE: f64 = 0.06;
const LIFT_LUMA_SCALE: f64 = 0.12;
const GAMMA_CHROMA_SCALE: f64 = 0.08;
const GAMMA_LUMA_SCALE: f64 = 0.15;
const GAIN_CHROMA_SCALE: f64 = 0.25;
const GAIN_LUMA_SCALE: f64 = 0.25;
const BLACKS_TO_LIFT_SCALE: f64 = 0.05;
const WHITES_TO_GAIN_SCALE: f64 = 0.10;
const CONTRAST_PREMIERE_TO_RESOLVE: f64 = 0.005;
const SHADOWS_HIGHLIGHTS_SCALE: f64 = 0.5;
const TEMP_PREMIERE_TO_RESOLVE: f64 = 10.0;

fn grade_parameter_raw(param_id: u64, val_msg: Vec<u8>) -> ProtoField {
    let entry = encode_protobuf(&[
        ProtoField::varint(1, param_id),
        ProtoField::bytes(2, val_msg),
    ]);
    ProtoField::bytes(3, entry)
}

fn f32_val_msg(value: f32) -> Vec<u8> {
    encode_protobuf(&[ProtoField::f32_le(1, value)])
}

fn varint_val_msg(value: u64) -> Vec<u8> {
    encode_protobuf(&[ProtoField::varint(2, value)])
}

/// Convert sorted anchor points `[(x, y)]` into Resolve's cubic Bezier triplet sequence
/// `[A_0, Out_0, In_1, A_1, Out_1, In_2, ..., A_{n-1}]` (`3*(n-1) + 1` points) using smooth
/// monotone/Catmull-Rom tangents clamped to `[y_min, y_max]`.
fn anchors_to_cubic_bezier(anchors: &[(f64, f64)], y_min: f64, y_max: f64) -> Vec<(f64, f64)> {
    let n = anchors.len();
    if n < 2 {
        return anchors.to_vec();
    }
    let mut slopes = vec![0.0_f64; n];
    for i in 0..n {
        let s = if i == 0 {
            let dx = (anchors[1].0 - anchors[0].0).max(1e-6);
            (anchors[1].1 - anchors[0].1) / dx
        } else if i == n - 1 {
            let dx = (anchors[n - 1].0 - anchors[n - 2].0).max(1e-6);
            (anchors[n - 1].1 - anchors[n - 2].1) / dx
        } else {
            let dx = (anchors[i + 1].0 - anchors[i - 1].0).max(1e-6);
            (anchors[i + 1].1 - anchors[i - 1].1) / dx
        };
        slopes[i] = s.clamp(-4.0, 4.0);
    }
    let mut out = Vec::with_capacity(3 * (n - 1) + 1);
    for i in 0..n - 1 {
        let (x0, y0) = anchors[i];
        let (x1, y1) = anchors[i + 1];
        let dx = (x1 - x0).max(1e-6);
        let third = dx / 3.0;
        let out_y = (y0 + slopes[i] * third).clamp(y_min, y_max);
        let in_y = (y1 - slopes[i + 1] * third).clamp(y_min, y_max);
        out.push((x0, y0));
        out.push((x0 + third, out_y));
        out.push((x1 - third, in_y));
    }
    out.push(anchors[n - 1]);
    out
}

/// Extract anchor points from a Resolve cubic Bezier triplet sequence (`3*k + 1` points).
/// Falls back to returning all points verbatim if the sequence is not a `3*k + 1` spline.
fn extract_cubic_bezier_anchors(pts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    if pts.len() >= 4 && (pts.len() - 1).is_multiple_of(3) {
        pts.iter().step_by(3).copied().collect()
    } else {
        pts.to_vec()
    }
}

fn encode_drx_point_list(pts: &[(f64, f64)], prepend_sentinel: bool) -> Vec<u8> {
    let mut curve_fields = Vec::with_capacity(pts.len() + usize::from(prepend_sentinel));
    if prepend_sentinel {
        let sentinel = encode_protobuf(&[
            ProtoField::f32_le(1, -1024.0),
            ProtoField::f32_le(2, -1024.0),
        ]);
        curve_fields.push(ProtoField::bytes(1, sentinel));
    }
    for &(px, py) in pts {
        let x = px as f32;
        let y = py as f32;
        let mut pfields = Vec::with_capacity(2);
        if x.abs() > 1e-6 {
            pfields.push(ProtoField::f32_le(1, x));
        }
        if y.abs() > 1e-6 {
            pfields.push(ProtoField::f32_le(2, y));
        }
        curve_fields.push(ProtoField::bytes(1, encode_protobuf(&pfields)));
    }
    encode_protobuf(&[ProtoField::bytes(8, encode_protobuf(&curve_fields))])
}

fn decode_drx_point_list(val_msg: &[u8]) -> Vec<(f64, f64)> {
    let Ok(vfields) = decode_protobuf(val_msg) else {
        return Vec::new();
    };
    let Some(f8) = vfields.iter().find_map(|f| match (f.number, &f.value) {
        (8, ProtoValue::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    }) else {
        return Vec::new();
    };
    let Ok(cfields) = decode_protobuf(f8) else {
        return Vec::new();
    };
    let mut pts = Vec::new();
    for cf in cfields {
        if cf.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(pb) = cf.value else {
            continue;
        };
        if pb.is_empty() {
            pts.push((0.0, 0.0));
            continue;
        }
        let Ok(pfields) = decode_protobuf(&pb) else {
            continue;
        };
        let mut x = 0.0_f64;
        let mut y = 0.0_f64;
        for pf in pfields {
            if let ProtoValue::Fixed32(arr) = pf.value {
                let v = f32::from_le_bytes(arr) as f64;
                if pf.number == 1 {
                    x = v;
                } else if pf.number == 2 {
                    y = v;
                }
            }
        }
        if x < -500.0 && y < -500.0 {
            continue;
        }
        if x.is_finite() && y.is_finite() {
            pts.push((x, y));
        }
    }
    pts
}

fn encode_drx_curve_val(points: &[ColorCurvePoint]) -> Vec<u8> {
    // Resolve 21.2 Custom RGB/Luma curve points live in 0..1023 as a cubic Bezier spline
    // (`3*(N-1) + 1` points) preceded by a (-1024, -1024) sentinel.
    let mut anchors: Vec<(f64, f64)> = points
        .iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .map(|p| (p.x.clamp(0.0, 1.0), p.y.clamp(0.0, 1.0)))
        .collect();
    anchors.sort_by(|a, b| a.0.total_cmp(&b.0));
    anchors.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4);
    if anchors.first().is_none_or(|p| p.0 > 1e-3) {
        anchors.insert(0, (0.0, 0.0));
    }
    if anchors.last().is_none_or(|p| p.0 < 1.0 - 1e-3) {
        anchors.push((1.0, 1.0));
    }
    let bez = anchors_to_cubic_bezier(&anchors, 0.0, 1.0);
    let scaled: Vec<(f64, f64)> = bez
        .into_iter()
        .map(|(x, y)| (x * 1023.0, y * 1023.0))
        .collect();
    encode_drx_point_list(&scaled, true)
}

fn decode_drx_curve_val(val_msg: &[u8]) -> Vec<ColorCurvePoint> {
    let raw = decode_drx_point_list(val_msg);
    let anchors = extract_cubic_bezier_anchors(&raw);
    anchors
        .into_iter()
        .map(|(x, y)| ColorCurvePoint {
            x: (x / 1023.0).clamp(0.0, 1.0),
            y: (y / 1023.0).clamp(0.0, 1.0),
        })
        .collect()
}

/// Encode canonical `HueSatCurves` points (`x ∈ [0..1]`, `y ∈ [-1..1]` signed delta from `0.0`)
/// into Resolve's `0x8600_0400..0404` cubic Bezier spline (`y ∈ [0..1]`, neutral `0.5`).
/// When `cyclic == true` (`Hue vs Hue/Sat/Lum`), wraps 2 anchors before `0.0` (`x - 1.0`)
/// and 2 anchors after `1.0` (`x + 1.0`) matching Resolve 21.2's native cyclic spline format.
fn encode_drx_hue_sat_curve_val(points: &[ColorCurvePoint], cyclic: bool) -> Vec<u8> {
    let mut base: Vec<(f64, f64)> = points
        .iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .map(|p| {
            let x = if cyclic {
                p.x.rem_euclid(1.0)
            } else {
                p.x.clamp(0.0, 1.0)
            };
            let y = (0.5 + p.y.clamp(-1.0, 1.0) * 0.5).clamp(0.0, 1.0);
            (x, y)
        })
        .collect();
    base.sort_by(|a, b| a.0.total_cmp(&b.0));
    base.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4);

    let anchors = if cyclic {
        if base.len() == 1 {
            let x0 = base[0].0;
            let opposite = (x0 + 0.5).rem_euclid(1.0);
            base.push((opposite, 0.5));
            base.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let n = base.len();
        let mut wrapped = Vec::with_capacity(n + 4);
        if n >= 2 {
            wrapped.push((base[n - 2].0 - 1.0, base[n - 2].1));
            wrapped.push((base[n - 1].0 - 1.0, base[n - 1].1));
            wrapped.extend_from_slice(&base);
            wrapped.push((base[0].0 + 1.0, base[0].1));
            wrapped.push((base[1].0 + 1.0, base[1].1));
        } else {
            wrapped = base;
        }
        wrapped
    } else {
        if base.first().is_none_or(|p| p.0 > 1e-3) {
            base.insert(0, (0.0, 0.5));
        }
        if base.last().is_none_or(|p| p.0 < 1.0 - 1e-3) {
            base.push((1.0, 0.5));
        }
        base
    };

    let bez = anchors_to_cubic_bezier(&anchors, 0.0, 1.0);
    encode_drx_point_list(&bez, false)
}

/// Decode Resolve's `0x8600_0400..0404` cubic Bezier spline into canonical `HueSatCurves`
/// points (`x ∈ [0..1]`, `y ∈ [-1..1]` signed delta from neutral `0.0`).
fn decode_drx_hue_sat_curve_val(val_msg: &[u8], cyclic: bool) -> Vec<ColorCurvePoint> {
    let raw = decode_drx_point_list(val_msg);
    let anchors = extract_cubic_bezier_anchors(&raw);
    let pts: Vec<ColorCurvePoint> = anchors
        .into_iter()
        .filter(|&(x, _)| if cyclic { (0.0..1.0).contains(&x) } else { (-1e-4..=1.0 + 1e-4).contains(&x) })
        .map(|(x, y)| ColorCurvePoint {
            x: x.clamp(0.0, 1.0),
            y: ((y.clamp(0.0, 1.0) - 0.5) * 2.0).clamp(-1.0, 1.0),
        })
        .collect();
    if pts.iter().all(|p| p.y.abs() < 1e-4) {
        Vec::new()
    } else {
        pts
    }
}

fn encode_drx_hdr_zones_val(zones: &[HdrZoneData]) -> Vec<u8> {
    let mut zfields = Vec::with_capacity(zones.len());
    for z in zones {
        let mut fields = vec![ProtoField::bytes(1, z.name.as_bytes().to_vec())];
        if z.exposure.is_finite() && z.exposure.abs() > 1e-6 {
            fields.push(ProtoField::f32_le(2, z.exposure as f32));
        }
        if let Some(temp) = z.temp.filter(|v| v.is_finite()) {
            fields.push(ProtoField::f32_le(5, temp as f32));
        }
        if let Some(tint) = z.tint.filter(|v| v.is_finite()) {
            fields.push(ProtoField::f32_le(6, tint as f32));
        }
        if let Some(sat) = z.saturation.filter(|v| v.is_finite()) {
            fields.push(ProtoField::f32_le(7, sat as f32));
        }
        zfields.push(ProtoField::bytes(1, encode_protobuf(&fields)));
    }
    encode_protobuf(&[ProtoField::bytes(16, encode_protobuf(&zfields))])
}

fn decode_drx_hdr_zones_val(val_msg: &[u8]) -> Vec<HdrZoneData> {
    let Ok(vfields) = decode_protobuf(val_msg) else {
        return Vec::new();
    };
    let Some(f16) = vfields.iter().find_map(|f| match (f.number, &f.value) {
        (16, ProtoValue::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    }) else {
        return Vec::new();
    };
    let Ok(zlist) = decode_protobuf(f16) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for zf in zlist {
        if zf.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(zb) = zf.value else {
            continue;
        };
        let Ok(fields) = decode_protobuf(&zb) else {
            continue;
        };
        let mut zone = HdrZoneData::default();
        for f in fields {
            match (f.number, f.value) {
                (1, ProtoValue::Bytes(b)) => {
                    zone.name = String::from_utf8_lossy(&b).into_owned();
                }
                (2, ProtoValue::Fixed32(arr)) => {
                    let v = f32::from_le_bytes(arr) as f64;
                    if v.is_finite() {
                        zone.exposure = v;
                    }
                }
                (5, ProtoValue::Fixed32(arr)) => {
                    let v = f32::from_le_bytes(arr) as f64;
                    if v.is_finite() {
                        zone.temp = Some(v);
                    }
                }
                (6, ProtoValue::Fixed32(arr)) => {
                    let v = f32::from_le_bytes(arr) as f64;
                    if v.is_finite() {
                        zone.tint = Some(v);
                    }
                }
                (7, ProtoValue::Fixed32(arr)) => {
                    let v = f32::from_le_bytes(arr) as f64;
                    if v.is_finite() {
                        zone.saturation = Some(v);
                    }
                }
                _ => {}
            }
        }
        if !zone.name.is_empty()
            || zone.exposure.abs() > 1e-6
            || zone.temp.is_some()
            || zone.tint.is_some()
            || zone.saturation.is_some()
        {
            out.push(zone);
        }
    }
    out
}

fn encode_drx_color_slices_val(slices: &[ColorSliceEntry]) -> Vec<u8> {
    let mut sfields = Vec::with_capacity(slices.len());
    for s in slices {
        let mut fields = vec![ProtoField::varint(1, 1)];
        if s.density.abs() > 1e-6 {
            fields.push(ProtoField::f32_le(2, s.density as f32));
        }
        if s.saturation.abs() > 1e-6 {
            fields.push(ProtoField::f32_le(3, s.saturation as f32));
        }
        if s.hue.abs() > 1e-6 {
            fields.push(ProtoField::f32_le(4, s.hue as f32));
        }
        sfields.push(ProtoField::bytes(1, encode_protobuf(&fields)));
    }
    encode_protobuf(&[ProtoField::bytes(24, encode_protobuf(&sfields))])
}

fn decode_drx_color_slices_val(val_msg: &[u8]) -> Vec<ColorSliceEntry> {
    let Ok(vfields) = decode_protobuf(val_msg) else {
        return Vec::new();
    };
    let Some(f24) = vfields.iter().find_map(|f| match (f.number, &f.value) {
        (24, ProtoValue::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    }) else {
        return Vec::new();
    };
    let Ok(slist) = decode_protobuf(f24) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for sf in slist {
        if sf.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(sb) = sf.value else {
            continue;
        };
        let Ok(fields) = decode_protobuf(&sb) else {
            continue;
        };
        let mut entry = ColorSliceEntry::default();
        for f in fields {
            if let ProtoValue::Fixed32(arr) = f.value {
                let v = f32::from_le_bytes(arr) as f64;
                if !v.is_finite() {
                    continue;
                }
                match f.number {
                    2 => entry.density = v,
                    3 => entry.saturation = v,
                    4 => entry.hue = v,
                    _ => {}
                }
            }
        }
        out.push(entry);
    }
    out
}

/// Pure-hue RGB triplet in `[0.0, 1.0]^3` for standard HSL hue angle (`0°=R, 120°=G, 240°=B`).
fn hsl_pure_hue_rgb(hue_deg: f64) -> (f64, f64, f64) {
    if !hue_deg.is_finite() {
        return (1.0, 0.0, 0.0);
    }
    let h = hue_deg.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    match h.floor() as i32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    }
}

/// Convert a Premiere Lumetri `ColorWheel` `(hue_deg, luma, saturation)` into a zero-centered
/// Resolve Primary wheel `(dR, dG, dB, dY)` where `LUMA_R*dR + LUMA_G*dG + LUMA_B*dB == dY`.
pub fn wheel_hsl_to_yrgb_delta(
    wheel: ColorWheel,
    chroma_scale: f64,
    luma_scale: f64,
) -> (f64, f64, f64, f64) {
    let safe_luma = if wheel.luma.is_finite() {
        wheel.luma.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let dy = if luma_scale.is_finite() {
        (safe_luma - 0.5) * luma_scale
    } else {
        0.0
    };
    let sat = if wheel.saturation.is_finite() {
        wheel.saturation.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if sat < 1e-9 || !chroma_scale.is_finite() {
        return (dy, dy, dy, dy);
    }
    let (r0, g0, b0) = hsl_pure_hue_rgb(wheel.hue_deg);
    let y0 = LUMA_R * r0 + LUMA_G * g0 + LUMA_B * b0;
    let scale = sat * chroma_scale;
    (
        dy + (r0 - y0) * scale,
        dy + (g0 - y0) * scale,
        dy + (b0 - y0) * scale,
        dy,
    )
}

/// Exact inverse of `wheel_hsl_to_yrgb_delta`: recover Premiere `ColorWheel` from Resolve
/// zero-centered `(dR, dG, dB, dY)`.
pub fn yrgb_delta_to_wheel(
    dr: f64,
    dg: f64,
    db: f64,
    dy: f64,
    chroma_scale: f64,
    luma_scale: f64,
) -> ColorWheel {
    if !dr.is_finite() || !dg.is_finite() || !db.is_finite() || !dy.is_finite() {
        return ColorWheel::default();
    }
    let luma = if luma_scale.is_finite() && luma_scale.abs() > 1e-9 {
        (0.5 + dy / luma_scale).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let cr = dr - dy;
    let cg = dg - dy;
    let cb = db - dy;
    let cmax = cr.max(cg).max(cb);
    let cmin = cr.min(cg).min(cb);
    let delta = cmax - cmin;
    if delta < 1e-6 || !chroma_scale.is_finite() || chroma_scale.abs() <= 1e-9 {
        return ColorWheel {
            hue_deg: 0.0,
            luma,
            saturation: 0.0,
        };
    }
    let hue_deg = if (cmax - cr).abs() < 1e-9 {
        60.0 * (((cg - cb) / delta).rem_euclid(6.0))
    } else if (cmax - cg).abs() < 1e-9 {
        60.0 * (((cb - cr) / delta) + 2.0)
    } else {
        60.0 * (((cr - cg) / delta) + 4.0)
    };
    ColorWheel {
        hue_deg: if hue_deg.is_finite() {
            hue_deg.rem_euclid(360.0)
        } else {
            0.0
        },
        luma,
        saturation: (delta / chroma_scale).clamp(0.0, 1.0),
    }
}

fn primary_corrector(lumetri: &LumetriData) -> Vec<u8> {
    // Store in BTreeMap so parameters are emitted in canonical ascending Resolve param_id order.
    let mut params: BTreeMap<u64, Vec<u8>> = BTreeMap::new();

    // 0. Primary Hue (`0x0600_0004`: deg / 180.0, neutral 0.0)
    if let Some(hue) = lumetri.hue
        && hue.is_finite()
        && hue.abs() > 1e-4
    {
        params.insert(DRX_HUE_ID, f32_val_msg((hue / 180.0).clamp(-1.0, 1.0) as f32));
    }

    // 1. Saturation (Premiere 0..200 neutral 100 -> Resolve UI 0..100 neutral 50 -> DRX 0.0..2.0 neutral 1.0)
    if let Some(sat) = lumetri.saturation
        && sat.is_finite()
        && (0.0..=200.0).contains(&sat)
        && (sat - 100.0).abs() > 1e-6
    {
        params.insert(DRX_SATURATION_ID, f32_val_msg((sat / 100.0) as f32));
    }

    // 2. Lift wheel = Shadows Color Wheel + Basic Correction Blacks (DRX = ui * 2.0, neutral 0.0)
    let mut lift = [0.0f64; 4]; // R, G, B, Y in Resolve UI units
    let mut has_lift = false;
    if let Some(w) = lumetri.shadows_wheel.filter(|w| !w.is_neutral()) {
        let (dr, dg, db, dy) = wheel_hsl_to_yrgb_delta(w, LIFT_CHROMA_SCALE, LIFT_LUMA_SCALE);
        lift[0] += dr;
        lift[1] += dg;
        lift[2] += db;
        lift[3] += dy;
        has_lift = true;
    }
    if let Some(blacks) = lumetri.blacks
        && blacks.is_finite()
        && (-100.0..=100.0).contains(&blacks)
        && blacks.abs() > 1e-6
    {
        let d = (blacks / 100.0) * BLACKS_TO_LIFT_SCALE;
        for ch in &mut lift {
            *ch += d;
        }
        has_lift = true;
    }
    if has_lift && lift.iter().any(|v| v.abs() > 1e-6) {
        params.insert(DRX_LIFT_R_ID, f32_val_msg((lift[0] * 2.0) as f32));
        params.insert(DRX_LIFT_G_ID, f32_val_msg((lift[1] * 2.0) as f32));
        params.insert(DRX_LIFT_B_ID, f32_val_msg((lift[2] * 2.0) as f32));
        params.insert(DRX_LIFT_Y_ID, f32_val_msg((lift[3] * 2.0) as f32));
    }

    // 3. Gain wheel = Highlights Color Wheel * Exposure (2^stops) * Whites (DRX = ui * 1.0, neutral 1.0)
    let mut gain = [1.0f64; 4]; // R, G, B, Y in Resolve UI units
    let mut has_gain = false;
    if let Some(w) = lumetri.highlights_wheel.filter(|w| !w.is_neutral()) {
        let (dr, dg, db, dy) = wheel_hsl_to_yrgb_delta(w, GAIN_CHROMA_SCALE, GAIN_LUMA_SCALE);
        gain[0] += dr;
        gain[1] += dg;
        gain[2] += db;
        gain[3] += dy;
        has_gain = true;
    }
    if let Some(exp) = lumetri.exposure
        && exp.is_finite()
        && (-5.0..=5.0).contains(&exp)
        && exp.abs() > 1e-6
    {
        let mult = 2.0_f64.powf(exp / EXPOSURE_GAMMA);
        for ch in &mut gain {
            *ch *= mult;
        }
        has_gain = true;
    }
    if let Some(whites) = lumetri.whites
        && whites.is_finite()
        && (-100.0..=100.0).contains(&whites)
        && whites.abs() > 1e-6
    {
        let mult = (1.0 + (whites / 100.0) * WHITES_TO_GAIN_SCALE).max(0.05);
        for ch in &mut gain {
            *ch *= mult;
        }
        has_gain = true;
    }
    if has_gain && gain.iter().any(|v| (v - 1.0).abs() > 1e-6) {
        params.insert(DRX_GAIN_R_ID, f32_val_msg(gain[0].clamp(0.01, 16.0) as f32));
        params.insert(DRX_GAIN_G_ID, f32_val_msg(gain[1].clamp(0.01, 16.0) as f32));
        params.insert(DRX_GAIN_B_ID, f32_val_msg(gain[2].clamp(0.01, 16.0) as f32));
        params.insert(DRX_GAIN_Y_ID, f32_val_msg(gain[3].clamp(0.01, 16.0) as f32));
    }

    // 4. Gamma wheel = Midtones Color Wheel (DRX = ui * 4.0, neutral 0.0)
    if let Some(w) = lumetri.midtones_wheel.filter(|w| !w.is_neutral()) {
        let (dr, dg, db, dy) = wheel_hsl_to_yrgb_delta(w, GAMMA_CHROMA_SCALE, GAMMA_LUMA_SCALE);
        if [dr, dg, db, dy].iter().any(|v| v.abs() > 1e-6) {
            params.insert(DRX_GAMMA_R_ID, f32_val_msg((dr * 4.0) as f32));
            params.insert(DRX_GAMMA_G_ID, f32_val_msg((dg * 4.0) as f32));
            params.insert(DRX_GAMMA_B_ID, f32_val_msg((db * 4.0) as f32));
            params.insert(DRX_GAMMA_Y_ID, f32_val_msg((dy * 4.0) as f32));
        }
    }

    // 5. Offset RGB (preserved for Resolve round-trips, DRX = (ui - 25.0) / 25.0)
    if let Some([or, og, ob]) = lumetri.offset_rgb
        && [or, og, ob].iter().all(|v| v.is_finite())
        && [or, og, ob].iter().any(|v| v.abs() > 1e-6)
    {
        params.insert(DRX_OFFSET_R_ID, f32_val_msg(or.clamp(-4.0, 4.0) as f32));
        params.insert(DRX_OFFSET_G_ID, f32_val_msg(og.clamp(-4.0, 4.0) as f32));
        params.insert(DRX_OFFSET_B_ID, f32_val_msg(ob.clamp(-4.0, 4.0) as f32));
    }

    // 5b. Color Page Blur / Sharpen radius deltas (`0x8600_0052..0054` + enable `0x8600_0136 = 2`)
    if let Some([br, bg, bb]) = lumetri.blur_radius_rgb
        && [br, bg, bb].iter().all(|v| v.is_finite())
        && [br, bg, bb].iter().any(|v| v.abs() > 1e-6)
    {
        params.insert(DRX_BLUR_R_ID, f32_val_msg(br.clamp(-0.5, 5.0) as f32));
        params.insert(DRX_BLUR_G_ID, f32_val_msg(bg.clamp(-0.5, 5.0) as f32));
        params.insert(DRX_BLUR_B_ID, f32_val_msg(bb.clamp(-0.5, 5.0) as f32));
        params.insert(DRX_BLUR_EN_ID, varint_val_msg(2));
    }

    // 6. Contrast (Premiere -100..100 -> Resolve 0.5..1.5 neutral 1.0)
    if let Some(con) = lumetri.contrast
        && con.is_finite()
        && (-100.0..=100.0).contains(&con)
        && con.abs() > 1e-6
    {
        params.insert(
            DRX_CONTRAST_ID,
            f32_val_msg((1.0 + con * CONTRAST_PREMIERE_TO_RESOLVE).clamp(0.0, 2.0) as f32),
        );
    }

    // 7. Primary adjustment bars: Highlights, Shadows, Color Boost (Vibrance), Mid/Detail (Sharpen), Temp, Tint
    if let Some(hi) = lumetri.highlights
        && hi.is_finite()
        && hi.abs() > 1e-6
    {
        params.insert(
            DRX_HIGHLIGHTS_ID,
            f32_val_msg((hi * SHADOWS_HIGHLIGHTS_SCALE).clamp(-100.0, 100.0) as f32),
        );
    }
    if let Some(sh) = lumetri.shadows
        && sh.is_finite()
        && sh.abs() > 1e-6
    {
        params.insert(
            DRX_SHADOWS_ID,
            f32_val_msg((sh * SHADOWS_HIGHLIGHTS_SCALE).clamp(-100.0, 100.0) as f32),
        );
    }
    if let Some(vib) = lumetri.vibrance
        && vib.is_finite()
        && vib.abs() > 1e-6
    {
        params.insert(DRX_COLOR_BOOST_ID, f32_val_msg(vib.clamp(-100.0, 100.0) as f32));
    }
    if let Some(sharp) = lumetri.sharpen
        && sharp.is_finite()
        && sharp.abs() > 1e-6
    {
        params.insert(DRX_MID_DETAIL_ID, f32_val_msg(sharp.clamp(-100.0, 100.0) as f32));
    }
    if let Some(temp) = lumetri.temperature
        && temp.is_finite()
        && temp.abs() > 1e-6
    {
        params.insert(
            DRX_TEMP_ID,
            f32_val_msg((temp * TEMP_PREMIERE_TO_RESOLVE).clamp(-4000.0, 4000.0) as f32),
        );
    }
    if let Some(tint) = lumetri.tint
        && tint.is_finite()
        && tint.abs() > 1e-6
    {
        params.insert(DRX_TINT_ID, f32_val_msg(tint.clamp(-100.0, 100.0) as f32));
    }

    // 8. Custom RGB/Luma Curves (`0x8600_0506..0509` + enable flags `0x8600_00BB/BD/BE/BF = 4`)
    if let Some(ref curves) = lumetri.curves
        && !curves.is_empty()
    {
        let emit_curve = |params: &mut BTreeMap<u64, Vec<u8>>,
                          en_id: u64,
                          curve_id: u64,
                          pts: &[ColorCurvePoint]| {
            if !pts.is_empty() {
                params.insert(en_id, varint_val_msg(4));
                params.insert(curve_id, encode_drx_curve_val(pts));
            }
        };
        emit_curve(&mut params, DRX_CURVE_R_EN_ID, DRX_CURVE_R_ID, &curves.red);
        emit_curve(&mut params, DRX_CURVE_G_EN_ID, DRX_CURVE_G_ID, &curves.green);
        emit_curve(&mut params, DRX_CURVE_B_EN_ID, DRX_CURVE_B_ID, &curves.blue);
        emit_curve(&mut params, DRX_CURVE_Y_EN_ID, DRX_CURVE_Y_ID, &curves.luma);
    }

    // 8b. Hue / Saturation / Luma Secondary Curves (`0x8600_00CF = 2` + `0x8600_0400..0404`)
    if let Some(ref hsl) = lumetri.hue_sat_curves
        && !hsl.is_empty()
    {
        let emit_hsl = |params: &mut BTreeMap<u64, Vec<u8>>,
                        flag_id: u64,
                        curve_id: u64,
                        pts: &[ColorCurvePoint],
                        cyclic: bool|
         -> bool {
            if !pts.is_empty() {
                params.insert(flag_id, varint_val_msg(2));
                params.insert(curve_id, encode_drx_hue_sat_curve_val(pts, cyclic));
                true
            } else {
                false
            }
        };
        let mut any_hsl = false;
        any_hsl |= emit_hsl(
            &mut params,
            DRX_HUE_VS_HUE_FLAG_ID,
            DRX_HUE_VS_HUE_ID,
            &hsl.hue_vs_hue,
            true,
        );
        any_hsl |= emit_hsl(
            &mut params,
            DRX_HUE_VS_SAT_FLAG_ID,
            DRX_HUE_VS_SAT_ID,
            &hsl.hue_vs_sat,
            true,
        );
        if emit_hsl(
            &mut params,
            DRX_HUE_VS_LUM_FLAG_ID,
            DRX_HUE_VS_LUM_ID,
            &hsl.hue_vs_luma,
            true,
        ) {
            params.insert(DRX_HUE_VS_LUM_EN2_ID, varint_val_msg(2));
            any_hsl = true;
        }
        any_hsl |= emit_hsl(
            &mut params,
            DRX_LUM_VS_SAT_FLAG_ID,
            DRX_LUM_VS_SAT_ID,
            &hsl.luma_vs_sat,
            false,
        );
        any_hsl |= emit_hsl(
            &mut params,
            DRX_SAT_VS_SAT_FLAG_ID,
            DRX_SAT_VS_SAT_ID,
            &hsl.sat_vs_sat,
            false,
        );
        if !hsl.sat_vs_luma.is_empty() {
            params.insert(DRX_SAT_VS_LUM_FLAG_ID, varint_val_msg(4));
            params.insert(
                DRX_SAT_VS_LUM_ID,
                encode_drx_hue_sat_curve_val(&hsl.sat_vs_luma, false),
            );
            any_hsl = true;
        }
        if any_hsl {
            params.insert(DRX_HUE_CURVES_EN_ID, varint_val_msg(2));
        }
    }

    // 9. HDR Color Wheels (`0x8600_0301..0303`, `0x8600_0305`, `0x8600_0309 = 4`)
    if let Some(ref hdr) = lumetri.hdr_grade
        && !hdr.is_empty()
    {
        if let Some(c) = hdr.contrast.filter(|v| v.is_finite()) {
            params.insert(DRX_HDR_CONTRAST_ID, f32_val_msg(c as f32));
        }
        if let Some(p) = hdr.pivot.filter(|v| v.is_finite()) {
            params.insert(DRX_HDR_PIVOT_ID, f32_val_msg(p as f32));
        }
        if let Some(s) = hdr.saturation.filter(|v| v.is_finite()) {
            params.insert(DRX_HDR_SAT_ID, f32_val_msg(s as f32));
        }
        if !hdr.zones.is_empty() {
            params.insert(DRX_HDR_ZONES_ID, encode_drx_hdr_zones_val(&hdr.zones));
        }
        params.insert(DRX_HDR_EN_ID, varint_val_msg(4));
    }

    // 10. ColorSlice (`0x8600_0600..0605`, `0x8600_0606`, `0x8600_0607`)
    if let Some(ref cs) = lumetri.color_slice
        && !cs.is_empty()
    {
        for (i, &g) in cs.globals.iter().take(6).enumerate() {
            if g.is_finite() {
                params.insert(DRX_CSLICE_G0_ID + i as u64, f32_val_msg(g as f32));
            }
        }
        if !cs.slices.is_empty() {
            params.insert(DRX_CSLICE_SLICES_ID, encode_drx_color_slices_val(&cs.slices));
        }
        if !cs.tail_bytes.is_empty() {
            params.insert(
                DRX_CSLICE_TAIL_ID,
                encode_protobuf(&[ProtoField::bytes(
                    12,
                    encode_protobuf(&[ProtoField::bytes(1, cs.tail_bytes.clone())]),
                )]),
            );
        }
    }

    if params.is_empty() {
        return Vec::new();
    }

    let mut container_fields = Vec::with_capacity(1 + params.len());
    container_fields.push(ProtoField::varint(1, 1));
    for (pid, val_msg) in params {
        container_fields.push(grade_parameter_raw(pid, val_msg));
    }
    let param_container = encode_protobuf(&container_fields);
    let corr_params = encode_protobuf(&[ProtoField::bytes(2, param_container)]);
    let corrector = encode_protobuf(&[
        ProtoField::varint(1, 1),
        ProtoField::varint(3, 1),
        ProtoField::bytes(6, corr_params),
    ]);
    encode_protobuf(&[ProtoField::bytes(1, corrector)])
}

#[allow(clippy::too_many_arguments)]
fn drx_node(
    node_id: u64,
    index: u64,
    total_nodes: usize,
    lumetri: &LumetriData,
    clip_in_frame: i64,
    clip_fps: f64,
    frame_w: f64,
    frame_h: f64,
    ts: u64,
) -> ProtoField {
    let label = if lumetri.display_name.is_empty() {
        format!("Lumetri {index}")
    } else if total_nodes > 1 && lumetri.display_name.eq_ignore_ascii_case("Lumetri Color") {
        format!("Lumetri Color {index}")
    } else {
        lumetri.display_name.clone()
    };
    let mut fields = vec![
        ProtoField::varint(1, node_id),
        ProtoField::varint(2, index),
        ProtoField::varint(4, 190 + (index - 1) * 270),
        ProtoField::varint(5, 180),
        ProtoField::bytes(6, label.into_bytes()),
        ProtoField::varint(7, 1),
        ProtoField::varint(8, 44),
    ];

    let primary = primary_corrector(lumetri);
    let window_correctors = crate::windows::encode_window_corrector_fields(
        &lumetri.masks,
        clip_in_frame,
        clip_fps,
        frame_w,
        frame_h,
    );
    if !primary.is_empty() || !window_correctors.is_empty() {
        let mut node_settings = Vec::new();
        if !primary.is_empty() {
            // Exact companion construction matching Resolve DRX wire layout:
            let cp_inner = encode_protobuf(&[
                ProtoField::varint(1, 2_284_847_105),
                ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(2, 0)])),
            ]);
            let c_cont =
                encode_protobuf(&[ProtoField::varint(1, 1), ProtoField::bytes(3, cp_inner)]);
            let companion = encode_protobuf(&[ProtoField::bytes(
                1,
                encode_protobuf(&[
                    ProtoField::varint(1, 2),
                    ProtoField::varint(3, 1),
                    ProtoField::bytes(6, encode_protobuf(&[ProtoField::bytes(2, c_cont)])),
                ]),
            )]);
            node_settings.extend_from_slice(&primary);
            node_settings.extend_from_slice(&companion);
        }
        if !window_correctors.is_empty() {
            node_settings.extend_from_slice(&encode_protobuf(&window_correctors));
        }
        node_settings.extend_from_slice(&encode_protobuf(&[ProtoField::bytes(
            2,
            vec![3, 4, 5, 6, 18],
        )]));
        fields.push(ProtoField::bytes(9, node_settings));
    }

    let mut tool_entries = vec![ProtoField::bytes(
        1,
        encode_protobuf(&[
            ProtoField::varint(1, 0xC000_0001),
            ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(2, 2)])),
        ]),
    )];
    if lumetri.hdr_grade.as_ref().is_some_and(|h| !h.is_empty()) {
        tool_entries.push(ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, DRX_TOOL_HDR_WHEELS),
                ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(4, 1)])),
            ]),
        ));
    }
    if lumetri.color_slice.as_ref().is_some_and(|c| !c.is_empty()) {
        tool_entries.push(ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, DRX_TOOL_COLOR_SLICE),
                ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(4, 1)])),
            ]),
        ));
    }
    fields.push(ProtoField::bytes(10, encode_protobuf(&tool_entries)));
    fields.push(ProtoField::varint(12, ts));
    ProtoField::bytes(7, encode_protobuf(&fields))
}

/// Build DaVinci Resolve native DRX grade `Body` bytes (`0x80` + protobuf) from ordered Lumetri effects.
pub fn build_lumetri_grade_body(
    effects: &[LumetriData],
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    build_grade_and_stabilization_body(effects, false, width, height)
}

/// Build DaVinci Resolve native DRX `Body` bytes (`0x80` + protobuf) combining optional
/// Lumetri Color serial nodes (`f1`), OpenFX / Power Window serial nodes, and/or activated
/// Inspector Stabilization (`f3`, corrector `10`).
pub fn build_grade_and_stabilization_body(
    effects: &[LumetriData],
    enable_stabilization: bool,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    build_grade_and_effects_body(effects, &[], enable_stabilization, 0, 25.0, width, height)
}

/// Build DaVinci Resolve native DRX `Body` bytes (`0x80` + protobuf) combining Lumetri Color
/// serial nodes, native OpenFX / Power Window serial nodes, and/or Inspector Stabilization.
#[allow(clippy::too_many_arguments)]
pub fn build_grade_and_effects_body(
    effects: &[LumetriData],
    clip_effects: &[nle_core::EffectInstance],
    enable_stabilization: bool,
    clip_in_frame: i64,
    clip_fps: f64,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    let ofx_effects: Vec<&nle_core::EffectInstance> = clip_effects
        .iter()
        .filter(|e| crate::windows::resolve_native_ofx_target(e).is_some())
        .collect();
    let total_serial_nodes = effects.len() + ofx_effects.len();
    if total_serial_nodes == 0 && !enable_stabilization {
        return None;
    }
    let w = width.max(1) as u64;
    let h = height.max(1) as u64;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_760_000_000);

    let res = ProtoField::bytes(
        3,
        encode_protobuf(&[
            ProtoField::varint(1, w),
            ProtoField::varint(2, h),
            ProtoField::f32_le(3, 1.0),
            ProtoField::varint(4, w),
            ProtoField::varint(5, h),
            ProtoField::f32_le(6, 1.0),
            ProtoField::varint(7, w),
            ProtoField::varint(8, h),
            ProtoField::varint(9, 0xFFFF_FFFF),
        ]),
    );

    let f1_bytes = if total_serial_nodes == 0 {
        // Minimal grade graph header matching Resolve 21.2 when only Inspector Stabilization is active
        encode_protobuf(&[ProtoField::varint(2, 1), res, ProtoField::varint(12, ts)])
    } else {
        // Reserve marker IDs to avoid collisions
        let mut ids: Vec<u64> = Vec::with_capacity(total_serial_nodes);
        let mut candidate = 2u64;
        while ids.len() < total_serial_nodes {
            if !matches!(candidate, 8 | 17 | 24) {
                ids.push(candidate);
            }
            candidate += 1;
        }

        let mut fields = vec![
            ProtoField::varint(1, *ids.last().unwrap()),
            ProtoField::varint(2, 1),
            res,
        ];
        for (idx, (&nid, eff)) in ids.iter().zip(effects.iter()).enumerate() {
            fields.push(drx_node(
                nid,
                (idx + 1) as u64,
                effects.len(),
                eff,
                clip_in_frame,
                clip_fps,
                w as f64,
                h as f64,
                ts,
            ));
        }
        for (j, fx) in ofx_effects.iter().enumerate() {
            let idx = effects.len() + j;
            let nid = ids[idx];
            if let Some(node_field) = crate::windows::build_ofx_and_window_drx_node(
                nid,
                (idx + 1) as u64,
                fx,
                clip_in_frame,
                clip_fps,
                width,
                height,
                ts,
            ) {
                fields.push(node_field);
            }
        }
        for i in 0..ids.len().saturating_sub(1) {
            let edge_body = encode_protobuf(&[
                ProtoField::varint(1, ids[i]),
                ProtoField::varint(3, ids[i + 1]),
                ProtoField::varint(5, 64),
                ProtoField::varint(6, 64),
                ProtoField::varint(7, (3 + i) as u64),
            ]);
            fields.push(ProtoField::bytes(8, edge_body));
        }

        let first_id = ids[0];
        let last_id = *ids.last().unwrap();
        let input_id = first_id + 6;
        let input_inner = encode_protobuf(&[
            ProtoField::varint(1, first_id + 22),
            ProtoField::varint(2, 64),
            ProtoField::varint(3, input_id),
            ProtoField::varint(4, first_id),
        ]);
        fields.push(ProtoField::bytes(
            9,
            encode_protobuf(&[
                ProtoField::varint(1, input_id),
                ProtoField::varint(2, 80),
                ProtoField::bytes(3, input_inner),
            ]),
        ));

        let output_id = last_id + 7;
        let output_inner = encode_protobuf(&[
            ProtoField::varint(1, last_id + 23),
            ProtoField::varint(2, 64),
            ProtoField::varint(3, output_id),
            ProtoField::varint(4, last_id),
        ]);
        fields.push(ProtoField::bytes(
            10,
            encode_protobuf(&[
                ProtoField::varint(1, output_id),
                ProtoField::varint(2, 64),
                ProtoField::bytes(3, output_inner),
            ]),
        ));

        fields.push(ProtoField::varint(11, 1));
        fields.push(ProtoField::varint(12, ts));
        encode_protobuf(&fields)
    };

    let stab_settings = if enable_stabilization {
        // Resolve 21.2 Inspector Stabilization (Corrector 10): Perspective mode enabled, ready for Stabilize analysis.
        let mode_param = encode_protobuf(&[
            ProtoField::varint(1, DRX_STAB_MODE_PARAM_ID),
            ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(2, 8)])),
        ]);
        let opts_param = encode_protobuf(&[
            ProtoField::varint(1, DRX_STAB_OPTS_PARAM_ID),
            ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(4, 0)])),
        ]);
        let param_container = encode_protobuf(&[
            ProtoField::varint(1, 1),
            ProtoField::bytes(3, mode_param),
            ProtoField::bytes(3, opts_param),
        ]);
        let corr_params = encode_protobuf(&[ProtoField::bytes(2, param_container)]);
        let corrector = encode_protobuf(&[
            ProtoField::varint(1, DRX_STAB_CORRECTOR_ID),
            ProtoField::varint(3, 1),
            ProtoField::bytes(6, corr_params),
        ]);
        encode_protobuf(&[
            ProtoField::bytes(1, corrector),
            ProtoField::bytes(2, vec![0x06]),
        ])
    } else {
        Vec::new()
    };

    let root_meta = encode_protobuf(&[
        ProtoField::varint(1, 0xC000_0001),
        ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(2, 2)])),
    ]);
    let root_pos = encode_protobuf(&[
        ProtoField::varint(4, 190),
        ProtoField::varint(5, 180),
        ProtoField::varint(7, 1),
        ProtoField::varint(8, 84),
        ProtoField::bytes(9, stab_settings),
        ProtoField::bytes(10, encode_protobuf(&[ProtoField::bytes(1, root_meta)])),
        ProtoField::varint(12, ts),
    ]);

    let mut top = vec![ProtoField::bytes(1, f1_bytes)];
    if enable_stabilization {
        top.push(ProtoField::varint(2, 1));
    }
    top.push(ProtoField::bytes(3, root_pos));
    let proto = encode_protobuf(&top);

    let mut body = Vec::with_capacity(1 + proto.len());
    body.push(0x80);
    body.extend_from_slice(&proto);
    Some(body)
}

fn unwrap_drx_body(body_hex: &str) -> Option<Vec<u8>> {
    decode_flag_prefixed_hex(body_hex).ok()
}

/// Decode a Resolve `<pLmVerTable><Body>` hex string (`0x80` raw or `0x81` zstd) once into
/// top-level DRX protobuf fields so multiple extractors can inspect it without re-decoding.
pub fn decode_drx_body_top(body_hex: &str) -> Option<Vec<ProtoField>> {
    let proto_bytes = unwrap_drx_body(body_hex)?;
    decode_protobuf(&proto_bytes).ok()
}

/// Decode Resolve `<pLmVerTable><Body>` (`0x80` raw or `0x81` zstd) Primary Corrector serial nodes
/// into ordered `LumetriData` structs (Primaries – Color Wheels ↔ Lumetri Basic + Color Wheels).
pub fn parse_resolve_grade_nodes(body_hex: &str) -> Vec<LumetriData> {
    let Some(top) = decode_drx_body_top(body_hex) else {
        return Vec::new();
    };
    parse_resolve_grade_nodes_from_top(&top)
}

/// Parse Primary Corrector serial nodes from pre-decoded top-level DRX protobuf fields
/// using default clip timing (`in=0, 25fps, 1920x1080`) for any attached Power Windows.
pub fn parse_resolve_grade_nodes_from_top(top: &[ProtoField]) -> Vec<LumetriData> {
    parse_resolve_grade_nodes_with_context_from_top(top, 0, 25.0, 1920, 1080)
}

/// Parse Primary Corrector serial nodes (including any Power Windows / Magic Mask attached to
/// each color node) from pre-decoded top-level DRX protobuf fields.
pub fn parse_resolve_grade_nodes_with_context_from_top(
    top: &[ProtoField],
    clip_in_frame: i64,
    clip_fps: f64,
    fallback_w: u32,
    fallback_h: u32,
) -> Vec<LumetriData> {
    let Some(f1_bytes) = top.iter().find_map(|f| {
        if f.number == 1
            && let ProtoValue::Bytes(b) = &f.value
        {
            return Some(b.as_slice());
        }
        None
    }) else {
        return Vec::new();
    };
    let Ok(graph_fields) = decode_protobuf(f1_bytes) else {
        return Vec::new();
    };
    let (frame_w, frame_h) =
        crate::windows::extract_drx_frame_dims(&graph_fields, fallback_w, fallback_h);

    let mut raw_nodes: Vec<(u64, LumetriData)> = Vec::new();
    for gf in graph_fields {
        if gf.number != 7 {
            continue;
        }
        let ProtoValue::Bytes(node_bytes) = gf.value else {
            continue;
        };
        if let Some((idx, data)) =
            parse_drx_primary_node(&node_bytes, clip_in_frame, clip_fps, frame_w, frame_h)
        {
            raw_nodes.push((idx, data));
        }
    }

    raw_nodes.sort_by_key(|(idx, _)| *idx);
    raw_nodes
        .into_iter()
        .enumerate()
        .map(|(order, (_, mut d))| {
            d.order = order;
            if d.display_name.is_empty() {
                d.display_name = "Lumetri Color".to_string();
            }
            d
        })
        .collect()
}

/// Returns `true` if a raw DRX serial node (`f7` bytes) contains primary/advanced color grade
/// adjustments (so `windows.rs` knows its Power Windows were already attached to `LumetriData`).
pub(crate) fn drx_node_has_primary_grade(node_bytes: &[u8]) -> bool {
    parse_drx_primary_node(node_bytes, 0, 25.0, 1920.0, 1080.0).is_some()
}

fn parse_drx_primary_node(
    node_bytes: &[u8],
    clip_in_frame: i64,
    clip_fps: f64,
    frame_w: f64,
    frame_h: f64,
) -> Option<(u64, LumetriData)> {
    let node_fields = decode_protobuf(node_bytes).ok()?;
    let mut index = 0u64;
    let mut label = String::new();
    let mut f9_bytes: Option<&[u8]> = None;

    for nf in &node_fields {
        match (nf.number, &nf.value) {
            (2, ProtoValue::Varint(v)) => index = *v,
            (6, ProtoValue::Bytes(b)) => {
                if let Ok(s) = std::str::from_utf8(b) {
                    label = s.trim().to_string();
                }
            }
            (9, ProtoValue::Bytes(b)) => f9_bytes = Some(b.as_slice()),
            _ => {}
        }
    }

    let settings = f9_bytes?;
    let extracted = extract_primary_corrector_params(settings);
    let params = &extracted.scalars;
    let raw_vals = &extracted.raw_vals;
    if params.is_empty() && raw_vals.is_empty() {
        return None;
    }

    let mut data = LumetriData {
        display_name: if label.is_empty() {
            "Lumetri Color".to_string()
        } else {
            label
        },
        ..Default::default()
    };

    if let Some(&hue) = params.get(&DRX_HUE_ID) {
        let deg = (hue * 180.0).clamp(-180.0, 180.0);
        if deg.abs() > 1e-4 {
            data.hue = Some(deg);
        }
    }
    if let Some(&sat) = params.get(&DRX_SATURATION_ID) {
        let pr_sat = (sat * 100.0).clamp(0.0, 200.0);
        if (pr_sat - 100.0).abs() > 1e-4 {
            data.saturation = Some(pr_sat);
        }
    }
    if let Some(&con) = params.get(&DRX_CONTRAST_ID) {
        let pr_con = ((con - 1.0) / CONTRAST_PREMIERE_TO_RESOLVE).clamp(-100.0, 100.0);
        if pr_con.abs() > 1e-4 {
            data.contrast = Some(pr_con);
        }
    }
    if let Some(&temp) = params.get(&DRX_TEMP_ID) {
        let pr_temp = (temp / TEMP_PREMIERE_TO_RESOLVE).clamp(-100.0, 100.0);
        if pr_temp.abs() > 1e-4 {
            data.temperature = Some(pr_temp);
        }
    }
    if let Some(&tint) = params.get(&DRX_TINT_ID) {
        let pr_tint = tint.clamp(-100.0, 100.0);
        if pr_tint.abs() > 1e-4 {
            data.tint = Some(pr_tint);
        }
    }
    if let Some(&hi) = params.get(&DRX_HIGHLIGHTS_ID) {
        let pr_hi = (hi / SHADOWS_HIGHLIGHTS_SCALE).clamp(-100.0, 100.0);
        if pr_hi.abs() > 1e-4 {
            data.highlights = Some(pr_hi);
        }
    }
    if let Some(&sh) = params.get(&DRX_SHADOWS_ID) {
        let pr_sh = (sh / SHADOWS_HIGHLIGHTS_SCALE).clamp(-100.0, 100.0);
        if pr_sh.abs() > 1e-4 {
            data.shadows = Some(pr_sh);
        }
    }
    if let Some(&cb) = params.get(&DRX_COLOR_BOOST_ID) {
        let pr_vib = cb.clamp(-100.0, 100.0);
        if pr_vib.abs() > 1e-4 {
            data.vibrance = Some(pr_vib);
        }
    }
    if let Some(&md) = params.get(&DRX_MID_DETAIL_ID) {
        let pr_sharp = md.clamp(-100.0, 100.0);
        if pr_sharp.abs() > 1e-4 {
            data.sharpen = Some(pr_sharp);
        }
    }

    // Lift (DRX = ui * 2.0, neutral 0.0) -> Shadows Color Wheel
    if [DRX_LIFT_R_ID, DRX_LIFT_G_ID, DRX_LIFT_B_ID, DRX_LIFT_Y_ID]
        .iter()
        .any(|id| params.contains_key(id))
    {
        let r = params.get(&DRX_LIFT_R_ID).copied().unwrap_or(0.0) / 2.0;
        let g = params.get(&DRX_LIFT_G_ID).copied().unwrap_or(0.0) / 2.0;
        let b = params.get(&DRX_LIFT_B_ID).copied().unwrap_or(0.0) / 2.0;
        let y = params
            .get(&DRX_LIFT_Y_ID)
            .copied()
            .map(|v| v / 2.0)
            .unwrap_or_else(|| LUMA_R * r + LUMA_G * g + LUMA_B * b);
        let w = yrgb_delta_to_wheel(r, g, b, y, LIFT_CHROMA_SCALE, LIFT_LUMA_SCALE);
        if !w.is_neutral() {
            data.shadows_wheel = Some(w);
        }
    }

    // Gamma (DRX = ui * 4.0, neutral 0.0) -> Midtones Color Wheel
    if [
        DRX_GAMMA_R_ID,
        DRX_GAMMA_G_ID,
        DRX_GAMMA_B_ID,
        DRX_GAMMA_Y_ID,
    ]
    .iter()
    .any(|id| params.contains_key(id))
    {
        let r = params.get(&DRX_GAMMA_R_ID).copied().unwrap_or(0.0) / 4.0;
        let g = params.get(&DRX_GAMMA_G_ID).copied().unwrap_or(0.0) / 4.0;
        let b = params.get(&DRX_GAMMA_B_ID).copied().unwrap_or(0.0) / 4.0;
        let y = params
            .get(&DRX_GAMMA_Y_ID)
            .copied()
            .map(|v| v / 4.0)
            .unwrap_or_else(|| LUMA_R * r + LUMA_G * g + LUMA_B * b);
        let w = yrgb_delta_to_wheel(r, g, b, y, GAMMA_CHROMA_SCALE, GAMMA_LUMA_SCALE);
        if !w.is_neutral() {
            data.midtones_wheel = Some(w);
        }
    }

    // Gain (DRX = ui * 1.0, neutral 1.0) -> Exposure (if achromatic) and/or Highlights Color Wheel
    let has_gain_rgb = [DRX_GAIN_R_ID, DRX_GAIN_G_ID, DRX_GAIN_B_ID]
        .iter()
        .any(|id| params.contains_key(id));
    let has_gain_y = params.contains_key(&DRX_GAIN_Y_ID);
    if has_gain_rgb || has_gain_y {
        let y_raw = params.get(&DRX_GAIN_Y_ID).copied();
        let r = params
            .get(&DRX_GAIN_R_ID)
            .copied()
            .unwrap_or_else(|| y_raw.unwrap_or(1.0));
        let g = params
            .get(&DRX_GAIN_G_ID)
            .copied()
            .unwrap_or_else(|| y_raw.unwrap_or(1.0));
        let b = params
            .get(&DRX_GAIN_B_ID)
            .copied()
            .unwrap_or_else(|| y_raw.unwrap_or(1.0));
        let y = y_raw.unwrap_or(LUMA_R * r + LUMA_G * g + LUMA_B * b);

        let chroma_span = r.max(g).max(b) - r.min(g).min(b);
        if chroma_span < 1e-4 {
            // Pure master exposure adjustment (inverse of 2^(exp / EXPOSURE_GAMMA))
            if (y - 1.0).abs() > 1e-4 && y > 0.0 {
                data.exposure = Some((y.log2() * EXPOSURE_GAMMA).clamp(-5.0, 5.0));
            }
        } else if (0.875..=1.125).contains(&y) {
            let w = yrgb_delta_to_wheel(
                r - 1.0,
                g - 1.0,
                b - 1.0,
                y - 1.0,
                GAIN_CHROMA_SCALE,
                GAIN_LUMA_SCALE,
            );
            if !w.is_neutral() {
                data.highlights_wheel = Some(w);
            }
        } else {
            // Large overall gain shift combined with highlight chroma tint: split exposure & wheel
            let y_safe = y.max(0.01);
            data.exposure = Some((y_safe.log2() * EXPOSURE_GAMMA).clamp(-5.0, 5.0));
            let w = yrgb_delta_to_wheel(
                r / y_safe - 1.0,
                g / y_safe - 1.0,
                b / y_safe - 1.0,
                0.0,
                GAIN_CHROMA_SCALE,
                GAIN_LUMA_SCALE,
            );
            if !w.is_neutral() {
                data.highlights_wheel = Some(w);
            }
        }
    }

    // Offset (DRX = (ui - 25.0) / 25.0, neutral 0.0)
    if [DRX_OFFSET_R_ID, DRX_OFFSET_G_ID, DRX_OFFSET_B_ID]
        .iter()
        .any(|id| params.contains_key(id))
    {
        let or = params.get(&DRX_OFFSET_R_ID).copied().unwrap_or(0.0);
        let og = params.get(&DRX_OFFSET_G_ID).copied().unwrap_or(0.0);
        let ob = params.get(&DRX_OFFSET_B_ID).copied().unwrap_or(0.0);
        if or.abs() > 1e-6 || og.abs() > 1e-6 || ob.abs() > 1e-6 {
            data.offset_rgb = Some([or, og, ob]);
        }
    }

    // Color Page Blur / Sharpen (`0x8600_0052..0054`, delta from neutral 0.50)
    if [DRX_BLUR_R_ID, DRX_BLUR_G_ID, DRX_BLUR_B_ID]
        .iter()
        .any(|id| params.contains_key(id))
    {
        let br = params.get(&DRX_BLUR_R_ID).copied().unwrap_or(0.0);
        let bg = params.get(&DRX_BLUR_G_ID).copied().unwrap_or(0.0);
        let bb = params.get(&DRX_BLUR_B_ID).copied().unwrap_or(0.0);
        if br.abs() > 1e-6 || bg.abs() > 1e-6 || bb.abs() > 1e-6 {
            data.blur_radius_rgb = Some([br, bg, bb]);
        }
    }

    // Custom RGB / Luma Curves (`0x8600_0506..0509`)
    let red_pts = raw_vals
        .get(&DRX_CURVE_R_ID)
        .map(|b| decode_drx_curve_val(b))
        .unwrap_or_default();
    let green_pts = raw_vals
        .get(&DRX_CURVE_G_ID)
        .map(|b| decode_drx_curve_val(b))
        .unwrap_or_default();
    let blue_pts = raw_vals
        .get(&DRX_CURVE_B_ID)
        .map(|b| decode_drx_curve_val(b))
        .unwrap_or_default();
    let luma_pts = raw_vals
        .get(&DRX_CURVE_Y_ID)
        .map(|b| decode_drx_curve_val(b))
        .unwrap_or_default();
    let curves = ColorCurves {
        red: red_pts,
        green: green_pts,
        blue: blue_pts,
        luma: luma_pts,
    };
    if !curves.is_empty() {
        data.curves = Some(curves);
    }

    // Hue / Saturation / Luma Secondary Curves (`0x8600_0400..0404`)
    let hsl = nle_core::HueSatCurves {
        hue_vs_hue: raw_vals
            .get(&DRX_HUE_VS_HUE_ID)
            .map(|b| decode_drx_hue_sat_curve_val(b, true))
            .unwrap_or_default(),
        hue_vs_sat: raw_vals
            .get(&DRX_HUE_VS_SAT_ID)
            .map(|b| decode_drx_hue_sat_curve_val(b, true))
            .unwrap_or_default(),
        hue_vs_luma: raw_vals
            .get(&DRX_HUE_VS_LUM_ID)
            .map(|b| decode_drx_hue_sat_curve_val(b, true))
            .unwrap_or_default(),
        luma_vs_sat: raw_vals
            .get(&DRX_LUM_VS_SAT_ID)
            .map(|b| decode_drx_hue_sat_curve_val(b, false))
            .unwrap_or_default(),
        sat_vs_sat: raw_vals
            .get(&DRX_SAT_VS_SAT_ID)
            .map(|b| decode_drx_hue_sat_curve_val(b, false))
            .unwrap_or_default(),
        sat_vs_luma: raw_vals
            .get(&DRX_SAT_VS_LUM_ID)
            .map(|b| decode_drx_hue_sat_curve_val(b, false))
            .unwrap_or_default(),
    };
    if !hsl.is_empty() {
        data.hue_sat_curves = Some(hsl);
    }

    // Detect Resolve RGB Mixer (`0x8600_00C2..00CA`) adjustments and flag for cross-NLE review
    if (DRX_RGB_MIXER_START_ID..=DRX_RGB_MIXER_END_ID)
        .any(|id| params.get(&id).is_some_and(|v| v.abs() > 1e-4))
    {
        data.unmapped_controls.push("RGB Mixer".to_string());
    }

    // HDR Color Wheels (`0x8600_0301..0303`, `0x8600_0305`)
    let hdr_zones = raw_vals
        .get(&DRX_HDR_ZONES_ID)
        .map(|b| decode_drx_hdr_zones_val(b))
        .unwrap_or_default();
    let hdr_grade = HdrGradeData {
        contrast: params.get(&DRX_HDR_CONTRAST_ID).copied(),
        pivot: params.get(&DRX_HDR_PIVOT_ID).copied(),
        saturation: params.get(&DRX_HDR_SAT_ID).copied(),
        zones: hdr_zones,
    };
    if !hdr_grade.is_empty() {
        data.hdr_grade = Some(hdr_grade);
    }

    // ColorSlice (`0x8600_0600..0605`, `0x8600_0606`, `0x8600_0607`)
    let cs_slices = raw_vals
        .get(&DRX_CSLICE_SLICES_ID)
        .map(|b| decode_drx_color_slices_val(b))
        .unwrap_or_default();
    let has_cs_globals = (0..6u64).any(|i| params.contains_key(&(DRX_CSLICE_G0_ID + i)));
    if !cs_slices.is_empty() || has_cs_globals {
        let mut globals = [0.0f64; 6];
        for (i, slot) in globals.iter_mut().enumerate() {
            *slot = params
                .get(&(DRX_CSLICE_G0_ID + i as u64))
                .copied()
                .unwrap_or(0.0);
        }
        let tail_bytes = raw_vals
            .get(&DRX_CSLICE_TAIL_ID)
            .and_then(|vb| decode_protobuf(vb).ok())
            .and_then(|vf| {
                vf.into_iter().find_map(|f| match (f.number, f.value) {
                    (12, ProtoValue::Bytes(f12)) => decode_protobuf(&f12).ok().and_then(|sub| {
                        sub.into_iter().find_map(|sf| match (sf.number, sf.value) {
                            (1, ProtoValue::Bytes(b)) => Some(b),
                            _ => None,
                        })
                    }),
                    _ => None,
                })
            })
            .unwrap_or_default();
        let cs = ColorSliceData {
            globals,
            slices: cs_slices,
            tail_bytes,
        };
        if !cs.is_empty() {
            data.color_slice = Some(cs);
        }
    }

    if !data.has_primary_adjustments() && data.unmapped_controls.is_empty() {
        return None;
    }

    let masks =
        crate::windows::parse_node_windows(settings, clip_in_frame, clip_fps, frame_w, frame_h);
    if !masks.is_empty() {
        data.is_animated |= masks.iter().any(|m| m.is_tracked());
        data.masks = masks;
    }

    Some((index, data))
}

#[derive(Default)]
struct ExtractedPrimaryParams {
    scalars: BTreeMap<u64, f64>,
    raw_vals: BTreeMap<u64, Vec<u8>>,
}

fn extract_primary_corrector_params(f9_bytes: &[u8]) -> ExtractedPrimaryParams {
    let mut out = ExtractedPrimaryParams::default();
    let Ok(f9_fields) = decode_protobuf(f9_bytes) else {
        return out;
    };
    for sf in f9_fields {
        if sf.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(corr_bytes) = sf.value else {
            continue;
        };
        let Ok(corr_fields) = decode_protobuf(&corr_bytes) else {
            continue;
        };
        let is_primary = corr_fields
            .iter()
            .any(|cf| cf.number == 1 && matches!(cf.value, ProtoValue::Varint(1)));
        if !is_primary {
            continue;
        }
        let is_disabled = corr_fields
            .iter()
            .any(|cf| cf.number == 3 && matches!(cf.value, ProtoValue::Varint(0)));
        if is_disabled {
            continue;
        }
        for cf in corr_fields {
            if cf.number != 6 {
                continue;
            }
            let ProtoValue::Bytes(f6_bytes) = cf.value else {
                continue;
            };
            let Ok(f6_fields) = decode_protobuf(&f6_bytes) else {
                continue;
            };
            for pcf in f6_fields {
                if pcf.number != 2 {
                    continue;
                }
                let ProtoValue::Bytes(cont_bytes) = pcf.value else {
                    continue;
                };
                let Ok(cont_fields) = decode_protobuf(&cont_bytes) else {
                    continue;
                };
                for entry in cont_fields {
                    if entry.number != 3 {
                        continue;
                    }
                    let ProtoValue::Bytes(eb) = entry.value else {
                        continue;
                    };
                    let Ok(ef) = decode_protobuf(&eb) else {
                        continue;
                    };
                    let mut pid = None;
                    let mut val_scalar = None;
                    let mut val_raw = None;
                    for item in ef {
                        match (item.number, item.value) {
                            (1, ProtoValue::Varint(id)) => pid = Some(id),
                            (2, ProtoValue::Bytes(vb)) => {
                                if let Ok(vf) = decode_protobuf(&vb) {
                                    for vitem in vf {
                                        if vitem.number == 1
                                            && let ProtoValue::Fixed32(arr) = vitem.value
                                        {
                                            let f = f32::from_le_bytes(arr) as f64;
                                            if f.is_finite() {
                                                val_scalar = Some(f);
                                            }
                                        }
                                    }
                                }
                                val_raw = Some(vb);
                            }
                            _ => {}
                        }
                    }
                    if let Some(id) = pid {
                        if let Some(v) = val_scalar {
                            out.scalars.insert(id, v);
                        }
                        if let Some(raw) = val_raw {
                            out.raw_vals.insert(id, raw);
                        }
                    }
                }
            }
        }
    }
    out
}

/// Inspect a Resolve `<pLmVerTable><Body>` hex string (`0x80` raw or `0x81` zstd)
/// and return `true` if Inspector Stabilization (node `f3`, corrector `f9.f1.f1 == 10`) is present.
pub fn has_resolve_stabilization(body_hex: &str) -> bool {
    let Some(top) = decode_drx_body_top(body_hex) else {
        return false;
    };
    has_resolve_stabilization_from_top(&top)
}

/// Inspect pre-decoded top-level DRX protobuf fields for Inspector Stabilization.
pub fn has_resolve_stabilization_from_top(top: &[ProtoField]) -> bool {
    for f in top {
        if f.number != 3 {
            continue;
        }
        let ProtoValue::Bytes(node_bytes) = &f.value else {
            continue;
        };
        let Ok(node_fields) = decode_protobuf(node_bytes) else {
            continue;
        };
        for nf in node_fields {
            if nf.number != 9 {
                continue;
            }
            let ProtoValue::Bytes(f9_bytes) = nf.value else {
                continue;
            };
            let Ok(f9_fields) = decode_protobuf(&f9_bytes) else {
                continue;
            };
            for sf in f9_fields {
                if sf.number != 1 {
                    continue;
                }
                let ProtoValue::Bytes(corr_bytes) = sf.value else {
                    continue;
                };
                if let Ok(corr_fields) = decode_protobuf(&corr_bytes)
                    && corr_fields.iter().any(|cf| {
                        cf.number == 1
                            && matches!(cf.value, ProtoValue::Varint(DRX_STAB_CORRECTOR_ID))
                    })
                    && !corr_fields
                        .iter()
                        .any(|cf| cf.number == 3 && matches!(cf.value, ProtoValue::Varint(0)))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Build `<pLmVerTable>` XML block attaching an active native DRX grade version onto a `<Sm2TiVideoClip>`.
pub fn build_version_table_xml(grade_body: &[u8]) -> String {
    let table_id = Uuid::new_v4();
    let ver_id = Uuid::new_v4();
    let body_hex = hex_encode(grade_body);
    format!(
        "<pLmVerTable><ListMgt::LmVersionTable DbId=\"{table_id}\"><FieldsBlob>{VERSION_TABLE_FIELDS_BLOB}</FieldsBlob><VerType>0</VerType><pActive>{ver_id}</pActive><Locals><Element><ListMgt::LmVersion DbId=\"{ver_id}\"><FieldsBlob/><Name>Version 1</Name><HasCorrection>true</HasCorrection><VerType>0</VerType><ImplVersion>1</ImplVersion><IncludedInRecording>true</IncludedInRecording><FlatPassEnabled>false</FlatPassEnabled><RGBAOutputEnabled>false</RGBAOutputEnabled><Body>{body_hex}</Body><UseVersionClipProcParams>true</UseVersionClipProcParams></ListMgt::LmVersion></Element></Locals></ListMgt::LmVersionTable></pLmVerTable>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_wheel_yrgb_roundtrips_across_all_hue_sectors() {
        for hue in [
            0.0, 35.0, 60.0, 120.0, 163.1, 180.0, 231.8, 240.0, 303.4, 355.0,
        ] {
            let orig = ColorWheel {
                hue_deg: hue,
                luma: 0.43,
                saturation: 0.27,
            };
            let (dr, dg, db, dy) = wheel_hsl_to_yrgb_delta(orig, 0.25, 0.35);
            // Verify Rec.709 luminance preservation
            let check_y = LUMA_R * dr + LUMA_G * dg + LUMA_B * db;
            assert!((check_y - dy).abs() < 1e-12, "luma drift at hue {hue}");

            let back = yrgb_delta_to_wheel(dr, dg, db, dy, 0.25, 0.35);
            assert!(
                (back.hue_deg - orig.hue_deg).abs() < 1e-6,
                "hue mismatch: orig={} back={}",
                orig.hue_deg,
                back.hue_deg
            );
            assert!((back.luma - orig.luma).abs() < 1e-9);
            assert!((back.saturation - orig.saturation).abs() < 1e-9);
        }
    }

    #[test]
    fn drx_multi_node_primaries_and_wheels_roundtrip() {
        let node1 = LumetriData {
            order: 0,
            display_name: "Lumetri Color".into(),
            shadows_wheel: Some(ColorWheel {
                hue_deg: 303.37,
                luma: 0.439,
                saturation: 0.239,
            }),
            midtones_wheel: Some(ColorWheel {
                hue_deg: 264.65,
                luma: 0.563,
                saturation: 0.116,
            }),
            highlights_wheel: Some(ColorWheel {
                hue_deg: 136.18,
                luma: 0.458,
                saturation: 0.264,
            }),
            ..Default::default()
        };
        let node2 = LumetriData {
            order: 1,
            display_name: "Lumetri Color".into(),
            temperature: Some(-3.4),
            tint: Some(5.26),
            exposure: Some(0.42),
            contrast: Some(6.71),
            highlights: Some(-4.64),
            shadows: Some(7.74),
            saturation: Some(108.36),
            vibrance: Some(12.0),
            sharpen: Some(4.0),
            ..Default::default()
        };

        let body = build_lumetri_grade_body(&[node1, node2], 1920, 1080).expect("build DRX body");
        let parsed = parse_resolve_grade_nodes(&hex_encode(&body));
        assert_eq!(parsed.len(), 2);

        // Node 1: disambiguated label + 3 color wheels preserved accurately
        assert_eq!(parsed[0].display_name, "Lumetri Color 1");
        let sw = parsed[0].shadows_wheel.expect("lift -> shadows_wheel");
        assert!((sw.hue_deg - 303.37).abs() < 0.05);
        assert!((sw.luma - 0.439).abs() < 1e-3);
        assert!((sw.saturation - 0.239).abs() < 1e-3);
        let mw = parsed[0].midtones_wheel.expect("gamma -> midtones_wheel");
        assert!((mw.hue_deg - 264.65).abs() < 0.05);
        let hw = parsed[0]
            .highlights_wheel
            .expect("gain -> highlights_wheel");
        assert!((hw.hue_deg - 136.18).abs() < 0.05);

        // Node 2: Basic Correction + Creative bars preserved accurately
        assert_eq!(parsed[1].display_name, "Lumetri Color 2");
        assert!((parsed[1].temperature.unwrap() - (-3.4)).abs() < 0.01);
        assert!((parsed[1].tint.unwrap() - 5.26).abs() < 0.01);
        assert!((parsed[1].exposure.unwrap() - 0.42).abs() < 0.01);
        assert!((parsed[1].contrast.unwrap() - 6.71).abs() < 0.01);
        assert!((parsed[1].highlights.unwrap() - (-4.64)).abs() < 0.01);
        assert!((parsed[1].shadows.unwrap() - 7.74).abs() < 0.01);
        assert!((parsed[1].saturation.unwrap() - 108.36).abs() < 0.05);
        assert!((parsed[1].vibrance.unwrap() - 12.0).abs() < 0.01);
        assert!((parsed[1].sharpen.unwrap() - 4.0).abs() < 0.01);
    }

    #[test]
    fn drx_grade_node_power_windows_roundtrip_without_duplicate_effect() {
        use nle_core::{MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer};

        let circle = MaskLayer {
            name: "Subject Vignette".into(),
            blend_mode: MaskBlendMode::Add,
            inverted: false,
            enabled: true,
            opacity: 100.0,
            feather: 0.04,
            expansion: 0.0,
            geometry: MaskGeometry::Ellipse {
                center_x: 0.42,
                center_y: 0.38,
                radius_x: 0.14,
                radius_y: 0.22,
                rotation_deg: 12.0,
            },
            keyframes: vec![
                MaskKeyframe {
                    time_sec: 0.0,
                    center_x: 0.42,
                    center_y: 0.38,
                    radius_x: 0.14,
                    radius_y: 0.22,
                    rotation_deg: 12.0,
                    feather: Some(0.04),
                    homography: None,
                },
                MaskKeyframe {
                    time_sec: 2.0,
                    center_x: 0.58,
                    center_y: 0.44,
                    radius_x: 0.16,
                    radius_y: 0.24,
                    rotation_deg: 18.0,
                    feather: Some(0.04),
                    homography: None,
                },
            ],
        };
        let wall_cutout = MaskLayer {
            name: "Foreground Wall".into(),
            blend_mode: MaskBlendMode::Subtract,
            inverted: false,
            enabled: true,
            opacity: 100.0,
            feather: 0.01,
            expansion: 0.0,
            geometry: MaskGeometry::Quad {
                corners: [(0.60, 0.20), (0.85, 0.20), (0.85, 0.80), (0.60, 0.80)],
            },
            keyframes: Vec::new(),
        };

        let grade = LumetriData {
            order: 0,
            display_name: "Windowed Grade".into(),
            exposure: Some(0.65),
            contrast: Some(14.0),
            masks: vec![circle, wall_cutout],
            is_animated: true,
            ..Default::default()
        };

        let body = build_grade_and_effects_body(&[grade], &[], false, 100, 25.0, 1920, 1080)
            .expect("build DRX body with masked grade");
        let top = decode_drx_body_top(&hex_encode(&body)).expect("decode DRX top");

        let parsed_grades =
            parse_resolve_grade_nodes_with_context_from_top(&top, 100, 25.0, 1920, 1080);
        assert_eq!(parsed_grades.len(), 1);
        let g = &parsed_grades[0];
        assert_eq!(g.display_name, "Windowed Grade");
        assert!((g.exposure.unwrap() - 0.65).abs() < 0.02);
        assert!(g.is_animated);
        assert_eq!(g.masks.len(), 2);
        assert_eq!(g.masks[0].blend_mode, MaskBlendMode::Add);
        assert_eq!(g.masks[0].keyframes.len(), 2);
        assert!((g.masks[0].keyframes[0].center_x - 0.42).abs() < 0.01);
        assert!((g.masks[0].keyframes[1].center_x - 0.58).abs() < 0.01);
        assert!((g.masks[0].keyframes[1].time_sec - 2.0).abs() < 0.05);
        assert_eq!(g.masks[1].blend_mode, MaskBlendMode::Subtract);
        assert!(!g.masks[1].inverted);
        assert!(matches!(g.masks[1].geometry, MaskGeometry::Quad { .. }));

        // Verify `windows.rs` does not emit a duplicate standalone `resolve.color.power_window`.
        let ofx_and_pw =
            crate::windows::parse_resolve_ofx_and_windows_from_top(&top, 100, 25.0, 1920, 1080);
        assert!(
            ofx_and_pw.is_empty(),
            "graded node Power Windows should attach to LumetriData without duplicating resolve.color.power_window, got: {ofx_and_pw:?}"
        );
    }

    #[test]
    fn drx_rgb_mixer_only_node_preserves_unmapped_control_warning() {
        let val_bytes = encode_protobuf(&[ProtoField {
            number: 1,
            value: ProtoValue::Fixed32(0.25_f32.to_le_bytes()),
        }]);
        let entry = encode_protobuf(&[
            ProtoField::varint(1, DRX_RGB_MIXER_START_ID),
            ProtoField::bytes(2, val_bytes),
        ]);
        let cont = encode_protobuf(&[ProtoField::bytes(3, entry)]);
        let f6 = encode_protobuf(&[ProtoField::bytes(2, cont)]);
        let corr = encode_protobuf(&[ProtoField::varint(1, 1), ProtoField::bytes(6, f6)]);
        let f9 = encode_protobuf(&[ProtoField::bytes(1, corr)]);
        let node = encode_protobuf(&[
            ProtoField::varint(2, 1),
            ProtoField::bytes(6, b"RGB Mixer Only".to_vec()),
            ProtoField::bytes(9, f9),
        ]);

        let (idx, data) = parse_drx_primary_node(&node, 0, 25.0, 1920.0, 1080.0)
            .expect("RGB-Mixer-only node must not be discarded");
        assert_eq!(idx, 1);
        assert_eq!(data.display_name, "RGB Mixer Only");
        assert!(!data.has_primary_adjustments());
        assert_eq!(data.unmapped_controls, vec!["RGB Mixer".to_string()]);
    }

    #[test]
    fn version_table_fields_blob_decodes_cleanly() {
        let bytes = crate::binary::hex_decode(VERSION_TABLE_FIELDS_BLOB)
            .expect("VERSION_TABLE_FIELDS_BLOB must be valid hex");
        let fields = crate::binary::decode_keyed_fields(&bytes)
            .expect("VERSION_TABLE_FIELDS_BLOB must be a valid keyed fields QVariant blob");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].0, "ActiveVersionType");
        assert_eq!(fields[0].1, 2);
        assert_eq!(fields[0].2, 0i32.to_be_bytes());
    }
}
