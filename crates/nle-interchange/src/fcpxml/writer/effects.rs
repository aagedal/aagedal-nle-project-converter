use super::resources::ResourceRegistry;
use crate::fcpxml::color;
use crate::fcpxml::time::{FcpTime, xml_escape};
use nle_core::{Clip, Rational};

pub(super) const FCP_GAUSSIAN_BLUR_UID: &str =
    ".../Effects.localized/Blur.localized/Gaussian.localized/Gaussian.moef";
pub(super) const FCP_PIXELLATE_UID: &str =
    ".../Effects.localized/Stylize.localized/Pixellate.localized/Pixellate.moef";

#[allow(clippy::too_many_arguments)]
pub(super) fn write_mask_shape_elements(
    active_masks: &[&nle_core::MaskLayer],
    allow_animation: bool,
    local_start: FcpTime,
    seq_fps: Rational,
    frame_width: u32,
    frame_height: u32,
    mpad: &str,
    xml: &mut String,
) {
    let w = frame_width.max(1) as f64;
    let h = frame_height.max(1) as f64;
    let ppad = format!("{mpad}  ");
    let tpad = format!("{mpad}    ");

    for (i, mask) in active_masks.iter().enumerate() {
        let (blend_mode, is_inverted) = mask.normalized_blend_and_invert();
        let blend_str = match blend_mode {
            nle_core::MaskBlendMode::Add => "add",
            nle_core::MaskBlendMode::Subtract => "subtract",
            nle_core::MaskBlendMode::Intersect => "intersect",
        };
        let mname = if mask.name.is_empty() {
            format!("Shape Mask {}", i + 1)
        } else {
            mask.name.clone()
        };
        let (cx, cy, rx, ry, rot_deg) = mask.geometry.bounding_center_and_radii_in_frame(w, h);
        let curvature = match mask.geometry {
            nle_core::MaskGeometry::Ellipse { .. } => "1",
            _ => "0",
        };
        let rad_x_px = (rx * w).max(1.0);
        let rad_y_px = (ry * h).max(1.0);
        let pos_x_px = (cx - 0.5) * w;
        let pos_y_px = (0.5 - cy) * h;
        let rot_fcp = -rot_deg;
        let feather_px = (mask.feather * w).clamp(0.0, w * 0.5);

        xml.push_str(&format!(
            "{mpad}<mask-shape name=\"{}\" blendMode=\"{blend_str}\">\n",
            xml_escape(&mname)
        ));
        if is_inverted {
            xml.push_str(&format!("{ppad}<param name=\"Invert Mask\" value=\"1\"/>\n"));
        }
        xml.push_str(&format!(
            "{ppad}<param name=\"Radius\" key=\"160\" value=\"{rad_x_px:.2} {rad_y_px:.2}\"/>\n"
        ));
        xml.push_str(&format!(
            "{ppad}<param name=\"Curvature\" key=\"159\" value=\"{curvature}\"/>\n"
        ));
        if feather_px > 1e-3 {
            xml.push_str(&format!(
                "{ppad}<param name=\"Feather\" key=\"102\" value=\"{feather_px:.2}\"/>\n"
            ));
        }
        xml.push_str(&format!("{ppad}<param name=\"Transforms\" key=\"200\">\n"));
        if allow_animation && mask.keyframes.len() > 1 {
            let kf_time = |t_sec: f64| -> String {
                let kt = local_start
                    + FcpTime::from_frames(
                        (t_sec.max(0.0) * seq_fps.as_f64().max(1.0)).round() as i64,
                        seq_fps,
                    );
                kt.to_fcpxml_string()
            };
            // Position (key="201")
            xml.push_str(&format!(
                "{tpad}<param name=\"Position\" key=\"201\">\n\
                 {tpad}  <keyframeAnimation>\n"
            ));
            for kf in &mask.keyframes {
                let kx = (kf.center_x - 0.5) * w;
                let ky = (0.5 - kf.center_y) * h;
                xml.push_str(&format!(
                    "{tpad}    <keyframe time=\"{}\" value=\"{kx:.2} {ky:.2}\" interp=\"linear\"/>\n",
                    kf_time(kf.time_sec)
                ));
            }
            xml.push_str(&format!(
                "{tpad}  </keyframeAnimation>\n\
                 {tpad}</param>\n"
            ));

            // Rotation (key="202")
            let rot_varies = mask
                .keyframes
                .iter()
                .any(|kf| (kf.rotation_deg - rot_deg).abs() > 1e-3);
            if rot_varies {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Rotation\" key=\"202\">\n\
                     {tpad}  <keyframeAnimation>\n"
                ));
                for kf in &mask.keyframes {
                    let kr = -kf.rotation_deg;
                    xml.push_str(&format!(
                        "{tpad}    <keyframe time=\"{}\" value=\"{kr:.2}\" curve=\"linear\"/>\n",
                        kf_time(kf.time_sec)
                    ));
                }
                xml.push_str(&format!(
                    "{tpad}  </keyframeAnimation>\n\
                     {tpad}</param>\n"
                ));
            } else if rot_fcp.abs() > 1e-3 {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Rotation\" key=\"202\" value=\"{rot_fcp:.2}\"/>\n"
                ));
            }

            // Scale (key="203")
            let scale_varies = mask.keyframes.iter().any(|kf| {
                let sx = if rx > 1e-6 { kf.radius_x / rx } else { 1.0 };
                let sy = if ry > 1e-6 { kf.radius_y / ry } else { 1.0 };
                (sx - 1.0).abs() > 1e-3 || (sy - 1.0).abs() > 1e-3
            });
            if scale_varies {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Scale\" key=\"203\">\n\
                     {tpad}  <keyframeAnimation>\n"
                ));
                for kf in &mask.keyframes {
                    let sx = if rx > 1e-6 { kf.radius_x / rx } else { 1.0 };
                    let sy = if ry > 1e-6 { kf.radius_y / ry } else { 1.0 };
                    xml.push_str(&format!(
                        "{tpad}    <keyframe time=\"{}\" value=\"{sx:.4} {sy:.4}\" curve=\"linear\"/>\n",
                        kf_time(kf.time_sec)
                    ));
                }
                xml.push_str(&format!(
                    "{tpad}  </keyframeAnimation>\n\
                     {tpad}</param>\n"
                ));
            } else {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Scale\" key=\"203\" value=\"1 1\"/>\n"
                ));
            }
        } else {
            xml.push_str(&format!(
                "{tpad}<param name=\"Position\" key=\"201\" value=\"{pos_x_px:.2} {pos_y_px:.2}\"/>\n"
            ));
            if rot_fcp.abs() > 1e-3 {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Rotation\" key=\"202\" value=\"{rot_fcp:.2}\"/>\n"
                ));
            }
            xml.push_str(&format!(
                "{tpad}<param name=\"Scale\" key=\"203\" value=\"1 1\"/>\n"
            ));
        }
        xml.push_str(&format!("{ppad}</param>\n"));
        xml.push_str(&format!("{mpad}</mask-shape>\n"));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_filter_video_element(
    eff: &nle_core::EffectInstance,
    fx_rid: &str,
    fx_name: &str,
    local_start: FcpTime,
    seq_fps: Rational,
    frame_width: u32,
    frame_height: u32,
    allow_mask_anim: bool,
    pad: &str,
    xml: &mut String,
) {
    let active_masks: Vec<&nle_core::MaskLayer> = eff
        .masks
        .iter()
        .filter(|m| m.enabled && !m.is_ai_mask())
        .collect();

    let emit_inner_filter = |inner_pad: &str, out: &mut String| {
        let lower_uid = extract_fcp_filter_uid(eff)
            .unwrap_or("")
            .to_ascii_lowercase();
        let amount_param = if lower_uid.ends_with("gaussian.moef") {
            eff.parameters.iter().find_map(|p| {
                let n = p.name.trim().to_ascii_lowercase();
                let v: f64 = p.value.trim().parse().ok()?;
                if !v.is_finite() {
                    return None;
                }
                if n == "hstrength" {
                    Some(v.clamp(0.0, 1.0))
                } else if n == "amount" || n == "blurriness" {
                    Some(if v <= 1.0 {
                        v.clamp(0.0, 1.0)
                    } else {
                        (v / 60.0).clamp(0.05, 1.0)
                    })
                } else {
                    None
                }
            })
        } else {
            None
        };
        if let Some(amt) = amount_param {
            out.push_str(&format!(
                "{inner_pad}<filter-video ref=\"{fx_rid}\" name=\"{}\">\n\
                 {inner_pad}  <param name=\"Amount\" key=\"9999/986883766/100/986883767/2/100\" value=\"{amt:.4}\"/>\n\
                 {inner_pad}</filter-video>\n",
                xml_escape(fx_name)
            ));
        } else {
            out.push_str(&format!(
                "{inner_pad}<filter-video ref=\"{fx_rid}\" name=\"{}\"/>\n",
                xml_escape(fx_name)
            ));
        }
    };

    if active_masks.is_empty() {
        emit_inner_filter(pad, xml);
        return;
    }

    let mask_inverted = active_masks
        .first()
        .is_some_and(|m| m.normalized_blend_and_invert().1);
    let owned_inner: Vec<nle_core::MaskLayer>;
    let shape_masks: Vec<&nle_core::MaskLayer> = if mask_inverted {
        let cloned: Vec<nle_core::MaskLayer> = active_masks.iter().map(|m| (*m).clone()).collect();
        owned_inner = color::invert_masks_for_outside_grade(&cloned);
        owned_inner.iter().collect()
    } else {
        active_masks
    };
    let inv_attr = if mask_inverted { " inverted=\"1\"" } else { "" };
    xml.push_str(&format!("{pad}<filter-video-mask{inv_attr}>\n"));
    let mpad = format!("{pad}  ");
    write_mask_shape_elements(
        &shape_masks,
        allow_mask_anim,
        local_start,
        seq_fps,
        frame_width,
        frame_height,
        &mpad,
        xml,
    );
    emit_inner_filter(&mpad, xml);
    xml.push_str(&format!("{pad}</filter-video-mask>\n"));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_clip_lumetri_filters(
    clip: &Clip,
    res: &ResourceRegistry<'_>,
    local_start: FcpTime,
    seq_fps: Rational,
    frame_width: u32,
    frame_height: u32,
    allow_mask_anim: bool,
    pad: &str,
    xml: &mut String,
) -> usize {
    let mut written = 0usize;
    let mpad = format!("{pad}  ");
    for lum in &clip.lumetri_effects {
        let active_masks: Vec<&nle_core::MaskLayer> = lum
            .masks
            .iter()
            .filter(|m| m.enabled && !m.is_ai_mask())
            .collect();
        let is_outside_grade = active_masks
            .first()
            .is_some_and(|m| m.normalized_blend_and_invert().1);
        let owned_inner: Vec<nle_core::MaskLayer>;
        let shape_masks: Vec<&nle_core::MaskLayer> = if is_outside_grade {
            let cloned: Vec<nle_core::MaskLayer> =
                active_masks.iter().map(|m| (*m).clone()).collect();
            owned_inner = color::invert_masks_for_outside_grade(&cloned);
            owned_inner.iter().collect()
        } else {
            active_masks.clone()
        };
        let has_basic = color::lumetri_has_basic_adjustments(lum);
        let has_curves = color::lumetri_has_rgb_curves(lum);
        let has_hsl = color::lumetri_has_hue_sat_curves(lum);

        // 1. Primary Color Adjustments (FxPlug:7E2022A5-202B-4EEB-A311-AC2B585D01B0)
        if (has_basic || (!has_curves && !has_hsl && !active_masks.is_empty()))
            && let Some(fx_rid) = res.color_adjustments_effect_id()
        {
            if active_masks.is_empty() {
                color::write_color_adjustments_filter_xml(
                    lum, fx_rid, false, false, pad, xml,
                );
            } else {
                // FCP 11 Color Adjustments inside <filter-video-mask> ALWAYS uses a dual
                // <filter-video> pair: 1st = Inside Mask, 2nd = Outside Mask.
                xml.push_str(&format!("{pad}<filter-video-mask>\n"));
                write_mask_shape_elements(
                    &shape_masks,
                    allow_mask_anim,
                    local_start,
                    seq_fps,
                    frame_width,
                    frame_height,
                    &mpad,
                    xml,
                );
                color::write_color_adjustments_filter_xml(
                    lum,
                    fx_rid,
                    is_outside_grade,
                    false,
                    &mpad,
                    xml,
                );
                color::write_color_adjustments_filter_xml(
                    lum,
                    fx_rid,
                    !is_outside_grade,
                    false,
                    &mpad,
                    xml,
                );
                xml.push_str(&format!("{pad}</filter-video-mask>\n"));
            }
            written += 1;
        }

        // 2. RGB / Luma Color Curves (FxPlug:920273EF-948C-4556-8EB8-8EFEF7A34111)
        if has_curves
            && let Some(curves) = lum.curves.as_ref()
            && let Some(fx_rid) = res.color_curves_effect_id()
        {
            if active_masks.is_empty() {
                color::write_color_curves_filter_xml(curves, fx_rid, pad, xml);
            } else {
                let inv_attr = if is_outside_grade {
                    " inverted=\"1\""
                } else {
                    ""
                };
                xml.push_str(&format!("{pad}<filter-video-mask{inv_attr}>\n"));
                write_mask_shape_elements(
                    &shape_masks,
                    allow_mask_anim,
                    local_start,
                    seq_fps,
                    frame_width,
                    frame_height,
                    &mpad,
                    xml,
                );
                color::write_color_curves_filter_xml(curves, fx_rid, &mpad, xml);
                xml.push_str(&format!("{pad}</filter-video-mask>\n"));
            }
            written += 1;
        }

        // 3. Hue/Saturation Curves (FxPlug:23723AD7-62C4-4ED0-A8C6-FA5A2D7162E4)
        if has_hsl
            && let Some(hsl) = lum.hue_sat_curves.as_ref()
            && let Some(fx_rid) = res.hue_sat_curves_effect_id()
        {
            if active_masks.is_empty() {
                color::write_hue_sat_curves_filter_xml(hsl, fx_rid, pad, xml);
            } else {
                let inv_attr = if is_outside_grade {
                    " inverted=\"1\""
                } else {
                    ""
                };
                xml.push_str(&format!("{pad}<filter-video-mask{inv_attr}>\n"));
                write_mask_shape_elements(
                    &shape_masks,
                    allow_mask_anim,
                    local_start,
                    seq_fps,
                    frame_width,
                    frame_height,
                    &mpad,
                    xml,
                );
                color::write_hue_sat_curves_filter_xml(hsl, fx_rid, &mpad, xml);
                xml.push_str(&format!("{pad}</filter-video-mask>\n"));
            }
            written += 1;
        }
    }
    written
}

pub(super) fn extract_fcp_filter_uid(eff: &nle_core::EffectInstance) -> Option<&str> {
    if !eff.enabled || eff.is_intrinsic || eff.media_kind != nle_core::TrackKind::Video {
        return None;
    }
    let m = eff.match_name.trim();
    if m.starts_with("FxPlug:")
        || m.starts_with("~/Effects.localized/")
        || m.starts_with(".../Effects.localized/")
        || m.ends_with(".moef")
    {
        return Some(m);
    }
    if let Some(rest) = m.strip_prefix("fcp.")
        && let Some((_, uid)) = rest.split_once(':')
    {
        let u = uid.trim();
        if u.starts_with("FxPlug:")
            || u.starts_with("~/Effects.localized/")
            || u.starts_with(".../Effects.localized/")
            || u.ends_with(".moef")
        {
            return Some(u);
        }
    }
    let lower = m.to_ascii_lowercase();
    let dlower = eff.display_name.to_ascii_lowercase();
    if lower.contains("impact_blur_fx")
        || lower.contains("resolvefx.gaussianblur")
        || lower == "fcp.gaussian_blur"
        || dlower == "gaussian blur"
        || dlower == "gaussian"
    {
        return Some(FCP_GAUSSIAN_BLUR_UID);
    }
    if lower.contains("impact_mosaic_fx")
        || lower.contains("resolvefx.mosaicblur")
        || lower == "fcp.pixellate"
        || dlower == "mosaic"
        || dlower == "mosaic blur"
        || dlower == "pixellate"
    {
        return Some(FCP_PIXELLATE_UID);
    }
    None
}

