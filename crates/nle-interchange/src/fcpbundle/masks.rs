use super::bplist::PlistValue;
use super::graph::EventGraph;
use nle_core::{
    AiMaskKind, EffectParameter, MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer,
};
use roxmltree::Document;
use std::collections::HashMap;

pub(super) struct BundleTrackerTrack {
    pub(super) input_w: f64,
    pub(super) input_h: f64,
    pub(super) radius_x: f64,
    pub(super) radius_y: f64,
    pub(super) keyframes: Vec<MaskKeyframe>,
}

pub(super) fn parse_ozml_rational_time_sec(s: &str) -> Option<f64> {
    let mut parts = s.split_whitespace();
    let num: f64 = parts.next()?.parse().ok()?;
    let den: f64 = parts.next()?.parse().ok()?;
    if num.is_finite() && den.is_finite() && den.abs() > 1e-9 {
        let q = num / den;
        q.is_finite().then_some(q)
    } else {
        None
    }
}

pub(super) fn parse_ozml_curve_value_and_kfs(
    param: roxmltree::Node<'_, '_>,
) -> (Option<f64>, Vec<(f64, f64)>) {
    let Some(curve) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("curve"))
    else {
        return (None, Vec::new());
    };
    let static_val = curve
        .attribute("value")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite());
    let mut kfs = Vec::new();
    for kp in curve
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keypoint"))
    {
        let t = kp
            .children()
            .find(|n| n.is_element() && n.has_tag_name("time"))
            .and_then(|n| n.text())
            .and_then(parse_ozml_rational_time_sec);
        let v = kp
            .children()
            .find(|n| n.is_element() && n.has_tag_name("value"))
            .and_then(|n| n.text())
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite());
        if let (Some(ts), Some(val)) = (t, v) {
            kfs.push((ts, val));
        }
    }
    kfs.sort_by(|a, b| a.0.total_cmp(&b.0));
    (static_val, kfs)
}

pub(super) fn sample_ozml_curve(kfs: &[(f64, f64)], t: f64, default: f64) -> f64 {
    if kfs.is_empty() {
        return default;
    }
    if t <= kfs[0].0 {
        return kfs[0].1;
    }
    if t >= kfs[kfs.len() - 1].0 {
        return kfs[kfs.len() - 1].1;
    }
    for w in kfs.windows(2) {
        if t >= w[0].0 && t <= w[1].0 {
            let dt = w[1].0 - w[0].0;
            if dt <= 1e-9 {
                return w[0].1;
            }
            let a = (t - w[0].0) / dt;
            return w[0].1 + (w[1].1 - w[0].1) * a;
        }
    }
    kfs[0].1
}

struct ParsedShapeMaskOzml {
    input_w: f64,
    input_h: f64,
    rad_x: f64,
    rad_y: f64,
    curvature: f64,
    feather_px: f64,
    pos_x: f64,
    pos_y: f64,
    rot_rad: f64,
    scale_x: f64,
    scale_y: f64,
    invert: bool,
    keyframes: Vec<MaskKeyframe>,
}

/// Parse an FCP `FFImprovedEllipseMask` or `FFTrackerShapeMask` OZML `channelData` XML.
fn parse_fcp_shape_mask_ozml(
    xml_bytes: &[u8],
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
) -> ParsedShapeMaskOzml {
    let mut input_w = seq_width.max(1) as f64;
    let mut input_h = seq_height.max(1) as f64;
    let mut rad_x = input_h * 0.25;
    let mut rad_y = input_h * 0.25;
    let mut curvature = 1.0;
    let mut feather_px = 0.0;
    let mut invert = false;
    let mut pos_x = 0.0;
    let mut pos_y = 0.0;
    let mut rot_rad = 0.0;
    let mut scale_x = 1.0;
    let mut scale_y = 1.0;

    let mut pos_x_kfs = Vec::new();
    let mut pos_y_kfs = Vec::new();
    let mut rot_kfs = Vec::new();
    let mut scale_x_kfs = Vec::new();
    let mut scale_y_kfs = Vec::new();

    let xml = String::from_utf8_lossy(xml_bytes);
    if let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml)
        && let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
    {
        // Only walk direct children under the root mask parameter (skip nested "Tracking Data")
        for param in doc
            .descendants()
            .filter(|n| n.is_element() && n.has_tag_name("parameter"))
        {
            // Skip everything inside "Tracking Data"
            let in_tracking_data = param
                .ancestors()
                .any(|a| a.attribute("name") == Some("Tracking Data"));
            if in_tracking_data {
                continue;
            }
            let pname = param.attribute("name").unwrap_or("");
            let parent_name = param
                .parent()
                .and_then(|p| p.attribute("name"))
                .unwrap_or("");
            let grand_name = param
                .parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.attribute("name"))
                .unwrap_or("");
            let (val, kfs) = parse_ozml_curve_value_and_kfs(param);
            match (grand_name, parent_name, pname) {
                (_, _, "Invert Mask") => {
                    if let Some(v) = val {
                        invert = v.abs() > 0.5;
                    }
                }
                (_, _, "Curvature") => {
                    if let Some(v) = val {
                        curvature = v;
                    }
                }
                (_, _, "Feather") => {
                    if let Some(v) = val {
                        feather_px = v.max(0.0);
                    }
                }
                (_, "Input Size", "X") => {
                    if let Some(v) = val.filter(|&v| v > 1.0) {
                        input_w = v;
                    }
                }
                (_, "Input Size", "Y") => {
                    if let Some(v) = val.filter(|&v| v > 1.0) {
                        input_h = v;
                    }
                }
                (_, "Radius", "X") => {
                    if let Some(v) = val {
                        rad_x = v.max(1.0);
                    }
                }
                (_, "Radius", "Y") => {
                    if let Some(v) = val {
                        rad_y = v.max(1.0);
                    }
                }
                ("Transforms", "Position", "X") => {
                    if let Some(v) = val {
                        pos_x = v;
                    }
                    if !kfs.is_empty() {
                        pos_x_kfs = kfs;
                    }
                }
                ("Transforms", "Position", "Y") => {
                    if let Some(v) = val {
                        pos_y = v;
                    }
                    if !kfs.is_empty() {
                        pos_y_kfs = kfs;
                    }
                }
                (_, "Transforms", "Rotation") => {
                    if let Some(v) = val {
                        rot_rad = v;
                    }
                    if !kfs.is_empty() {
                        rot_kfs = kfs;
                    }
                }
                ("Transforms", "Scale", "X") => {
                    if let Some(v) = val {
                        scale_x = v;
                    }
                    if !kfs.is_empty() {
                        scale_x_kfs = kfs;
                    }
                }
                ("Transforms", "Scale", "Y") => {
                    if let Some(v) = val {
                        scale_y = v;
                    }
                    if !kfs.is_empty() {
                        scale_y_kfs = kfs;
                    }
                }
                _ => {}
            }
        }
    }

    let mut times: Vec<f64> = Vec::new();
    for (t, _) in pos_x_kfs
        .iter()
        .chain(pos_y_kfs.iter())
        .chain(rot_kfs.iter())
        .chain(scale_x_kfs.iter())
        .chain(scale_y_kfs.iter())
    {
        times.push(*t);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let mut keyframes = Vec::new();
    if times.len() > 1 {
        let max_t = times.last().copied().unwrap_or(0.0);
        let is_clip_abs = clip_start_sec > 1e-3 && max_t >= clip_start_sec - 1e-3;
        let base_t = if is_clip_abs { clip_start_sec } else { 0.0 };
        let mut effective_times: Vec<f64> = Vec::with_capacity(times.len() + 1);
        if is_clip_abs {
            let has_before = times.iter().any(|&t| t < base_t - 1e-3);
            let has_at_base = times.iter().any(|&t| (t - base_t).abs() <= 1e-3);
            if has_before && !has_at_base {
                effective_times.push(base_t);
            }
            for t in times {
                if t >= base_t - 1e-3 {
                    effective_times.push(t);
                }
            }
        } else {
            effective_times = times;
        }
        for t in effective_times {
            let px = sample_ozml_curve(&pos_x_kfs, t, pos_x);
            let py = sample_ozml_curve(&pos_y_kfs, t, pos_y);
            let sx = sample_ozml_curve(&scale_x_kfs, t, scale_x);
            let sy = sample_ozml_curve(&scale_y_kfs, t, scale_y);
            let rr = sample_ozml_curve(&rot_kfs, t, rot_rad);
            keyframes.push(MaskKeyframe {
                time_sec: (t - base_t).max(0.0),
                center_x: 0.5 + px / input_w,
                center_y: 0.5 - py / input_h,
                radius_x: ((rad_x * sx).abs() / input_w).max(1e-4),
                radius_y: ((rad_y * sy).abs() / input_h).max(1e-4),
                rotation_deg: -rr.to_degrees(),
                feather: Some((feather_px / input_w).clamp(0.0, 0.5)),
                homography: None,
            });
        }
    }

    ParsedShapeMaskOzml {
        input_w,
        input_h,
        rad_x,
        rad_y,
        curvature,
        feather_px,
        pos_x,
        pos_y,
        rot_rad,
        scale_x,
        scale_y,
        invert,
        keyframes,
    }
}

pub(super) fn parse_ozml_motion_effect_values(graph: &EventGraph, fx_pk: i64) -> Vec<EffectParameter> {
    let mut params = Vec::new();
    for val_pk in graph.named_child_items(fx_pk, "effectValues") {
        let Some(vnode) = graph.nodes.get(&val_pk) else {
            continue;
        };
        if vnode.ztype != "FFMotionEffectValue" {
            continue;
        }
        let Some(vpl) = vnode.plist.as_ref() else {
            continue;
        };
        let Some(xml_bytes) = vpl.get("data").and_then(PlistValue::as_bytes) else {
            continue;
        };
        let xml = String::from_utf8_lossy(xml_bytes);
        let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
            continue;
        };
        let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
            continue;
        };
        for p in doc
            .descendants()
            .filter(|n| n.is_element() && n.has_tag_name("parameter"))
        {
            let pname = p.attribute("name").unwrap_or("").trim();
            if pname.is_empty() {
                continue;
            }
            let (val, kfs) = parse_ozml_curve_value_and_kfs(p);
            if let Some(v) = val {
                params.push(EffectParameter {
                    id: p.attribute("id").unwrap_or(pname).to_string(),
                    name: pname.to_string(),
                    value: format!("{v:.6}"),
                    is_animated: kfs.len() > 1,
                });
            }
        }
    }
    params
}

pub(super) fn collect_bundle_trackers(
    graph: &EventGraph,
    stack_pks: &[i64],
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
) -> HashMap<String, BundleTrackerTrack> {
    let mut trackers = HashMap::new();
    for &spk in stack_pks {
        let mut fx_pks = graph.named_child_items(spk, "intrinsicEffects");
        fx_pks.extend(graph.named_child_items(spk, "effects"));
        for fx_pk in fx_pks {
            let Some(node) = graph.nodes.get(&fx_pk) else {
                continue;
            };
            if node.ztype != "FFVideoTrackerEffect" {
                continue;
            }
            for mask_pk in graph.named_child_items(fx_pk, "masks") {
                let Some(mnode) = graph.nodes.get(&mask_pk) else {
                    continue;
                };
                if mnode.ztype != "FFTrackerShapeMask" {
                    continue;
                }
                let Some(mpl) = mnode.plist.as_ref() else {
                    continue;
                };
                let Some(uid) = mpl
                    .get("trackerUID")
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let Some(xml_bytes) = mpl.get("channelData").and_then(PlistValue::as_bytes) else {
                    continue;
                };
                let parsed =
                    parse_fcp_shape_mask_ozml(xml_bytes, seq_width, seq_height, clip_start_sec);
                trackers.insert(
                    uid.to_string(),
                    BundleTrackerTrack {
                        input_w: parsed.input_w,
                        input_h: parsed.input_h,
                        radius_x: parsed.rad_x,
                        radius_y: parsed.rad_y,
                        keyframes: parsed.keyframes,
                    },
                );
            }
        }
    }
    trackers
}

pub(super) fn parse_bundle_mask_node(
    graph: &EventGraph,
    mask_pk: i64,
    trackers: &HashMap<String, BundleTrackerTrack>,
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
) -> Option<MaskLayer> {
    let node = graph.nodes.get(&mask_pk)?;
    let pl = node.plist.as_ref()?;
    let display_name = pl
        .get("displayName")
        .and_then(PlistValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mask")
        .to_string();
    let blend_mode = match pl
        .get("blendMode")
        .and_then(PlistValue::as_i64)
        .unwrap_or(0)
    {
        1 => MaskBlendMode::Subtract,
        2 => MaskBlendMode::Intersect,
        _ => MaskBlendMode::Add,
    };

    match node.ztype.as_str() {
        "FFImprovedEllipseMask" => {
            let xml_bytes = pl.get("channelData").and_then(PlistValue::as_bytes)?;
            let ParsedShapeMaskOzml {
                mut input_w,
                mut input_h,
                mut rad_x,
                mut rad_y,
                curvature,
                feather_px,
                pos_x,
                pos_y,
                rot_rad,
                scale_x,
                scale_y,
                invert,
                mut keyframes,
            } = parse_fcp_shape_mask_ozml(xml_bytes, seq_width, seq_height, clip_start_sec);

            if let Some(tuid) = pl
                .get("connectedTrackerUID")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                && let Some(tr) = trackers.get(tuid)
                && !tr.keyframes.is_empty()
            {
                input_w = tr.input_w;
                input_h = tr.input_h;
                rad_x = tr.radius_x;
                rad_y = tr.radius_y;
                keyframes = tr.keyframes.clone();
            }

            let feather = (feather_px / input_w.max(1.0)).clamp(0.0, 0.5);
            let (cx, cy, rx, ry, rot_deg) = if let Some(k0) = keyframes.first() {
                (
                    k0.center_x,
                    k0.center_y,
                    k0.radius_x,
                    k0.radius_y,
                    k0.rotation_deg,
                )
            } else {
                (
                    0.5 + pos_x / input_w,
                    0.5 - pos_y / input_h,
                    ((rad_x * scale_x).abs() / input_w).max(1e-4),
                    ((rad_y * scale_y).abs() / input_h).max(1e-4),
                    -rot_rad.to_degrees(),
                )
            };

            let geometry = if curvature >= 0.5 {
                MaskGeometry::Ellipse {
                    center_x: cx,
                    center_y: cy,
                    radius_x: rx,
                    radius_y: ry,
                    rotation_deg: rot_deg,
                }
            } else {
                // Convert rotated rectangle (cx, cy, rx, ry, rot_deg) -> 4 normalized corners [TL, TR, BR, BL]
                let rad = rot_deg.to_radians();
                let (sin_r, cos_r) = rad.sin_cos();
                let rot_corner = |dx_n: f64, dy_n: f64| -> (f64, f64) {
                    let px = dx_n * input_w;
                    let py = dy_n * input_h;
                    let rpx = px * cos_r - py * sin_r;
                    let rpy = px * sin_r + py * cos_r;
                    (cx + rpx / input_w, cy + rpy / input_h)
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

            Some(MaskLayer {
                name: display_name,
                blend_mode,
                inverted: invert,
                enabled: true,
                opacity: 100.0,
                feather,
                expansion: 0.0,
                geometry,
                keyframes,
            })
        }
        "FFSegmentationMask" => Some(MaskLayer {
            name: display_name,
            blend_mode,
            inverted: false,
            enabled: true,
            opacity: 100.0,
            feather: 0.0,
            expansion: 0.0,
            geometry: MaskGeometry::AiMask {
                ai_kind: AiMaskKind::MagneticMask,
                prompts: Vec::new(),
                subject_hint: None,
            },
            keyframes: Vec::new(),
        }),
        "FFSemanticMask" => {
            let mut subject_hint = None;
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                let xml = String::from_utf8_lossy(xml_bytes);
                if let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml)
                    && let Ok(doc) =
                        Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
                {
                    for p in doc
                        .descendants()
                        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
                    {
                        if p.attribute("name") == Some("Type") {
                            let (val, _) = parse_ozml_curve_value_and_kfs(p);
                            if let Some(code) = val.map(|v| v.round() as i64) {
                                subject_hint = Some(match code {
                                    10 => "Person".to_string(),
                                    other => format!("Subject Type {other}"),
                                });
                            }
                        }
                    }
                }
            }
            Some(MaskLayer {
                name: display_name,
                blend_mode,
                inverted: false,
                enabled: true,
                opacity: 100.0,
                feather: 0.0,
                expansion: 0.0,
                geometry: MaskGeometry::AiMask {
                    ai_kind: AiMaskKind::AutoMask,
                    prompts: Vec::new(),
                    subject_hint,
                },
                keyframes: Vec::new(),
            })
        }
        _ => None,
    }
}

