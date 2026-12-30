use super::producers::RawMltFilter;
use super::profile::{collect_props, parse_f64_locale, parse_mlt_time_to_frames, parse_mlt_time_to_secs};
use crate::kdenlive::color_masks::{
    curves_mut, parse_alphaspot_mask, parse_avfilter_curve_points, parse_frei0r_bezier_curve,
    parse_rotoscoping_mask, rgb_deltas_to_color_wheel, strip_mlt_keyframe_modifier,
};
use nle_core::{
    BlendMode, Clip, EffectCategory, EffectInstance, EffectParameter, LumetriData, MaskLayer,
    PointKeyframe, Rational, ScalarKeyframe, SolidColorData, SpeedKeyframe, TrackKind, Transition,
};
use roxmltree::Node;
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) fn parse_filters_on_node(node: Node<'_, '_>) -> Vec<RawMltFilter> {
    let mut out = Vec::new();
    for fnode in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("filter"))
    {
        let props = collect_props(fnode);
        let internal_added = props.contains_key("internal_added");
        let disabled = props
            .get("disable")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let mlt_service = props.get("mlt_service").cloned().unwrap_or_default();
        let kdenlive_id = props
            .get("kdenlive_id")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| mlt_service.clone());
        out.push(RawMltFilter {
            id: fnode.attribute("id").unwrap_or("").to_string(),
            mlt_service,
            kdenlive_id,
            in_raw: fnode.attribute("in").map(str::to_string),
            out_raw: fnode.attribute("out").map(str::to_string),
            disabled,
            internal_added,
            props,
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_clip_filters(
    clip: &mut Clip,
    filters: &[RawMltFilter],
    entry_in_frame: i64,
    clip_dur_frames: i64,
    seq_fps: Rational,
    seq_width: u32,
    seq_height: u32,
    track_kind: TrackKind,
) {
    let fps_f = seq_fps.as_f64().max(1.0);
    let entry_in_sec = entry_in_frame as f64 / fps_f;
    let seq_w = seq_width.max(1) as f64;
    let seq_h = seq_height.max(1) as f64;

    struct ActiveMaskBlock {
        masks: Vec<MaskLayer>,
        first_effect_idx: usize,
        masked_grade: Option<LumetriData>,
    }

    let mut active_mask_block: Option<ActiveMaskBlock> = None;
    let mut unmasked_grade: Option<LumetriData> = None;

    let flush_mask_block = |block: ActiveMaskBlock, clip: &mut Clip| {
        if !block.masks.is_empty() {
            let mut attached = false;
            if clip.effects.len() > block.first_effect_idx {
                for eff in &mut clip.effects[block.first_effect_idx..] {
                    eff.masks.extend(block.masks.iter().cloned());
                }
                attached = true;
            }
            if let Some(mut mg) = block.masked_grade
                && (mg.has_primary_adjustments() || !mg.unmapped_controls.is_empty())
            {
                mg.masks.extend(block.masks.iter().cloned());
                mg.order = clip.lumetri_effects.len();
                clip.lumetri_effects.push(mg);
                attached = true;
            }
            if !attached {
                // Mask block with no inner effect — preserve masks on a rotoscoping EffectInstance
                clip.effects.push(EffectInstance {
                    id: format!("mask-block-{}", clip.effects.len() + 1),
                    match_name: "rotoscoping".to_string(),
                    display_name: "Rotoscoping Mask".to_string(),
                    category: EffectCategory::Keying,
                    media_kind: track_kind,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: block.masks.iter().any(MaskLayer::is_tracked),
                    parameters: Vec::new(),
                    masks: block.masks,
                });
            }
        } else if let Some(mut mg) = block.masked_grade
            && (mg.has_primary_adjustments() || !mg.unmapped_controls.is_empty())
        {
            mg.order = clip.lumetri_effects.len();
            clip.lumetri_effects.push(mg);
        }
    };

    for f in filters {
        if f.internal_added {
            continue;
        }
        let kid = f.kdenlive_id.to_ascii_lowercase();
        let svc = f.mlt_service.to_ascii_lowercase();

        // ── Mask Start / Mask Apply / Rotoscoping / Alphaspot ────────────────
        if (svc == "mask_start" || kid.starts_with("mask_start")) && track_kind == TrackKind::Video {
            if let Some(mut ug) = unmasked_grade.take()
                && (ug.has_primary_adjustments() || !ug.unmapped_controls.is_empty())
            {
                ug.order = clip.lumetri_effects.len();
                clip.lumetri_effects.push(ug);
            }
            if let Some(prev) = active_mask_block.take() {
                flush_mask_block(prev, clip);
            }
            let inner_filter = f
                .props
                .get("filter")
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let parsed_mask = if inner_filter == "rotoscoping" || kid.contains("rotoscoping") {
                parse_rotoscoping_mask(
                    &f.props,
                    "filter.",
                    entry_in_frame,
                    seq_fps,
                    seq_w,
                    seq_h,
                    f.disabled,
                    "Rotoscoping Mask",
                )
            } else if inner_filter == "frei0r.alphaspot" || kid.contains("alphaspot") {
                parse_alphaspot_mask(
                    &f.props,
                    "filter.",
                    entry_in_sec,
                    seq_fps,
                    seq_w,
                    seq_h,
                    f.disabled,
                    "Alpha Shape Mask",
                    parse_mlt_scalar_keyframes,
                )
            } else {
                None
            };
            let mut masks = Vec::new();
            if let Some(m) = parsed_mask {
                masks.push(m);
            }
            active_mask_block = Some(ActiveMaskBlock {
                masks,
                first_effect_idx: clip.effects.len(),
                masked_grade: None,
            });
            continue;
        }

        if (svc == "mask_apply" || kid == "mask_apply") && track_kind == TrackKind::Video {
            if let Some(block) = active_mask_block.take() {
                flush_mask_block(block, clip);
            }
            continue;
        }

        if (svc == "rotoscoping" || kid == "rotoscoping")
            && track_kind == TrackKind::Video
            && let Some(mask) = parse_rotoscoping_mask(
                &f.props,
                "",
                entry_in_frame,
                seq_fps,
                seq_w,
                seq_h,
                f.disabled,
                "Rotoscoping",
            )
        {
            if let Some(block) = active_mask_block.as_mut() {
                block.masks.push(mask);
                continue;
            }
            clip.effects.push(EffectInstance {
                id: f.id.clone(),
                match_name: "rotoscoping".to_string(),
                display_name: "Rotoscoping".to_string(),
                category: EffectCategory::Keying,
                media_kind: track_kind,
                enabled: !f.disabled,
                is_intrinsic: false,
                is_animated: mask.is_tracked(),
                parameters: Vec::new(),
                masks: vec![mask],
            });
            continue;
        }

        if (svc == "frei0r.alphaspot" || kid == "frei0r.alphaspot")
            && track_kind == TrackKind::Video
            && let Some(mask) = parse_alphaspot_mask(
                &f.props,
                "",
                entry_in_sec,
                seq_fps,
                seq_w,
                seq_h,
                f.disabled,
                "Alpha Shape",
                parse_mlt_scalar_keyframes,
            )
        {
            if let Some(block) = active_mask_block.as_mut() {
                block.masks.push(mask);
                continue;
            }
            clip.effects.push(EffectInstance {
                id: f.id.clone(),
                match_name: "frei0r.alphaspot".to_string(),
                display_name: "Alpha Shapes".to_string(),
                category: EffectCategory::Keying,
                media_kind: track_kind,
                enabled: !f.disabled,
                is_intrinsic: false,
                is_animated: mask.is_tracked(),
                parameters: Vec::new(),
                masks: vec![mask],
            });
            continue;
        }

        // Fade In / Fade Out handles (audio & video)
        if kid == "fadein" || kid == "fade_from_black" {
            if !f.disabled
                && let (Some(fin), Some(fout)) = (
                    f.in_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                    f.out_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                )
            {
                let dur = fout.saturating_sub(fin).saturating_add(1).clamp(0, clip_dur_frames);
                if dur > 0 {
                    clip.fade_in_frames = dur;
                }
            }
            continue;
        }
        if kid == "fadeout" || kid == "fade_to_black" {
            if !f.disabled
                && let (Some(fin), Some(fout)) = (
                    f.in_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                    f.out_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                )
            {
                let dur = fout.saturating_sub(fin).saturating_add(1).clamp(0, clip_dur_frames);
                if dur > 0 {
                    clip.fade_out_frames = dur;
                }
            }
            continue;
        }

        // Audio Volume (`volume` filter with `level` in dB)
        if (kid == "volume" || svc == "volume") && track_kind == TrackKind::Audio {
            if !f.disabled
                && let Some(level_raw) = f.props.get("level")
            {
                let kfs = parse_mlt_scalar_keyframes(level_raw, entry_in_sec, seq_fps);
                if kfs.len() == 1 {
                    clip.volume_db = kfs[0].value;
                } else if kfs.len() > 1 {
                    clip.volume_db = kfs[0].value;
                    clip.volume_keyframes = kfs;
                }
            }
            continue;
        }

        // Audio Pan (`panner` / `stereo_panner` / `audiobalance`)
        if (kid == "panner"
            || svc == "panner"
            || kid == "stereo_panner"
            || kid == "audiobalance"
            || svc == "audiobalance")
            && track_kind == TrackKind::Audio
        {
            if !f.disabled
                && let Some(start_raw) = f.props.get("start")
            {
                let kfs = parse_mlt_scalar_keyframes(start_raw, entry_in_sec, seq_fps);
                let mapped: Vec<ScalarKeyframe> = kfs
                    .into_iter()
                    .map(|k| ScalarKeyframe {
                        time_sec: k.time_sec,
                        value: ((k.value - 0.5) * 200.0).clamp(-100.0, 100.0),
                        interpolation: Default::default(),
                    })
                    .collect();
                if mapped.len() == 1 {
                    clip.pan = mapped[0].value;
                } else if mapped.len() > 1 {
                    clip.pan = mapped[0].value;
                    clip.pan_keyframes = mapped;
                }
            }
            continue;
        }

        // Audio Pitch Shift (`rbpitch` / `rboctaveshift` — `rbpitchscale.xml` & `rboctaveshift.xml`)
        if (svc == "rbpitch" || kid == "rbpitch" || kid == "rboctaveshift")
            && track_kind == TrackKind::Audio
        {
            if !f.disabled {
                if let Some(ps) = f
                    .props
                    .get("pitchscale")
                    .and_then(|s| parse_first_mlt_scalar(s, entry_in_sec, seq_fps))
                    && ps > 0.0
                {
                    clip.pitch_semitones = (12.0 * ps.log2()).clamp(-24.0, 24.0);
                } else if let Some(oct) = f
                    .props
                    .get("octaveshift")
                    .and_then(|s| parse_first_mlt_scalar(s, entry_in_sec, seq_fps))
                {
                    clip.pitch_semitones = (12.0 * oct).clamp(-24.0, 24.0);
                }
            }
            continue;
        }

        // Video Transform (`qtblend` / `affine`)
        if (kid == "qtblend" || svc == "qtblend" || kid == "affine" || svc == "affine")
            && track_kind == TrackKind::Video
        {
            if !f.disabled {
                apply_qtblend_transform(clip, f, entry_in_sec, seq_fps, seq_w, seq_h);
            }
            continue;
        }

        // Video Flip H / Flip V
        if (kid == "avfilter.hflip" || svc == "avfilter.hflip") && track_kind == TrackKind::Video {
            if !f.disabled {
                clip.motion.flip_h = !clip.motion.flip_h;
            }
            continue;
        }
        if (kid == "avfilter.vflip" || svc == "avfilter.vflip") && track_kind == TrackKind::Video {
            if !f.disabled {
                clip.motion.flip_v = !clip.motion.flip_v;
            }
            continue;
        }
        if (kid == "mirror" || svc == "mirror") && track_kind == TrackKind::Video {
            if !f.disabled {
                match f
                    .props
                    .get("mirror")
                    .map(|s| s.trim().to_ascii_lowercase())
                    .as_deref()
                {
                    Some("horizontal" | "flip") => clip.motion.flip_h = !clip.motion.flip_h,
                    Some("vertical" | "flop") => clip.motion.flip_v = !clip.motion.flip_v,
                    _ => {}
                }
            }
            continue;
        }

        // Video Crop (`crop` / `qtcrop`)
        if (kid == "crop" || svc == "crop") && track_kind == TrackKind::Video {
            if !f.disabled {
                let sw = clip.source_width.max(seq_width).max(1) as f64;
                let sh = clip.source_height.max(seq_height).max(1) as f64;
                if let Some(v) = f.props.get("left").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_left = (v / sw * 100.0).clamp(0.0, 100.0);
                }
                if let Some(v) = f.props.get("right").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_right = (v / sw * 100.0).clamp(0.0, 100.0);
                }
                if let Some(v) = f.props.get("top").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_top = (v / sh * 100.0).clamp(0.0, 100.0);
                }
                if let Some(v) = f.props.get("bottom").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_bottom = (v / sh * 100.0).clamp(0.0, 100.0);
                }
            }
            continue;
        }
        if (kid == "qtcrop" || svc == "qtcrop") && track_kind == TrackKind::Video {
            if !f.disabled
                && let Some(rect_raw) = f.props.get("rect")
            {
                apply_qtcrop_rect(clip, rect_raw, entry_in_sec, seq_fps, seq_w, seq_h);
            }
            continue;
        }

        // ── Structured Color Grading Filters -> LumetriData ──────────────────
        if track_kind == TrackKind::Video
            && is_kdenlive_structured_color_filter(&svc, &kid, &f.props)
        {
            if !f.disabled {
                let target_grade = if let Some(block) = active_mask_block.as_mut() {
                    block.masked_grade.get_or_insert_with(|| LumetriData {
                        order: 0,
                        display_name: "Kdenlive Color Grade".to_string(),
                        ..Default::default()
                    })
                } else {
                    unmasked_grade.get_or_insert_with(|| LumetriData {
                        order: 0,
                        display_name: "Kdenlive Color Grade".to_string(),
                        ..Default::default()
                    })
                };
                apply_kdenlive_color_filter(target_grade, f, &svc, &kid, entry_in_sec, seq_fps);
            }
            continue;
        }

        // General / App Effect -> EffectInstance
        let mut parameters = Vec::new();
        let mut is_animated = false;
        for (k, v) in &f.props {
            if matches!(
                k.as_str(),
                "mlt_service"
                    | "kdenlive_id"
                    | "kdenlive:collapsed"
                    | "kdenlive:kfrhidden"
                    | "kdenlive:bin-disabled"
                    | "disable"
                    | "internal_added"
            ) {
                continue;
            }
            let anim = v.contains(';') && v.contains('=');
            is_animated |= anim;
            parameters.push(EffectParameter {
                id: k.clone(),
                name: k.clone(),
                value: v.clone(),
                is_animated: anim,
            });
        }

        let match_name = if !f.kdenlive_id.is_empty() {
            f.kdenlive_id.clone()
        } else {
            f.mlt_service.clone()
        };
        let (display_name, category) = classify_kdenlive_effect(&match_name, track_kind);

        clip.effects.push(EffectInstance {
            id: f.id.clone(),
            match_name,
            display_name,
            category,
            media_kind: track_kind,
            enabled: !f.disabled,
            is_intrinsic: false,
            is_animated,
            parameters,
            masks: Vec::new(),
        });
    }

    if let Some(block) = active_mask_block.take() {
        flush_mask_block(block, clip);
    }
    if let Some(mut grade) = unmasked_grade
        && (grade.has_primary_adjustments() || !grade.unmapped_controls.is_empty())
    {
        grade.order = clip.lumetri_effects.len();
        clip.lumetri_effects.push(grade);
    }
}

pub(crate) fn parse_first_mlt_scalar(raw: &str, entry_in_sec: f64, seq_fps: Rational) -> Option<f64> {
    parse_mlt_scalar_keyframes(raw, entry_in_sec, seq_fps)
        .first()
        .map(|k| k.value)
}

pub(crate) fn is_kdenlive_structured_color_filter(
    svc: &str,
    kid: &str,
    props: &BTreeMap<String, String>,
) -> bool {
    match (svc, kid) {
        ("lift_gamma_gain", _)
        | (_, "lift_gamma_gain")
        | ("avfilter.exposure", _)
        | (_, "avfilter.exposure")
        | ("avfilter.eq", _)
        | (_, "avfilter.eq")
        | ("frei0r.saturat0r", _)
        | (_, "frei0r.saturat0r")
        | ("avfilter.colortemperature", _)
        | (_, "avfilter.colortemperature")
        | ("frei0r.colgate", _)
        | (_, "frei0r.colgate")
        | ("avfilter.vibrance", _)
        | (_, "avfilter.vibrance")
        | ("avfilter.unsharp", _)
        | (_, "avfilter.unsharp")
        | ("avfilter.colorbalance", _)
        | (_, "avfilter.colorbalance")
        | ("avfilter.curves", _)
        | (_, "avfilter.curves")
        | ("avfilter.lut3d", _)
        | (_, "avfilter.lut3d") => true,
        ("frei0r.curves", "frei0r.bezier_curves") | (_, "frei0r.bezier_curves") => {
            // Channel 0.3 is Alpha (not luma/RGB color); leave it as a raw EffectInstance.
            let ch = props
                .get("0")
                .and_then(|s| parse_f64_locale(s))
                .unwrap_or(0.5);
            (ch - 0.3).abs() >= 0.05
        }
        ("avfilter.huesaturation", _) | (_, "avfilter.huesaturation") => match props.get("av.colors")
        {
            None => true,
            Some(s) => {
                let trimmed = s.trim();
                trimmed.is_empty()
                    || trimmed
                        .split(['+', '|', ',', ' '])
                        .any(|tok| tok.trim().eq_ignore_ascii_case("a"))
            }
        },
        _ => false,
    }
}

pub(crate) fn apply_kdenlive_color_filter(
    grade: &mut LumetriData,
    f: &RawMltFilter,
    svc: &str,
    kid: &str,
    entry_in_sec: f64,
    seq_fps: Rational,
) {
    let mut animated = false;
    let mut get_val = |k: &str| -> Option<f64> {
        let raw = f.props.get(k)?;
        let kfs = parse_mlt_scalar_keyframes(raw, entry_in_sec, seq_fps);
        if kfs.len() > 1 {
            animated = true;
        }
        kfs.first().map(|kf| kf.value)
    };

    if svc == "lift_gamma_gain" || kid == "lift_gamma_gain" {
        let lr = get_val("lift_r").unwrap_or(0.0);
        let lg = get_val("lift_g").unwrap_or(0.0);
        let lb = get_val("lift_b").unwrap_or(0.0);
        if let Some(w) = rgb_deltas_to_color_wheel([lr, lg, lb]) {
            grade.shadows_wheel = Some(w);
        }
        let gr = get_val("gamma_r").unwrap_or(1.0) - 1.0;
        let gg = get_val("gamma_g").unwrap_or(1.0) - 1.0;
        let gb = get_val("gamma_b").unwrap_or(1.0) - 1.0;
        if let Some(w) = rgb_deltas_to_color_wheel([gr, gg, gb]) {
            grade.midtones_wheel = Some(w);
        }
        let hr = get_val("gain_r").unwrap_or(1.0) - 1.0;
        let hg = get_val("gain_g").unwrap_or(1.0) - 1.0;
        let hb = get_val("gain_b").unwrap_or(1.0) - 1.0;
        if let Some(w) = rgb_deltas_to_color_wheel([hr, hg, hb]) {
            grade.highlights_wheel = Some(w);
        }
    } else if svc == "avfilter.exposure" || kid == "avfilter.exposure" {
        if let Some(exp) = get_val("av.exposure")
            && exp.abs() > 1e-5
        {
            grade.exposure = Some(exp);
        }
        if let Some(blk) = get_val("av.black")
            && blk.abs() > 1e-5
        {
            grade.blacks = Some((blk * 100.0).clamp(-100.0, 100.0));
        }
    } else if svc == "avfilter.eq" || kid == "avfilter.eq" {
        if let Some(c) = get_val("av.contrast")
            && (c - 1.0).abs() > 1e-4
        {
            grade.contrast = Some(((c - 1.0) * 100.0).clamp(-100.0, 200.0));
        }
        if let Some(b) = get_val("av.brightness")
            && b.abs() > 1e-4
            && grade.exposure.is_none()
        {
            grade.exposure = Some((b * 3.0).clamp(-4.0, 4.0));
        }
        if let Some(s) = get_val("av.saturation")
            && (s - 1.0).abs() > 1e-4
        {
            grade.saturation = Some((s * 100.0).clamp(0.0, 500.0));
        }
        if let Some(g) = get_val("av.gamma")
            && (g - 1.0).abs() > 1e-4
            && grade.midtones_wheel.is_none()
        {
            let d = g - 1.0;
            grade.midtones_wheel = rgb_deltas_to_color_wheel([d, d, d]);
        }
    } else if svc == "frei0r.saturat0r" || kid == "frei0r.saturat0r" {
        if let Some(s) = get_val("Saturation") {
            let pct = (s / 0.125 * 100.0).clamp(0.0, 500.0);
            if (pct - 100.0).abs() > 0.1 {
                grade.saturation = Some(pct);
            }
        }
    } else if svc == "avfilter.colortemperature" || kid == "avfilter.colortemperature" {
        if let Some(temp_k) = get_val("av.temperature")
            && (temp_k - 6500.0).abs() > 1.0
        {
            grade.temperature = Some(((6500.0 - temp_k) / 35.0).clamp(-100.0, 100.0));
        }
    } else if svc == "frei0r.colgate" || kid == "frei0r.colgate" {
        if let Some(norm) = get_val("Color Temperature") {
            let temp_k = norm * 15_000.0;
            if (temp_k - 6500.0).abs() > 1.0 {
                grade.temperature = Some(((temp_k - 6500.0) / 35.0).clamp(-100.0, 100.0));
            }
        }
    } else if svc == "avfilter.vibrance" || kid == "avfilter.vibrance" {
        if let Some(v) = get_val("av.intensity")
            && v.abs() > 1e-4
        {
            grade.vibrance = Some((v * 50.0).clamp(-100.0, 100.0));
        }
    } else if svc == "avfilter.unsharp" || kid == "avfilter.unsharp" {
        if let Some(la) = get_val("av.la").or_else(|| get_val("av.luma_amount"))
            && la.abs() > 1e-4
        {
            grade.sharpen = Some((la / 1.5 * 100.0).clamp(-100.0, 100.0));
        }
    } else if svc == "avfilter.huesaturation" || kid == "avfilter.huesaturation" {
        if let Some(h) = get_val("av.hue")
            && h.abs() > 1e-4
        {
            grade.hue = Some(h.clamp(-180.0, 180.0));
        }
        if let Some(s) = get_val("av.saturation").or_else(|| get_val("av.sat"))
            && s.abs() > 1e-4
            && grade.saturation.is_none()
        {
            grade.saturation = Some(((1.0 + s) * 100.0).clamp(0.0, 200.0));
        }
    } else if svc == "avfilter.colorbalance" || kid == "avfilter.colorbalance" {
        let s = [
            get_val("av.rs").unwrap_or(0.0),
            get_val("av.gs").unwrap_or(0.0),
            get_val("av.bs").unwrap_or(0.0),
        ];
        if let Some(w) = rgb_deltas_to_color_wheel(s)
            && grade.shadows_wheel.is_none()
        {
            grade.shadows_wheel = Some(w);
        }
        let m = [
            get_val("av.rm").unwrap_or(0.0),
            get_val("av.gm").unwrap_or(0.0),
            get_val("av.bm").unwrap_or(0.0),
        ];
        if let Some(w) = rgb_deltas_to_color_wheel(m)
            && grade.midtones_wheel.is_none()
        {
            grade.midtones_wheel = Some(w);
        }
        let h = [
            get_val("av.rh").unwrap_or(0.0),
            get_val("av.gh").unwrap_or(0.0),
            get_val("av.bh").unwrap_or(0.0),
        ];
        if let Some(w) = rgb_deltas_to_color_wheel(h)
            && grade.highlights_wheel.is_none()
        {
            grade.highlights_wheel = Some(w);
        }
    } else if svc == "avfilter.curves" || kid == "avfilter.curves" {
        for (prop_k, ch_slot) in [
            ("av.master", 0u8),
            ("av.m", 0u8),
            ("av.all", 0u8),
            ("av.r", 1u8),
            ("av.red", 1u8),
            ("av.g", 2u8),
            ("av.green", 2u8),
            ("av.b", 3u8),
            ("av.blue", 3u8),
        ] {
            if let Some(raw) = f.props.get(prop_k) {
                let pts = parse_avfilter_curve_points(raw);
                if pts.len() >= 2 {
                    let c = curves_mut(grade);
                    match ch_slot {
                        0 => c.luma = pts,
                        1 => c.red = pts,
                        2 => c.green = pts,
                        _ => c.blue = pts,
                    }
                }
            }
        }
    } else if kid == "frei0r.bezier_curves" || svc == "frei0r.curves" {
        if let Some(raw) = f.props.get("5") {
            let ch = f
                .props
                .get("0")
                .and_then(|s| parse_f64_locale(s))
                .unwrap_or(0.5);
            // Skip channel 0.3 (Alpha) so it never overwrites luma curves.
            if (ch - 0.3).abs() >= 0.05 {
                let pts = parse_frei0r_bezier_curve(raw);
                if pts.len() >= 2 {
                    let c = curves_mut(grade);
                    if (ch - 0.0).abs() < 0.05 {
                        c.red = pts;
                    } else if (ch - 0.1).abs() < 0.05 {
                        c.green = pts;
                    } else if (ch - 0.2).abs() < 0.05 {
                        c.blue = pts;
                    } else {
                        c.luma = pts;
                    }
                }
            }
        }
    } else if svc == "avfilter.lut3d" || kid == "avfilter.lut3d" {
        let lut_name = f
            .props
            .get("av.file")
            .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("3D LUT");
        grade.unmapped_controls.push(format!("LUT: {lut_name}"));
    }
    if animated {
        grade.is_animated = true;
    }
}

pub(crate) fn apply_qtcrop_rect(
    clip: &mut Clip,
    rect_raw: &str,
    entry_in_sec: f64,
    seq_fps: Rational,
    seq_w: f64,
    seq_h: f64,
) {
    let mut cl_kfs = Vec::new();
    let mut cr_kfs = Vec::new();
    let mut ct_kfs = Vec::new();
    let mut cb_kfs = Vec::new();
    for (time_sec, val_part) in parse_mlt_keyframe_segments(rect_raw, entry_in_sec, seq_fps) {
        let nums: Vec<&str> = val_part.split_whitespace().collect();
        if nums.len() >= 4 {
            let parse_dim = |tok: &str, axis: f64| -> Option<f64> {
                if let Some(pct) = tok.strip_suffix('%') {
                    parse_f64_locale(pct).map(|p| p / 100.0 * axis)
                } else {
                    parse_f64_locale(tok)
                }
            };
            if let (Some(x), Some(y), Some(w), Some(h)) = (
                parse_dim(nums[0], seq_w),
                parse_dim(nums[1], seq_h),
                parse_dim(nums[2], seq_w),
                parse_dim(nums[3], seq_h),
            ) {
                let left = (x / seq_w * 100.0).clamp(0.0, 100.0);
                let right = ((seq_w - (x + w)) / seq_w * 100.0).clamp(0.0, 100.0);
                let top = (y / seq_h * 100.0).clamp(0.0, 100.0);
                let bottom = ((seq_h - (y + h)) / seq_h * 100.0).clamp(0.0, 100.0);
                cl_kfs.push(ScalarKeyframe { time_sec, value: left, interpolation: Default::default() });
                cr_kfs.push(ScalarKeyframe { time_sec, value: right, interpolation: Default::default() });
                ct_kfs.push(ScalarKeyframe { time_sec, value: top, interpolation: Default::default() });
                cb_kfs.push(ScalarKeyframe { time_sec, value: bottom, interpolation: Default::default() });
            }
        }
    }
    if let Some(first) = cl_kfs.first() {
        clip.motion.crop_left = first.value;
    }
    if let Some(first) = cr_kfs.first() {
        clip.motion.crop_right = first.value;
    }
    if let Some(first) = ct_kfs.first() {
        clip.motion.crop_top = first.value;
    }
    if let Some(first) = cb_kfs.first() {
        clip.motion.crop_bottom = first.value;
    }
    if cl_kfs.len() > 1 && cl_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_left_keyframes = cl_kfs;
        clip.motion.has_keyframes = true;
    }
    if cr_kfs.len() > 1 && cr_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_right_keyframes = cr_kfs;
        clip.motion.has_keyframes = true;
    }
    if ct_kfs.len() > 1 && ct_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_top_keyframes = ct_kfs;
        clip.motion.has_keyframes = true;
    }
    if cb_kfs.len() > 1 && cb_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_bottom_keyframes = cb_kfs;
        clip.motion.has_keyframes = true;
    }
}

pub(crate) fn apply_qtblend_transform(
    clip: &mut Clip,
    f: &RawMltFilter,
    entry_in_sec: f64,
    seq_fps: Rational,
    seq_w: f64,
    seq_h: f64,
) {
    let rect_raw = f
        .props
        .get("rect")
        .or_else(|| f.props.get("transition.rect"));

    if let Some(raw) = rect_raw {
        let mut pos_kfs: Vec<PointKeyframe> = Vec::new();
        let mut sx_kfs: Vec<ScalarKeyframe> = Vec::new();
        let mut sy_kfs: Vec<ScalarKeyframe> = Vec::new();
        let mut op_kfs: Vec<ScalarKeyframe> = Vec::new();

        for (time_sec, val_part) in parse_mlt_keyframe_segments(raw, entry_in_sec, seq_fps) {
            let nums: Vec<&str> = val_part.split_whitespace().collect();
            if nums.len() >= 4 {
                let parse_dim = |tok: &str, axis: f64| -> Option<f64> {
                    if let Some(pct) = tok.strip_suffix('%') {
                        parse_f64_locale(pct).map(|p| p / 100.0 * axis)
                    } else {
                        parse_f64_locale(tok)
                    }
                };
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    parse_dim(nums[0], seq_w),
                    parse_dim(nums[1], seq_h),
                    parse_dim(nums[2], seq_w),
                    parse_dim(nums[3], seq_h),
                ) {
                    let cx = x + w * 0.5;
                    let cy = y + h * 0.5;
                    let px = cx / seq_w - 0.5;
                    let py = -(cy / seq_h - 0.5);
                    let sx = (w / seq_w) * 100.0;
                    let sy = (h / seq_h) * 100.0;

                    pos_kfs.push(PointKeyframe {
                        time_sec,
                        x: px,
                        y: py,
                        interpolation: Default::default(),
                    });
                    sx_kfs.push(ScalarKeyframe {
                        time_sec,
                        value: sx,
                        interpolation: Default::default(),
                    });
                    sy_kfs.push(ScalarKeyframe {
                        time_sec,
                        value: sy,
                        interpolation: Default::default(),
                    });

                    if let Some(op_tok) = nums.get(4)
                        && let Some(op_val) = parse_dim(op_tok, 100.0)
                    {
                        let op_pct = if op_val <= 1.0 + 1e-6 && !op_tok.ends_with('%') {
                            (op_val * 100.0).clamp(0.0, 100.0)
                        } else {
                            op_val.clamp(0.0, 100.0)
                        };
                        op_kfs.push(ScalarKeyframe {
                            time_sec,
                            value: op_pct,
                            interpolation: Default::default(),
                        });
                    }
                }
            }
        }

        if let Some(first) = pos_kfs.first() {
            clip.motion.position_x = first.x;
            clip.motion.position_y = first.y;
        }
        if pos_kfs.len() > 1 && pos_kfs.windows(2).any(|w| (w[0].x - w[1].x).abs() > 1e-5 || (w[0].y - w[1].y).abs() > 1e-5) {
            clip.motion.position_keyframes = pos_kfs;
            clip.motion.has_keyframes = true;
        }

        let any_non_uniform = sx_kfs
            .iter()
            .zip(sy_kfs.iter())
            .any(|(x, y)| (x.value - y.value).abs() > 0.05);
        if let (Some(fx), Some(fy)) = (sx_kfs.first(), sy_kfs.first()) {
            clip.motion.scale = fx.value;
            if any_non_uniform {
                clip.motion.scale_y = Some(fy.value);
            }
        }
        let sx_varies =
            sx_kfs.len() > 1 && sx_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4);
        let sy_varies =
            sy_kfs.len() > 1 && sy_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4);
        if sx_varies {
            clip.motion.scale_keyframes = sx_kfs;
            clip.motion.has_keyframes = true;
        }
        if sy_varies || (any_non_uniform && sx_varies && sy_kfs.len() > 1) {
            clip.motion.scale_y_keyframes = sy_kfs;
            clip.motion.has_keyframes = true;
        }

        if let Some(fo) = op_kfs.first() {
            clip.opacity = fo.value;
        }
        if op_kfs.len() > 1 && op_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
            clip.opacity_keyframes = op_kfs;
        }
    }

    if let Some(rot_raw) = f
        .props
        .get("rotation")
        .or_else(|| f.props.get("transition.fix_rotate_x"))
    {
        let rot_kfs = parse_mlt_scalar_keyframes(rot_raw, entry_in_sec, seq_fps);
        if let Some(first) = rot_kfs.first() {
            clip.motion.rotation = first.value;
        }
        if rot_kfs.len() > 1 && rot_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
            clip.motion.rotation_keyframes = rot_kfs;
            clip.motion.has_keyframes = true;
        }
    }

    // Rotation / transform anchor point (`rotate_anchor`, Kdenlive 1.1 patchversion 1 / qtblend v2+):
    // Normalized [0..1] (or `0%..100%`) top-to-bottom (+Y down) where (0.5, 0.5) is center;
    // mapped to canonical centered anchor coords (+X right, +Y down).
    if let Some(anchor_raw) = f.props.get("rotate_anchor") {
        let parse_norm = |tok: &str| -> Option<f64> {
            if let Some(pct) = tok.strip_suffix('%') {
                parse_f64_locale(pct).map(|p| p / 100.0)
            } else {
                parse_f64_locale(tok)
            }
        };
        let mut anchor_kfs: Vec<PointKeyframe> = Vec::new();
        for (time_sec, val_part) in parse_mlt_keyframe_segments(anchor_raw, entry_in_sec, seq_fps) {
            let nums: Vec<&str> = val_part.split_whitespace().collect();
            if nums.len() >= 2
                && let (Some(ax), Some(ay)) = (parse_norm(nums[0]), parse_norm(nums[1]))
            {
                anchor_kfs.push(PointKeyframe {
                    time_sec,
                    x: ax - 0.5,
                    y: ay - 0.5,
                    interpolation: Default::default(),
                });
            }
        }
        if let Some(first) = anchor_kfs.first() {
            clip.motion.anchor_x = first.x;
            clip.motion.anchor_y = first.y;
        }
        if anchor_kfs.len() > 1
            && anchor_kfs
                .windows(2)
                .any(|w| (w[0].x - w[1].x).abs() > 1e-5 || (w[0].y - w[1].y).abs() > 1e-5)
        {
            clip.motion.anchor_keyframes = anchor_kfs;
            clip.motion.has_keyframes = true;
        }
    }

    // Blend mode on qtblend (`compositing` integer enum in Qt QPainter::CompositionMode)
    if let Some(comp) = f.props.get("compositing").and_then(|s| s.parse::<i64>().ok())
        && let Some(bm) = map_qtblend_compositing(comp)
        && !bm.is_normal()
    {
        clip.blend_mode = bm;
    }
}

pub(crate) fn map_qtblend_compositing(code: i64) -> Option<BlendMode> {
    // MLT qtblend `compositing` maps directly to Qt QPainter::CompositionMode
    match code {
        0 => Some(BlendMode::Normal),
        12 => Some(BlendMode::LinearDodgeAdd), // Plus
        13 => Some(BlendMode::Multiply),
        14 => Some(BlendMode::Screen),
        15 => Some(BlendMode::Overlay),
        16 => Some(BlendMode::Darken),
        17 => Some(BlendMode::Lighten),
        18 => Some(BlendMode::ColorDodge),
        19 => Some(BlendMode::ColorBurn),
        20 => Some(BlendMode::HardLight),
        21 => Some(BlendMode::SoftLight),
        22 => Some(BlendMode::Difference),
        23 => Some(BlendMode::Exclusion),
        _ => None,
    }
}

pub(crate) fn parse_mlt_keyframe_segments<'a>(
    raw: &'a str,
    entry_in_sec: f64,
    fps: Rational,
) -> Vec<(f64, &'a str)> {
    let mut parsed: Vec<(Option<f64>, &'a str)> = Vec::new();
    for seg in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(eq_idx) = seg.find('=') {
            let (t_raw, _modifier) = strip_mlt_keyframe_modifier(&seg[..eq_idx]);
            let v_raw = seg[eq_idx + 1..].trim();
            let abs_t = parse_mlt_time_to_secs(t_raw, fps).unwrap_or(0.0);
            parsed.push((Some(abs_t), v_raw));
        } else {
            parsed.push((None, seg));
        }
    }
    if parsed.is_empty() {
        return Vec::new();
    }
    // Decide clip-absolute vs clip-relative origin ONCE across the entire property so pre-in
    // keyframes never teleport into the middle of the clip or collide with in-range keyframes.
    let max_timed = parsed
        .iter()
        .filter_map(|(t, _)| *t)
        .fold(f64::NEG_INFINITY, f64::max);
    let is_clip_absolute = entry_in_sec > 1e-3 && max_timed.is_finite() && max_timed >= entry_in_sec - 1e-3;
    let origin = if is_clip_absolute { entry_in_sec } else { 0.0 };

    let mut timed: Vec<(f64, &'a str)> = parsed
        .into_iter()
        .map(|(t, v)| (t.unwrap_or(origin), v))
        .collect();
    timed.sort_by(|a, b| a.0.total_cmp(&b.0));

    if !is_clip_absolute {
        return timed
            .into_iter()
            .map(|(t, v)| (t.max(0.0), v))
            .collect();
    }

    let mut out: Vec<(f64, &'a str)> = Vec::with_capacity(timed.len());
    let mut latest_pre: Option<&'a str> = None;
    let mut has_at_origin = false;
    for (abs_t, v) in timed {
        if abs_t < origin - 1e-3 {
            latest_pre = Some(v);
        } else {
            let local_t = (abs_t - origin).max(0.0);
            if local_t <= 1e-3 {
                has_at_origin = true;
            }
            out.push((local_t, v));
        }
    }
    if !has_at_origin
        && let Some(pre_v) = latest_pre
    {
        out.insert(0, (0.0, pre_v));
    }
    out
}

pub(crate) fn parse_mlt_scalar_keyframes(
    raw: &str,
    entry_in_sec: f64,
    fps: Rational,
) -> Vec<ScalarKeyframe> {
    let mut out = Vec::new();
    for (time_sec, val_part) in parse_mlt_keyframe_segments(raw, entry_in_sec, fps) {
        if let Some(val) = parse_f64_locale(val_part) {
            out.push(ScalarKeyframe { time_sec, value: val, interpolation: Default::default() });
        }
    }
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

pub(crate) fn parse_mlt_time_map(raw: &str, fps: Rational) -> Vec<SpeedKeyframe> {
    let mut knots = Vec::new();
    for seg in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some(eq_idx) = seg.find('=') else {
            continue;
        };
        let (t_clean, _modifier) = strip_mlt_keyframe_modifier(&seg[..eq_idx]);
        let v_raw = seg[eq_idx + 1..].trim();
        if let (Some(tl_sec), Some(src_sec)) =
            (parse_mlt_time_to_secs(t_clean, fps), parse_f64_locale(v_raw))
        {
            knots.push(SpeedKeyframe::linear(tl_sec, src_sec));
        }
    }
    knots.sort_by(|a, b| a.timeline_sec.total_cmp(&b.timeline_sec));
    knots
}

pub(crate) fn classify_kdenlive_effect(match_name: &str, track_kind: TrackKind) -> (String, EffectCategory) {
    let lower = match_name.to_ascii_lowercase();
    let (friendly, cat) = match lower.as_str() {
        "avfilter.gblur" | "frei0r.iirblur" | "frei0r.squareblur" | "box_blur" => {
            ("Gaussian Blur", EffectCategory::Blur)
        }
        "frei0r.pixeliz0r" => ("Pixelize (Mosaic)", EffectCategory::Stylize),
        "frei0r.coloradj_rgb" => ("RGB Adjustment", EffectCategory::Color),
        "lift_gamma_gain" => ("Lift/Gamma/Gain", EffectCategory::Color),
        "frei0r.levels" | "avfilter.eq" | "brightness" | "gamma" | "saturation"
        | "frei0r.saturat0r" | "frei0r.colorbalance" | "avfilter.lut3d" | "frei0r.curves" => {
            (match_name, EffectCategory::Color)
        }
        "frei0r.select0r" | "chroma" | "chroma_hold" | "frei0r.bluescreen0r" => {
            ("Chroma Key", EffectCategory::Keying)
        }
        "vidstab" => ("Vidstab Stabilize", EffectCategory::Stabilization),
        "frei0r.sharpness" | "avfilter.unsharp" => ("Sharpen", EffectCategory::Stylize),
        "frei0r.vignette" | "vignette" => ("Vignette", EffectCategory::Stylize),
        "frei0r.defish0r" | "avfilter.lenscorrection" => ("Lens Correction", EffectCategory::Distort),
        _ => {
            let c = if track_kind == TrackKind::Audio {
                EffectCategory::Audio
            } else if lower.contains("blur") {
                EffectCategory::Blur
            } else if lower.contains("color")
                || lower.contains("lut")
                || lower.contains("grade")
                || lower.contains("whitebalance")
                || lower.contains("hue")
            {
                EffectCategory::Color
            } else if lower.contains("key") || lower.contains("chroma") || lower.contains("alpha") {
                EffectCategory::Keying
            } else if lower.contains("stab") {
                EffectCategory::Stabilization
            } else if lower.contains("distort") || lower.contains("wave") || lower.contains("lens") {
                EffectCategory::Distort
            } else if lower.contains("eq")
                || lower.contains("comp")
                || lower.contains("reverb")
                || lower.contains("noise")
                || lower.contains("gain")
                || lower.starts_with("ladspa.")
            {
                EffectCategory::Audio
            } else {
                EffectCategory::Other
            };
            (match_name, c)
        }
    };
    (friendly.to_string(), cat)
}

pub(crate) fn map_mlt_transition(
    mlt_service: &str,
    kdenlive_id: &str,
    resource: &str,
    kind: TrackKind,
    start_frame: i64,
    end_frame: i64,
) -> Transition {
    let id_lower = kdenlive_id.to_ascii_lowercase();
    let svc_lower = mlt_service.to_ascii_lowercase();
    let (name, effect_id) = if kind == TrackKind::Audio || id_lower == "mix" || svc_lower == "mix" {
        (
            "Constant Power".to_string(),
            "AE.ADBE Constant Power".to_string(),
        )
    } else if id_lower == "dissolve" || (svc_lower == "luma" && resource.trim().is_empty()) {
        (
            "Cross Dissolve".to_string(),
            "AE.ADBE Cross Dissolve".to_string(),
        )
    } else if id_lower == "wipe" || (svc_lower == "luma" && !resource.trim().is_empty()) {
        ("Wipe".to_string(), format!("kdenlive.wipe:{resource}"))
    } else if id_lower == "slide" {
        ("Slide".to_string(), "kdenlive.slide".to_string())
    } else {
        let label = if !kdenlive_id.is_empty() {
            kdenlive_id
        } else if !mlt_service.is_empty() {
            mlt_service
        } else {
            "Cross Dissolve"
        };
        (label.to_string(), format!("kdenlive.{label}"))
    };
    Transition {
        name,
        effect_id,
        start_frame,
        end_frame,
        alignment: "center".to_string(),
        ..Default::default()
    }
}

/// Parse an MLT `color` producer `resource` string (e.g. `0xRRGGBBAA`, `#RRGGBB`, `#AARRGGBB`,
/// or a named CSS color) into `SolidColorData`.
pub(crate) fn parse_mlt_color_resource(raw: &str) -> SolidColorData {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_ascii()
            && hex.len() == 8
            && let (Ok(r), Ok(g), Ok(b), Ok(a)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
                u8::from_str_radix(&hex[6..8], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: a as f64 / 255.0,
            };
        } else if hex.is_ascii()
            && hex.len() == 6
            && let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: 1.0,
            };
        }
    } else if let Some(hex) = s.strip_prefix('#') {
        if hex.is_ascii()
            && hex.len() == 8
            && let (Ok(a), Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
                u8::from_str_radix(&hex[6..8], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: a as f64 / 255.0,
            };
        } else if hex.is_ascii()
            && hex.len() == 6
            && let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: 1.0,
            };
        }
    }
    let rgb = match s.to_ascii_lowercase().as_str() {
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        "gray" | "grey" => [128, 128, 128],
        _ => [0, 0, 0],
    };
    SolidColorData {
        color_rgb: rgb,
        alpha: 1.0,
    }
}

