use base64::Engine as _;
use nle_core::{ColorCurvePoint, ColorCurves, ColorWheel, HueSatCurves, LumetriData};
use roxmltree::Node;
use std::collections::HashMap;

/// Parse a Premiere `AE.ADBE Lumetri` component node into `LumetriData` (without `BinaryHash` fallback).
pub fn parse_lumetri_component(
    component: Node<'_, '_>,
    order: usize,
    by_id: &HashMap<&str, Node<'_, '_>>,
) -> LumetriData {
    parse_lumetri_component_with_hashes(component, order, by_id, &HashMap::new())
}

/// Parse a Premiere `AE.ADBE Lumetri` component node into `LumetriData`, resolving deduplicated
/// `BinaryHash` arbitrary blobs (color wheels, RGB curves, Hue/Sat/Luma curves) via `arb_hash_index`.
pub fn parse_lumetri_component_with_hashes(
    component: Node<'_, '_>,
    order: usize,
    by_id: &HashMap<&str, Node<'_, '_>>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> LumetriData {
    let display_name = child_text(component, "InstanceName")
        .or_else(|| nested_text(component, &["Component", "DisplayName"]))
        .or_else(|| child_text(component, "Name"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Lumetri Color {}", order + 1));

    let mut data = LumetriData {
        order,
        display_name,
        ..Default::default()
    };

    let Some(params_node) = find_descendant(component, "Params") else {
        return data;
    };

    let mut basic_enabled = true;
    let mut creative_enabled = true;
    let mut curves_enabled = true;
    let mut rgb_curves_enabled = true;
    let mut hvs_enabled = true;
    let mut hvh_enabled = true;
    let mut hvl_enabled = true;
    let mut lvs_enabled = true;
    let mut svs_enabled = true;
    let mut wheels_enabled = true;
    let mut vignette_enabled = true;
    let mut hsl_secondary_enabled = true;
    let mut creative_saturation: Option<f64> = None;
    let mut creative_unmapped: Vec<&'static str> = Vec::new();
    let mut vignette_active = false;
    let mut hsl_secondary_active = false;
    let mut hue_sat = HueSatCurves::default();

    for param_ref in params_node.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = param_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(param) = by_id.get(oid).copied() else {
            continue;
        };

        let pid = child_text(param, "ParameterID").unwrap_or_default();
        let pname = child_text(param, "Name").unwrap_or_default();
        let is_tv = child_text(param, "IsTimeVarying")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
            || child_text(param, "Keyframes")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
        if is_tv {
            data.is_animated = true;
        }

        if pid == "1" {
            if let Some(blob_bytes) = resolve_arb_bytes(param, arb_hash_index) {
                inspect_lumetri_blob_bytes(&blob_bytes, &mut data);
            }
            continue;
        }

        // Premiere Pro RGB / Luma Curves (`ParameterID = 39`, 2080 bytes = 4 × 520 bytes)
        if pid == "39" {
            if let Some(raw) = resolve_arb_bytes(param, arb_hash_index)
                && let Some(curves) = decode_rgb_curves_param39(&raw)
                && !curves.is_empty()
            {
                data.curves = Some(curves);
            }
            continue;
        }

        // Premiere Pro Hue / Saturation / Luma secondary curves (520 bytes each)
        if matches!(pid.as_str(), "42" | "106" | "108" | "110" | "112") {
            if let Some(raw) = resolve_arb_bytes(param, arb_hash_index) {
                let pts = decode_hue_sat_curve_520(&raw);
                if !pts.is_empty() {
                    match pid.as_str() {
                        "42" => hue_sat.hue_vs_sat = pts,
                        "106" => hue_sat.hue_vs_hue = pts,
                        "108" => hue_sat.hue_vs_luma = pts,
                        "110" => hue_sat.luma_vs_sat = pts,
                        "112" => hue_sat.sat_vs_sat = pts,
                        _ => {}
                    }
                }
            }
            continue;
        }

        // Premiere Pro Color Wheels & Match arbitrary parameter:
        // 72 bytes (3 wheels) or 96 bytes (4 wheels incl. HDR Specular) of little-endian f64 triplets:
        // (hue_deg [0..360), luma [0..1] neutral 0.5, saturation [0..1] neutral 0.0)
        // in order: [Shadows, Midtones, Highlights, (optional) Specular].
        if pid == "47" {
            if let Some(raw) = resolve_arb_bytes(param, arb_hash_index)
                && let Some([sh, mid, hi]) = decode_color_wheels_bytes(&raw)
            {
                if !sh.is_neutral() {
                    data.shadows_wheel = Some(sh);
                }
                if !mid.is_neutral() {
                    data.midtones_wheel = Some(mid);
                }
                if !hi.is_neutral() {
                    data.highlights_wheel = Some(hi);
                }
            }
            continue;
        }

        let raw_kfs = child_text(param, "Keyframes");
        let raw_kf = child_text(param, "StartKeyframe");
        let bool_val = raw_kfs
            .as_deref()
            .and_then(parse_earliest_keyframe_bool)
            .or_else(|| raw_kf.as_deref().and_then(parse_keyframe_bool));
        let scalar = raw_kfs
            .as_deref()
            .and_then(parse_earliest_keyframe_scalar)
            .or_else(|| raw_kf.as_deref().and_then(parse_keyframe_scalar));

        match pid.as_str() {
            // Section enable toggles
            "3" => {
                if let Some(b) = bool_val {
                    basic_enabled = b;
                }
            }
            "23" => {
                if let Some(b) = bool_val {
                    creative_enabled = b;
                }
            }
            "37" => {
                if let Some(b) = bool_val {
                    curves_enabled = b;
                }
            }
            "118" => {
                if let Some(b) = bool_val {
                    rgb_curves_enabled = b;
                }
            }
            "104" => {
                if let Some(b) = bool_val {
                    hvs_enabled = b;
                }
            }
            "105" => {
                if let Some(b) = bool_val {
                    hvh_enabled = b;
                }
            }
            "107" => {
                if let Some(b) = bool_val {
                    hvl_enabled = b;
                }
            }
            "109" => {
                if let Some(b) = bool_val {
                    lvs_enabled = b;
                }
            }
            "111" => {
                if let Some(b) = bool_val {
                    svs_enabled = b;
                }
            }
            "46" => {
                if let Some(b) = bool_val {
                    wheels_enabled = b;
                }
            }
            "50" => {
                if let Some(b) = bool_val {
                    vignette_enabled = b;
                }
            }
            "68" => {
                if let Some(b) = bool_val {
                    hsl_secondary_enabled = b;
                }
            }
            // Basic Correction (all natively mapped to Resolve Primaries - Color Wheels)
            "7" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.temperature = Some(v);
                }
            }
            "8" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.tint = Some(v);
                }
            }
            "11" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.exposure = Some(v);
                }
            }
            "12" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.contrast = Some(v);
                }
            }
            "13" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.highlights = Some(v);
                }
            }
            "14" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.shadows = Some(v);
                }
            }
            "15" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.whites = Some(v);
                }
            }
            "16" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.blacks = Some(v);
                }
            }
            "20" => {
                if let Some(v) = scalar.filter(|v| (v - 100.0).abs() > 1e-6) {
                    data.saturation = Some(v);
                }
            }
            // Creative adjustments that map directly to Resolve Primary bars
            "26" => {
                if scalar.is_some_and(|v| (v - 100.0).abs() > 1e-4)
                    && !creative_unmapped.contains(&"Creative Look Intensity")
                {
                    creative_unmapped.push("Creative Look Intensity");
                }
            }
            "28" => {
                if scalar.is_some_and(|v| v.abs() > 1e-4)
                    && !creative_unmapped.contains(&"Creative Faded Film")
                {
                    creative_unmapped.push("Creative Faded Film");
                }
            }
            "29" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.sharpen = Some(v);
                }
            }
            "30" => {
                if let Some(v) = scalar.filter(|v| v.abs() > 1e-6) {
                    data.vibrance = Some(v);
                }
            }
            "31" => {
                if let Some(v) = scalar.filter(|v| (v - 100.0).abs() > 1e-6) {
                    creative_saturation = Some(v);
                }
            }
            "33" => {
                if scalar.is_some_and(|v| v.abs() > 1e-4)
                    && !creative_unmapped.contains(&"Creative Tint Balance")
                {
                    creative_unmapped.push("Creative Tint Balance");
                }
            }
            // Vignette controls (Amount default 0, Midpoint 50, Roundness 0, Feather 50)
            "51" => {
                if scalar.is_some_and(|v| v.abs() > 1e-4) {
                    vignette_active = true;
                }
            }
            "52" | "54" => {
                if scalar.is_some_and(|v| (v - 50.0).abs() > 1e-4) {
                    vignette_active = true;
                }
            }
            "53" => {
                if scalar.is_some_and(|v| v.abs() > 1e-4) {
                    vignette_active = true;
                }
            }
            // HSL Secondary refinement & correction sliders
            "81" | "82" | "86" | "87" | "88" | "89" => {
                if scalar.is_some_and(|v| v.abs() > 1e-4) {
                    hsl_secondary_active = true;
                }
            }
            "90" => {
                if scalar.is_some_and(|v| (v - 100.0).abs() > 1e-4) {
                    hsl_secondary_active = true;
                }
            }
            _ => {
                if is_tv && !pname.is_empty() && !data.unmapped_controls.contains(&pname) {
                    data.unmapped_controls.push(pname);
                }
            }
        }
    }

    if !basic_enabled {
        data.temperature = None;
        data.tint = None;
        data.exposure = None;
        data.contrast = None;
        data.highlights = None;
        data.shadows = None;
        data.whites = None;
        data.blacks = None;
        data.saturation = None;
    }
    if !creative_enabled {
        data.sharpen = None;
        data.vibrance = None;
    } else {
        if let Some(csat) = creative_saturation {
            data.saturation = Some(match data.saturation {
                Some(bsat) => (bsat * csat / 100.0).clamp(0.0, 200.0),
                None => csat.clamp(0.0, 200.0),
            });
        }
        for label in creative_unmapped {
            if !data.unmapped_controls.iter().any(|s| s == label) {
                data.unmapped_controls.push(label.to_string());
            }
        }
    }
    if vignette_enabled
        && vignette_active
        && !data.unmapped_controls.iter().any(|s| s == "Vignette")
    {
        data.unmapped_controls.push("Vignette".to_string());
    }
    if hsl_secondary_enabled
        && hsl_secondary_active
        && !data.unmapped_controls.iter().any(|s| s == "HSL Secondary")
    {
        data.unmapped_controls.push("HSL Secondary".to_string());
    }
    if !curves_enabled || !rgb_curves_enabled {
        data.curves = None;
    }
    if !curves_enabled {
        hue_sat = HueSatCurves::default();
    } else {
        if !hvs_enabled {
            hue_sat.hue_vs_sat.clear();
        }
        if !hvh_enabled {
            hue_sat.hue_vs_hue.clear();
        }
        if !hvl_enabled {
            hue_sat.hue_vs_luma.clear();
        }
        if !lvs_enabled {
            hue_sat.luma_vs_sat.clear();
        }
        if !svs_enabled {
            hue_sat.sat_vs_sat.clear();
        }
    }
    if !hue_sat.is_empty() {
        data.hue_sat_curves = Some(hue_sat);
    }
    if !wheels_enabled {
        data.shadows_wheel = None;
        data.midtones_wheel = None;
        data.highlights_wheel = None;
    }

    data
}

fn resolve_arb_bytes(
    param: Node<'_, '_>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> Option<Vec<u8>> {
    let skv = param
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "StartKeyframeValue")?;
    let b64: String = skv
        .text()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if !b64.is_empty()
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&b64)
    {
        return Some(bytes);
    }
    if let Some(hash) = skv.attribute("BinaryHash").map(str::trim)
        && let Some(bytes) = arb_hash_index.get(hash)
    {
        return Some(bytes.clone());
    }
    None
}

fn is_identity_rgb_curve(pts: &[ColorCurvePoint]) -> bool {
    if pts.is_empty() {
        return true;
    }
    pts.iter().all(|p| (p.x - p.y).abs() < 1e-4)
}

fn decode_curve_520_points(buf: &[u8]) -> Option<(u32, Vec<ColorCurvePoint>)> {
    if buf.len() < 520 {
        return None;
    }
    let kind = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    let count = (u32::from_le_bytes(buf[4..8].try_into().ok()?) as usize).min(32);
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let off = 8 + i * 16;
        let x = f64::from_le_bytes(buf[off..off + 8].try_into().ok()?);
        let y = f64::from_le_bytes(buf[off + 8..off + 16].try_into().ok()?);
        if x.is_finite() && y.is_finite() {
            pts.push(ColorCurvePoint { x, y });
        }
    }
    Some((kind, pts))
}

fn encode_curve_520_bytes(kind: u32, pts: &[ColorCurvePoint], empty_slot1_one: bool) -> [u8; 520] {
    let mut buf = [0u8; 520];
    let finite_pts: Vec<&ColorCurvePoint> = pts
        .iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .take(32)
        .collect();
    let count = finite_pts.len();
    buf[0..4].copy_from_slice(&kind.to_le_bytes());
    buf[4..8].copy_from_slice(&(count as u32).to_le_bytes());
    for (i, p) in finite_pts.iter().enumerate() {
        let off = 8 + i * 16;
        buf[off..off + 8].copy_from_slice(&p.x.to_le_bytes());
        buf[off + 8..off + 16].copy_from_slice(&p.y.to_le_bytes());
    }
    if count == 0 && empty_slot1_one {
        // Matches Premiere Pro 2026 default empty Hue/Sat/Luma 520-byte buffer
        buf[24..32].copy_from_slice(&1.0f64.to_le_bytes());
        buf[32..40].copy_from_slice(&1.0f64.to_le_bytes());
    }
    buf
}

/// Decode Premiere Pro 2026 `AE.ADBE Lumetri` `ParameterID = 39` (`RGB Curves`, 2080 bytes =
/// 4 × 520-byte blocks `[Luma, Red, Green, Blue]`) into canonical `ColorCurves`.
pub fn decode_rgb_curves_param39(raw: &[u8]) -> Option<ColorCurves> {
    if raw.len() < 2080 {
        return None;
    }
    let (_, luma) = decode_curve_520_points(&raw[0..520])?;
    let (_, red) = decode_curve_520_points(&raw[520..1040])?;
    let (_, green) = decode_curve_520_points(&raw[1040..1560])?;
    let (_, blue) = decode_curve_520_points(&raw[1560..2080])?;
    Some(ColorCurves {
        luma: if is_identity_rgb_curve(&luma) {
            Vec::new()
        } else {
            luma
        },
        red: if is_identity_rgb_curve(&red) {
            Vec::new()
        } else {
            red
        },
        green: if is_identity_rgb_curve(&green) {
            Vec::new()
        } else {
            green
        },
        blue: if is_identity_rgb_curve(&blue) {
            Vec::new()
        } else {
            blue
        },
    })
}

/// Encode canonical `ColorCurves` into Premiere Pro 2026's 2080-byte `ParameterID = 39` base64 payload.
pub fn encode_rgb_curves_param39(curves: &ColorCurves) -> String {
    let identity = [
        ColorCurvePoint { x: 0.0, y: 0.0 },
        ColorCurvePoint { x: 1.0, y: 1.0 },
    ];
    let mut out = Vec::with_capacity(2080);
    for ch in [&curves.luma, &curves.red, &curves.green, &curves.blue] {
        let pts: &[ColorCurvePoint] = if ch.len() >= 2 { ch } else { &identity };
        out.extend_from_slice(&encode_curve_520_bytes(0, pts, false));
    }
    base64::engine::general_purpose::STANDARD.encode(out)
}

/// Decode a single 520-byte Premiere Lumetri Hue/Sat/Luma curve (`ParameterID = 42, 106, 108, 110, 112`).
pub fn decode_hue_sat_curve_520(raw: &[u8]) -> Vec<ColorCurvePoint> {
    let Some((_, pts)) = decode_curve_520_points(raw) else {
        return Vec::new();
    };
    if pts.iter().all(|p| p.y.abs() < 1e-5) {
        Vec::new()
    } else {
        pts
    }
}

/// Encode a single 520-byte Premiere Lumetri Hue/Sat/Luma curve (`kind = 3` for Hue vs *, `2` for Luma/Sat vs Sat).
pub fn encode_hue_sat_curve_520(kind: u32, pts: &[ColorCurvePoint]) -> String {
    let buf = encode_curve_520_bytes(kind, pts, true);
    base64::engine::general_purpose::STANDARD.encode(buf)
}

/// Decode Premiere `AE.ADBE Lumetri` `ParameterID=47` base64 payload into
/// `[Shadows, Midtones, Highlights]` `ColorWheel`s.
pub fn decode_color_wheels_param47(b64: &str) -> Option<[ColorWheel; 3]> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    decode_color_wheels_bytes(&bytes)
}

fn decode_color_wheels_bytes(bytes: &[u8]) -> Option<[ColorWheel; 3]> {
    if bytes.len() < 72 || !bytes.len().is_multiple_of(8) {
        return None;
    }
    let read_f64 = |idx: usize| -> Option<f64> {
        let start = idx * 8;
        let arr: [u8; 8] = bytes.get(start..start + 8)?.try_into().ok()?;
        let v = f64::from_le_bytes(arr);
        v.is_finite().then_some(v)
    };
    let read_wheel = |wheel_idx: usize| -> Option<ColorWheel> {
        let base = wheel_idx * 3;
        Some(ColorWheel {
            hue_deg: read_f64(base)?.rem_euclid(360.0),
            luma: read_f64(base + 1)?.clamp(0.0, 1.0),
            saturation: read_f64(base + 2)?.clamp(0.0, 1.0),
        })
    };
    Some([read_wheel(0)?, read_wheel(1)?, read_wheel(2)?])
}

/// Encode `[Shadows, Midtones, Highlights]` color wheels into Premiere Pro 2026's 96-byte
/// `ParameterID=47` base64 payload (4 wheels including neutral HDR Specular).
pub fn encode_color_wheels_param47(
    shadows: Option<ColorWheel>,
    midtones: Option<ColorWheel>,
    highlights: Option<ColorWheel>,
) -> String {
    let wheels = [
        shadows.unwrap_or_default(),
        midtones.unwrap_or_default(),
        highlights.unwrap_or_default(),
        ColorWheel::default(), // HDR Specular (neutral)
    ];
    let mut bytes = Vec::with_capacity(96);
    for w in wheels {
        let hue = if w.hue_deg.is_finite() {
            w.hue_deg.rem_euclid(360.0)
        } else {
            0.0
        };
        let luma = if w.luma.is_finite() {
            w.luma.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let sat = if w.saturation.is_finite() {
            w.saturation.clamp(0.0, 1.0)
        } else {
            0.0
        };
        bytes.extend_from_slice(&hue.to_le_bytes());
        bytes.extend_from_slice(&luma.to_le_bytes());
        bytes.extend_from_slice(&sat.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn inspect_lumetri_blob_bytes(bytes: &[u8], data: &mut LumetriData) {
    let Ok(xml_str) = std::str::from_utf8(bytes) else {
        return;
    };
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(xml_str) else {
        return;
    };
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 4_000_000,
    };
    let Ok(doc) = roxmltree::Document::parse_with_options(&cleaned, opts) else {
        return;
    };
    let root = doc.root_element();
    if root.tag_name().name() != "Lumetri" {
        return;
    }
    let kfs: Vec<_> = root
        .children()
        .filter(|n| n.has_tag_name("keyframe"))
        .collect();
    if kfs.len() > 1 {
        data.is_animated = true;
    }
    for kf in kfs {
        for shader in kf.children().filter(|n| n.has_tag_name("shader")) {
            let sname = child_text(shader, "name")
                .unwrap_or_default()
                .trim_matches('"')
                .to_string();
            if sname == "Wheels" {
                parse_legacy_wheels_shader(shader, data);
                continue;
            }
            if !sname.is_empty()
                && !matches!(
                    sname.as_str(),
                    "BasicCorrection"
                        | "BasicCorrection2"
                        | "BasicCorrection3"
                        | "ToneCurves"
                        | "ColorCurves"
                        | "__GroupBegin"
                        | "__GroupEnd"
                        | "Linearize"
                )
                && !data.unmapped_controls.contains(&sname)
            {
                data.unmapped_controls.push(sname);
            }
        }
    }
}

/// Fallback parser for legacy Lumetri XML blobs storing `<shader><name>"Wheels"</name>`
/// with `<Shadows.X/Y/Z>`, `<Midtones.X/Y/Z>`, `<Highlights.X/Y/Z>` RGB offsets in `[-1, 1]`.
fn parse_legacy_wheels_shader(shader: Node<'_, '_>, data: &mut LumetriData) {
    let Some(params) = shader.children().find(|n| n.has_tag_name("parameters")) else {
        return;
    };
    let get_val = |tag: &str| -> f64 {
        child_text(params, tag)
            .map(|s| {
                let t = s.trim().trim_matches('"');
                t.strip_prefix('D')
                    .or_else(|| t.strip_prefix('N'))
                    .unwrap_or(t)
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
            })
            .unwrap_or(0.0)
    };
    let to_wheel = |prefix: &str| -> Option<ColorWheel> {
        let r = get_val(&format!("{prefix}.X"));
        let g = get_val(&format!("{prefix}.Y"));
        let b = get_val(&format!("{prefix}.Z"));
        if r.abs() < 1e-6 && g.abs() < 1e-6 && b.abs() < 1e-6 {
            return None;
        }
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let cr = r - y;
        let cg = g - y;
        let cb = b - y;
        let cmax = cr.max(cg).max(cb);
        let cmin = cr.min(cg).min(cb);
        let delta = cmax - cmin;
        let hue_deg = if delta < 1e-6 {
            0.0
        } else if (cmax - cr).abs() < 1e-9 {
            60.0 * (((cg - cb) / delta).rem_euclid(6.0))
        } else if (cmax - cg).abs() < 1e-9 {
            60.0 * (((cb - cr) / delta) + 2.0)
        } else {
            60.0 * (((cr - cg) / delta) + 4.0)
        };
        let w = ColorWheel {
            hue_deg: hue_deg.rem_euclid(360.0),
            luma: (0.5 + y * 0.5).clamp(0.0, 1.0),
            saturation: delta.clamp(0.0, 1.0),
        };
        (!w.is_neutral()).then_some(w)
    };
    if data.shadows_wheel.is_none() {
        data.shadows_wheel = to_wheel("Shadows");
    }
    if data.midtones_wheel.is_none() {
        data.midtones_wheel = to_wheel("Midtones");
    }
    if data.highlights_wheel.is_none() {
        data.highlights_wheel = to_wheel("Highlights");
    }
}

pub(crate) fn parse_keyframe_scalar(raw: &str) -> Option<f64> {
    let part = raw.split(',').nth(1).unwrap_or(raw).trim();
    part.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_earliest_keyframe_scalar(raw: &str) -> Option<f64> {
    let mut best: Option<(i64, f64)> = None;
    for seg in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let mut parts = seg.split(',');
        let Some(tick) = parts.next().and_then(|s| s.trim().parse::<i64>().ok()) else {
            continue;
        };
        let Some(val) = parts
            .next()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        if best.is_none_or(|(bt, _)| tick < bt) {
            best = Some((tick, val));
        }
    }
    best.map(|(_, v)| v)
}

fn parse_earliest_keyframe_bool(raw: &str) -> Option<bool> {
    let mut best: Option<(i64, bool)> = None;
    for seg in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let mut parts = seg.split(',');
        let Some(tick) = parts.next().and_then(|s| s.trim().parse::<i64>().ok()) else {
            continue;
        };
        let Some(part) = parts.next().map(str::trim) else {
            continue;
        };
        let val = if part.eq_ignore_ascii_case("true") {
            true
        } else if part.eq_ignore_ascii_case("false") {
            false
        } else {
            continue;
        };
        if best.is_none_or(|(bt, _)| tick < bt) {
            best = Some((tick, val));
        }
    }
    best.map(|(_, v)| v)
}

pub(crate) fn parse_keyframe_bool(raw: &str) -> Option<bool> {
    let part = raw.split(',').nth(1).unwrap_or(raw).trim();
    if part.eq_ignore_ascii_case("true") {
        Some(true)
    } else if part.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn child_text(node: Node<'_, '_>, tag: &str) -> Option<String> {
    node.children()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .map(|s| s.to_string())
}

pub(crate) fn nested_text(node: Node<'_, '_>, path: &[&str]) -> Option<String> {
    let mut cur = node;
    for &seg in path {
        cur = cur.children().find(|n| n.has_tag_name(seg))?;
    }
    cur.text().map(|s| s.to_string())
}

pub(crate) fn find_descendant<'a, 'input>(
    node: Node<'a, 'input>,
    tag: &str,
) -> Option<Node<'a, 'input>> {
    node.descendants().find(|n| n.has_tag_name(tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_wheels_param47_roundtrips() {
        let sh = ColorWheel {
            hue_deg: 170.52,
            luma: 0.5295,
            saturation: 0.1019,
        };
        let mid = ColorWheel {
            hue_deg: 163.11,
            luma: 0.4670,
            saturation: 0.2829,
        };
        let hi = ColorWheel {
            hue_deg: 231.83,
            luma: 0.4204,
            saturation: 0.2627,
        };
        let b64 = encode_color_wheels_param47(Some(sh), Some(mid), Some(hi));
        let [d_sh, d_mid, d_hi] = decode_color_wheels_param47(&b64).expect("decode param 47");
        assert!((d_sh.hue_deg - sh.hue_deg).abs() < 1e-9);
        assert!((d_sh.luma - sh.luma).abs() < 1e-9);
        assert!((d_sh.saturation - sh.saturation).abs() < 1e-9);
        assert!((d_mid.hue_deg - mid.hue_deg).abs() < 1e-9);
        assert!((d_mid.luma - mid.luma).abs() < 1e-9);
        assert!((d_mid.saturation - mid.saturation).abs() < 1e-9);
        assert!((d_hi.hue_deg - hi.hue_deg).abs() < 1e-9);
        assert!((d_hi.luma - hi.luma).abs() < 1e-9);
        assert!((d_hi.saturation - hi.saturation).abs() < 1e-9);
    }

    #[test]
    fn respects_section_enable_toggles() {
        let wheels_b64 = encode_color_wheels_param47(
            Some(ColorWheel {
                hue_deg: 300.0,
                luma: 0.44,
                saturation: 0.25,
            }),
            None,
            None,
        );
        let xml = format!(
            r#"<Root>
                <VideoComponentParam ObjectID="p3"><ParameterID>3</ParameterID><Name> </Name><StartKeyframe>0,false</StartKeyframe></VideoComponentParam>
                <VideoComponentParam ObjectID="p7"><ParameterID>7</ParameterID><Name>Temperature</Name><StartKeyframe>0,15.0</StartKeyframe></VideoComponentParam>
                <VideoComponentParam ObjectID="p46"><ParameterID>46</ParameterID><Name> </Name><StartKeyframe>0,true</StartKeyframe></VideoComponentParam>
                <ArbVideoComponentParam ObjectID="p47"><ParameterID>47</ParameterID><Name> </Name><StartKeyframeValue>{wheels_b64}</StartKeyframeValue></ArbVideoComponentParam>
                <VideoFilterComponent ObjectID="c1">
                    <MatchName>AE.ADBE Lumetri</MatchName>
                    <Component><DisplayName>Lumetri Color</DisplayName><Params>
                        <Param ObjectRef="p3"/><Param ObjectRef="p7"/>
                        <Param ObjectRef="p46"/><Param ObjectRef="p47"/>
                    </Params></Component>
                </VideoFilterComponent>
            </Root>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let mut by_id = HashMap::new();
        for n in doc.descendants() {
            if let Some(id) = n.attribute("ObjectID") {
                by_id.insert(id, n);
            }
        }
        let parsed = parse_lumetri_component(by_id["c1"], 0, &by_id);
        // Basic Correction was disabled (pid 3 = false), Color Wheels was enabled (pid 46 = true)
        assert!(parsed.temperature.is_none());
        let sw = parsed.shadows_wheel.expect("shadows wheel parsed");
        assert!((sw.hue_deg - 300.0).abs() < 1e-6);
        assert!((sw.luma - 0.44).abs() < 1e-6);
        assert!((sw.saturation - 0.25).abs() < 1e-6);
    }

    #[test]
    fn rgb_and_hue_sat_curves_roundtrip() {
        let orig_rgb = ColorCurves {
            luma: vec![
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.25, y: 0.18 },
                ColorCurvePoint { x: 0.75, y: 0.82 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            red: vec![
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.5, y: 0.56 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            green: Vec::new(), // identity channel should decode back as empty
            blue: vec![
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.5, y: 0.43 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
        };
        let b64_rgb = encode_rgb_curves_param39(&orig_rgb);
        let raw_rgb = base64::engine::general_purpose::STANDARD
            .decode(&b64_rgb)
            .unwrap();
        assert_eq!(raw_rgb.len(), 2080);
        let dec_rgb = decode_rgb_curves_param39(&raw_rgb).unwrap();
        assert_eq!(dec_rgb.luma.len(), 4);
        assert!((dec_rgb.luma[1].y - 0.18).abs() < 1e-9);
        assert_eq!(dec_rgb.red.len(), 3);
        assert!(dec_rgb.green.is_empty());
        assert_eq!(dec_rgb.blue.len(), 3);

        let hvs_pts = vec![
            ColorCurvePoint { x: 0.15, y: 0.22 },
            ColorCurvePoint { x: 0.65, y: -0.35 },
        ];
        let b64_hvs = encode_hue_sat_curve_520(3, &hvs_pts);
        let raw_hvs = base64::engine::general_purpose::STANDARD
            .decode(&b64_hvs)
            .unwrap();
        assert_eq!(raw_hvs.len(), 520);
        let dec_hvs = decode_hue_sat_curve_520(&raw_hvs);
        assert_eq!(dec_hvs, hvs_pts);
    }
}
