use super::keyframes::{
    PremiereKeyframeCtx, parse_premiere_point_keyframes, parse_premiere_scalar_keyframes,
};
use super::sequences::decode_formatted_text_node_with_box;
use base64::Engine as _;
use crate::lumetri::{child_text, find_descendant, parse_keyframe_bool, parse_keyframe_scalar};
use nle_core::{
    EffectCategory, EffectParameter, MotionTransform, PointKeyframe, ScalarKeyframe,
    SolidColorData, TextStyle, TrackKind,
};
use roxmltree::Node;
use std::collections::HashMap;

/// Extract Essential Graphics text and styling from a Premiere `AE.ADBE Text` component:
/// - `ParameterID = 1` (`Source Text`, `ArbVideoComponentParam` FlatBuffer)
/// - `ParameterID = 3` (`Position`, `PointComponentParam` normalized `[0..1]`)
pub(super) fn parse_premiere_text_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
    seq_w: u32,
    seq_h: u32,
) -> Option<(String, TextStyle)> {
    let params_el = find_descendant(component, "Params")?;
    let mut text = String::new();
    let mut style = TextStyle::default();
    let mut box_dims: Option<(f64, f64)> = None;
    let mut raw_pos: Option<(f64, f64)> = None;
    let mut decoded_source = false;

    for pref in params_el.children().filter(|n| n.has_tag_name("Param")) {
        let Some(p) = pref
            .attribute("ObjectRef")
            .and_then(|id| by_id.get(id).copied())
        else {
            continue;
        };
        let pid = find_descendant(p, "ParameterID")
            .and_then(|n| n.text())
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(-1);
        let pname = find_descendant(p, "Name")
            .and_then(|n| n.text())
            .unwrap_or("");
        if pid == 1 || pname.eq_ignore_ascii_case("Source Text") {
            if let Some(skv) = find_descendant(p, "StartKeyframeValue")
                && let Some(decoded) = decode_formatted_text_node_with_box(skv, arb_hash_index)
            {
                text = decoded.text;
                style = decoded.style;
                box_dims = decoded.box_dims;
                decoded_source = true;
            }
        } else if (pid == 3 || pname.eq_ignore_ascii_case("Position"))
            && let Some(sk) = find_descendant(p, "StartKeyframe").and_then(|n| n.text())
        {
            let parts: Vec<&str> = sk.split(',').collect();
            if let Some(val_str) = parts.get(1)
                && let Some((xs, ys)) = val_str.split_once(':')
                && let (Ok(x), Ok(y)) = (xs.trim().parse::<f64>(), ys.trim().parse::<f64>())
                && x.is_finite()
                && y.is_finite()
            {
                raw_pos = Some((x, y));
            }
        }
    }

    if let Some((x, y)) = raw_pos {
        let (cx, cy) = if let Some((bw, bh)) = box_dims {
            (
                x + bw / (2.0 * (seq_w.max(1) as f64)),
                y + bh / (2.0 * (seq_h.max(1) as f64)),
            )
        } else {
            (x, y)
        };
        style.position_x = Some(cx.clamp(0.0, 1.0));
        style.position_y = Some(cy.clamp(0.0, 1.0));
    }

    if !decoded_source {
        let inst = find_descendant(component, "InstanceName")
            .and_then(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        text = inst.to_string();
    }

    Some((text, style))
}

/// Decode Premiere Pro 2026 Color Matte (`'COLR'` / `1129270354`) `<ImporterPrefs>` 8-byte payload:
/// `[R, G, B, 0x00, 0x01, 0x00, 0x00, 0x00]` (confirmed against live Premiere Pro 2026 `#AD1A1A`).
pub(super) fn decode_premiere_color_matte(
    media: Node<'_, '_>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> Option<SolidColorData> {
    let prefs = media.children().find(|n| n.has_tag_name("ImporterPrefs"))?;
    let compact: String = prefs
        .text()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes: Vec<u8> = if !compact.is_empty() {
        base64::engine::general_purpose::STANDARD
            .decode(&compact)
            .ok()?
    } else {
        let hash = prefs.attribute("BinaryHash").map(str::trim)?;
        arb_hash_index.get(hash)?.clone()
    };
    if bytes.len() < 3 {
        return None;
    }
    Some(SolidColorData {
        color_rgb: [bytes[0], bytes[1], bytes[2]],
        alpha: 1.0,
    })
}

pub(super) fn parse_motion_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    motion: &mut MotionTransform,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let mut scale_h: Option<f64> = None;
    let mut scale_w: Option<f64> = None;
    let mut uniform_scale: Option<bool> = None;
    let mut scale_h_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut scale_w_kfs: Vec<ScalarKeyframe> = Vec::new();

    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        let is_tv = child_text(p, "IsTimeVarying")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if is_tv || !raw_kf.trim().is_empty() {
            motion.has_keyframes = true;
        }

        // Parse animated keyframes for Position, Scale, Scale Width, Rotation, Anchor Point, Crop
        let mut parsed_from_kf = false;
        if !raw_kf.trim().is_empty() {
            match pid.as_str() {
                "1" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: -(kf.y - 0.5),
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.position_x = first.x;
                        motion.position_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.position_keyframes = kfs;
                    }
                }
                "2" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_h = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_h_kfs = kfs;
                    }
                }
                "3" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_w = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_w_kfs = kfs;
                    }
                }
                "5" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        motion.rotation = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.rotation_keyframes = kfs;
                    }
                }
                "6" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: kf.y - 0.5,
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.anchor_x = first.x;
                        motion.anchor_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.anchor_keyframes = kfs;
                    }
                }
                "8" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_left = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_left_keyframes = kfs;
                    }
                }
                "9" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_top = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_top_keyframes = kfs;
                    }
                }
                "10" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_right = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_right_keyframes = kfs;
                    }
                }
                "11" => {
                    let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    for kf in &mut kfs {
                        kf.value = kf.value.clamp(0.0, 100.0);
                    }
                    if let Some(first) = kfs.first() {
                        motion.crop_bottom = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.crop_bottom_keyframes = kfs;
                    }
                }
                _ => {}
            }
        }
        if parsed_from_kf {
            continue;
        }

        let Some(start_raw) = child_text(p, "StartKeyframe") else {
            continue;
        };
        let val_part = start_raw.split(',').nth(1).unwrap_or("").trim();
        match pid.as_str() {
            "1" => {
                if motion.position_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.position_x = coords[0] - 0.5;
                        motion.position_y = -(coords[1] - 0.5);
                    }
                }
            }
            "2" => {
                if scale_h.is_none()
                    && let Some(s) = parse_keyframe_scalar(&start_raw)
                {
                    scale_h = Some(s);
                }
            }
            "3" => {
                if scale_w.is_none()
                    && let Some(sw) = parse_keyframe_scalar(&start_raw)
                {
                    scale_w = Some(sw);
                }
            }
            "4" => {
                if let Some(u) = parse_keyframe_bool(&start_raw) {
                    uniform_scale = Some(u);
                }
            }
            "5" => {
                if motion.rotation_keyframes.is_empty()
                    && let Some(r) = parse_keyframe_scalar(&start_raw)
                {
                    motion.rotation = r;
                }
            }
            "6" => {
                if motion.anchor_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.anchor_x = coords[0] - 0.5;
                        motion.anchor_y = coords[1] - 0.5;
                    }
                }
            }
            "8" => {
                if motion.crop_left_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_left = v;
                }
            }
            "9" => {
                if motion.crop_top_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_top = v;
                }
            }
            "10" => {
                if motion.crop_right_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_right = v;
                }
            }
            "11" => {
                if motion.crop_bottom_keyframes.is_empty()
                    && let Some(v) = parse_keyframe_scalar(&start_raw)
                {
                    motion.crop_bottom = v;
                }
            }
            _ => {}
        }
    }

    if uniform_scale == Some(false) {
        let sx = scale_w.or(scale_h).unwrap_or(motion.scale);
        let sy = scale_h.unwrap_or(sx);
        motion.scale = sx;
        if (sx - sy).abs() > 1e-4 || !scale_w_kfs.is_empty() || !scale_h_kfs.is_empty() {
            motion.scale_y = Some(sy);
        } else {
            motion.scale_y = None;
        }
        if !scale_w_kfs.is_empty() {
            motion.scale_keyframes = scale_w_kfs;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_y_keyframes = scale_h_kfs;
        }
    } else {
        if let Some(s) = scale_h {
            motion.scale = s;
            motion.scale_y = None;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_keyframes = scale_h_kfs;
        }
    }
}

/// Parse Premiere Pro's Crop effect (`AE.ADBE AECrop` / `AE.ADBE Crop`) into `MotionTransform`:
/// `1` = Left (%), `2` = Top (%), `3` = Right (%), `4` = Bottom (%), `5` = Zoom (bool),
/// `6` = Edge Feather. Returns `false` if `Zoom` is enabled so it falls back to effect mapping.
pub(super) fn parse_ae_crop_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    motion: &mut MotionTransform,
) -> bool {
    let Some(params) = find_descendant(component, "Params") else {
        return true;
    };
    let mut left_val: Option<f64> = None;
    let mut top_val: Option<f64> = None;
    let mut right_val: Option<f64> = None;
    let mut bottom_val: Option<f64> = None;
    let mut feather_val: Option<f64> = None;
    let mut left_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut top_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut right_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut bottom_kfs: Vec<ScalarKeyframe> = Vec::new();

    for pref in params.children().filter(|n| n.has_tag_name("Param")) {
        let Some(p) = pref.attribute("ObjectRef").and_then(|id| by_id.get(id)).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        if pid == "5" {
            if let Some(raw) = child_text(p, "StartKeyframe")
                && parse_keyframe_bool(&raw) == Some(true)
            {
                return false;
            }
            continue;
        }
        if pid == "6" {
            if let Some(start_raw) = child_text(p, "StartKeyframe")
                && let Some(v) = parse_keyframe_scalar(&start_raw)
                && v.is_finite()
                && v > 1e-4
            {
                feather_val = Some(v);
            }
            continue;
        }
        if !matches!(pid.as_str(), "1" | "2" | "3" | "4") {
            continue;
        }
        if let Some(raw_kf) = child_text(p, "Keyframes").filter(|s| !s.trim().is_empty()) {
            let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
            for kf in &mut kfs {
                kf.value = kf.value.clamp(0.0, 100.0);
            }
            if let Some(first) = kfs.first() {
                match pid.as_str() {
                    "1" => {
                        left_val = Some(first.value);
                        if kfs.len() > 1 {
                            left_kfs = kfs;
                        }
                    }
                    "2" => {
                        top_val = Some(first.value);
                        if kfs.len() > 1 {
                            top_kfs = kfs;
                        }
                    }
                    "3" => {
                        right_val = Some(first.value);
                        if kfs.len() > 1 {
                            right_kfs = kfs;
                        }
                    }
                    "4" => {
                        bottom_val = Some(first.value);
                        if kfs.len() > 1 {
                            bottom_kfs = kfs;
                        }
                    }
                    _ => {}
                }
                continue;
            }
        }
        if let Some(start_raw) = child_text(p, "StartKeyframe")
            && let Some(v) = parse_keyframe_scalar(&start_raw)
        {
            let v = v.clamp(0.0, 100.0);
            match pid.as_str() {
                "1" => left_val = Some(v),
                "2" => top_val = Some(v),
                "3" => right_val = Some(v),
                "4" => bottom_val = Some(v),
                _ => {}
            }
        }
    }

    if let Some(v) = left_val.filter(|v| *v > 1e-4) {
        motion.crop_left = motion.crop_left.max(v);
    }
    if let Some(v) = top_val.filter(|v| *v > 1e-4) {
        motion.crop_top = motion.crop_top.max(v);
    }
    if let Some(v) = right_val.filter(|v| *v > 1e-4) {
        motion.crop_right = motion.crop_right.max(v);
    }
    if let Some(v) = bottom_val.filter(|v| *v > 1e-4) {
        motion.crop_bottom = motion.crop_bottom.max(v);
    }
    if let Some(v) = feather_val.filter(|v| v.is_finite() && *v > 0.0) {
        motion.crop_softness = -(v.clamp(0.0, 100.0));
    }
    if !left_kfs.is_empty() {
        motion.crop_left_keyframes = left_kfs;
        motion.has_keyframes = true;
    }
    if !top_kfs.is_empty() {
        motion.crop_top_keyframes = top_kfs;
        motion.has_keyframes = true;
    }
    if !right_kfs.is_empty() {
        motion.crop_right_keyframes = right_kfs;
        motion.has_keyframes = true;
    }
    if !bottom_kfs.is_empty() {
        motion.crop_bottom_keyframes = bottom_kfs;
        motion.has_keyframes = true;
    }
    true
}

/// Parse Premiere Pro's Distort -> Transform effect (`AE.ADBE Geometry2`) on Adjustment Layers
/// into `MotionTransform` (plus optional non-100% / animated Opacity):
/// `1` = Anchor Point, `2` = Position, `11` = Uniform Scale (displayed at Index 2),
/// `3` = Scale / Scale Height, `4` = Scale Width, `5` = Skew, `6` = Skew Axis,
/// `7` = Rotation, `8` = Opacity, `9` = Use Composition's Shutter Angle,
/// `10` = Shutter Angle, `12` = Sampling.
pub(super) fn parse_geometry2_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    motion: &mut MotionTransform,
) -> Option<(f64, Vec<ScalarKeyframe>)> {
    let params_sec = find_descendant(component, "Params")?;
    let mut scale_h: Option<f64> = None;
    let mut scale_w: Option<f64> = None;
    let mut uniform_scale: Option<bool> = None;
    let mut scale_h_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut scale_w_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut geom_opacity: Option<f64> = None;
    let mut geom_opacity_kfs: Vec<ScalarKeyframe> = Vec::new();

    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        let is_tv = child_text(p, "IsTimeVarying")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if is_tv || !raw_kf.trim().is_empty() {
            motion.has_keyframes = true;
        }

        let mut parsed_from_kf = false;
        if !raw_kf.trim().is_empty() {
            match pid.as_str() {
                "1" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: kf.y - 0.5,
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.anchor_x = first.x;
                        motion.anchor_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.anchor_keyframes = kfs;
                    }
                }
                "2" => {
                    let kfs: Vec<PointKeyframe> = parse_premiere_point_keyframes(&raw_kf, ctx)
                        .into_iter()
                        .map(|kf| PointKeyframe {
                            time_sec: kf.time_sec,
                            x: kf.x - 0.5,
                            y: -(kf.y - 0.5),
                            interpolation: kf.interpolation,
                        })
                        .collect();
                    if let Some(first) = kfs.first() {
                        motion.position_x = first.x;
                        motion.position_y = first.y;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.position_keyframes = kfs;
                    }
                }
                "3" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_h = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_h_kfs = kfs;
                    }
                }
                "4" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        scale_w = Some(first.value);
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        scale_w_kfs = kfs;
                    }
                }
                "7" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        motion.rotation = first.value;
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        motion.rotation_keyframes = kfs;
                    }
                }
                "8" => {
                    let kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
                    if let Some(first) = kfs.first() {
                        geom_opacity = Some(first.value.clamp(0.0, 100.0));
                        parsed_from_kf = true;
                    }
                    if kfs.len() > 1 {
                        geom_opacity_kfs = kfs;
                    }
                }
                _ => {}
            }
        }
        if parsed_from_kf {
            continue;
        }
        let Some(start_raw) = child_text(p, "StartKeyframe") else {
            continue;
        };
        let val_part = start_raw.split(',').nth(1).unwrap_or("").trim();
        match pid.as_str() {
            "1" => {
                if motion.anchor_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.anchor_x = coords[0] - 0.5;
                        motion.anchor_y = coords[1] - 0.5;
                    }
                }
            }
            "2" => {
                if motion.position_keyframes.is_empty() {
                    let coords: Vec<f64> = val_part
                        .split(':')
                        .filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                        .collect();
                    if coords.len() >= 2 {
                        motion.position_x = coords[0] - 0.5;
                        motion.position_y = -(coords[1] - 0.5);
                    }
                }
            }
            "11" => {
                if let Some(u) = parse_keyframe_bool(&start_raw) {
                    uniform_scale = Some(u);
                }
            }
            "3" => {
                if scale_h.is_none()
                    && let Some(s) = parse_keyframe_scalar(&start_raw)
                {
                    scale_h = Some(s);
                }
            }
            "4" => {
                if scale_w.is_none()
                    && let Some(sw) = parse_keyframe_scalar(&start_raw)
                {
                    scale_w = Some(sw);
                }
            }
            "7" => {
                if motion.rotation_keyframes.is_empty()
                    && let Some(r) = parse_keyframe_scalar(&start_raw)
                {
                    motion.rotation = r;
                }
            }
            "8" => {
                if geom_opacity.is_none()
                    && let Some(op) = parse_keyframe_scalar(&start_raw)
                {
                    geom_opacity = Some(op.clamp(0.0, 100.0));
                }
            }
            _ => {}
        }
    }

    if uniform_scale == Some(false) {
        let sx = scale_w.or(scale_h).unwrap_or(motion.scale);
        let sy = scale_h.unwrap_or(sx);
        motion.scale = sx;
        motion.scale_y =
            ((sx - sy).abs() > 1e-4 || !scale_w_kfs.is_empty() || !scale_h_kfs.is_empty())
                .then_some(sy);
        if !scale_w_kfs.is_empty() {
            motion.scale_keyframes = scale_w_kfs;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_y_keyframes = scale_h_kfs;
        }
    } else {
        if let Some(s) = scale_h {
            motion.scale = s;
            motion.scale_y = None;
        }
        if !scale_h_kfs.is_empty() {
            motion.scale_keyframes = scale_h_kfs;
        }
    }

    if !geom_opacity_kfs.is_empty() || geom_opacity.is_some_and(|op| op < 99.999) {
        Some((geom_opacity.unwrap_or(100.0), geom_opacity_kfs))
    } else {
        None
    }
}

pub(super) fn extract_effect_params(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
) -> Vec<EffectParameter> {
    let mut out = Vec::new();
    let Some(params_sec) = find_descendant(component, "Params") else {
        return out;
    };
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let id = child_text(p, "ParameterID").unwrap_or_default();
        let name = child_text(p, "Name").unwrap_or_else(|| format!("Param {id}"));
        let value = child_text(p, "StartKeyframe")
            .and_then(|raw| raw.split(',').nth(1).map(|v| v.trim().to_string()))
            .unwrap_or_default();
        let is_animated = child_text(p, "IsTimeVarying")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
            || child_text(p, "Keyframes")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
        out.push(EffectParameter {
            id,
            name,
            value,
            is_animated,
        });
    }
    out
}

pub(super) fn classify_effect_category(lower_match: &str, kind: TrackKind) -> EffectCategory {
    if kind == TrackKind::Audio {
        return EffectCategory::Audio;
    }
    if lower_match.contains("blur") {
        EffectCategory::Blur
    } else if lower_match.contains("stabiliz") {
        EffectCategory::Stabilization
    } else if lower_match.contains("key") {
        EffectCategory::Keying
    } else if lower_match.contains("crop")
        || lower_match.contains("transform")
        || lower_match.contains("flip")
    {
        EffectCategory::Transform
    } else if lower_match.contains("color")
        || lower_match.contains("tint")
        || lower_match.contains("lumetri")
    {
        EffectCategory::Color
    } else if lower_match.contains("sharpen")
        || lower_match.contains("noise")
        || lower_match.contains("grain")
    {
        EffectCategory::Stylize
    } else if lower_match.contains("pin")
        || lower_match.contains("warp")
        || lower_match.contains("distort")
    {
        EffectCategory::Distort
    } else if lower_match.contains("text")
        || lower_match.contains("graphic")
        || lower_match.contains("mogrt")
    {
        EffectCategory::Title
    } else if lower_match.contains("dissolve") || lower_match.contains("morph") {
        EffectCategory::Transition
    } else {
        EffectCategory::Plugin
    }
}
