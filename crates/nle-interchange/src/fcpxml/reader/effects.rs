use super::context::ParseContext;
use super::keyframes::{
    has_keyframe_animation, parse_fcpxml_db, parse_fcpxml_fades, parse_fcpxml_mask_shape,
    parse_fcpxml_point_keyframes, parse_fcpxml_scalar_keyframes,
    parse_fcpxml_scalar_keyframes_unclamped,
};
use super::tracks::{FcpConformMode, TrackBuilder, parse_f64_pair};
use crate::fcpxml::color;
use crate::fcpxml::time::FcpTime;
use nle_core::{
    BlendMode, CornerPin, EffectCategory, EffectInstance, EffectParameter, LumetriData, Marker,
    MarkerScope, MarkerType, MaskBlendMode, MaskGeometry, MaskLayer, MotionTransform, Rational,
    ScalarKeyframe, TrackKind,
};
use roxmltree::Node;
use std::collections::BTreeMap;

impl ParseContext {
    pub(super) fn resolve_effect_ref(
        &self,
        filter_node: Node<'_, '_>,
        fallback_name: &str,
    ) -> (String, String) {
        let res_info = filter_node
            .attribute("ref")
            .and_then(|rid| self.effects.get(rid));
        let name = filter_node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| res_info.map(|e| e.name.clone()))
            .unwrap_or_else(|| fallback_name.to_string());
        let effect_id = res_info
            .map(|e| {
                if e.uid.is_empty() {
                    e.name.clone()
                } else {
                    format!("{} ({})", e.name, e.uid)
                }
            })
            .unwrap_or_else(|| name.clone());
        (name, effect_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn parse_clip_adjustments_and_effects(
        &mut self,
        node: Node<'_, '_>,
        clip_local_start: FcpTime,
        clip_dur: FcpTime,
        seq_fps: Rational,
        seq_width: u32,
        seq_height: u32,
        default_kind: TrackKind,
    ) -> ClipAdjustments {
        let mut motion = MotionTransform::default();
        let mut conform_mode = FcpConformMode::Fit;
        let mut explicit_conform = false;
        let mut opacity = 100.0_f64;
        let mut opacity_keyframes: Vec<ScalarKeyframe> = Vec::new();
        let mut blend_mode = BlendMode::Normal;
        let mut volume_db = 0.0_f64;
        let mut volume_keyframes: Vec<ScalarKeyframe> = Vec::new();
        let mut pan = 0.0_f64;
        let mut pan_keyframes: Vec<ScalarKeyframe> = Vec::new();
        let mut video_fade_in_frames = 0i64;
        let mut video_fade_out_frames = 0i64;
        let mut audio_fade_in_frames = 0i64;
        let mut audio_fade_out_frames = 0i64;
        let mut lumetri_effects: Vec<LumetriData> = Vec::new();
        let mut effects = Vec::new();
        // Resolve the clip's own media pixel dimensions for <mask-shape> coordinates
        // (FCP expresses Shape Mask Radius/Position in the clip's native pixel space,
        // falling back to sequence dimensions for Adjustment Clips / generators).
        let (mask_w, mask_h) = {
            let clip_fmt_id = node.attribute("format").or_else(|| {
                node.attribute("ref")
                    .and_then(|rid| self.assets.get(rid))
                    .and_then(|a| a.format_id.as_deref())
            });
            if let Some(fid) = clip_fmt_id
                && let Some(fmt) = self.formats.get(fid)
                && fmt.width > 0
                && fmt.height > 0
            {
                (fmt.width as f64, fmt.height as f64)
            } else {
                (seq_width.max(1) as f64, seq_height.max(1) as f64)
            }
        };
        let aspect = if seq_width > 0 && seq_height > 0 {
            seq_width as f64 / seq_height as f64
        } else {
            16.0 / 9.0
        };
        let clip_dur_sec = clip_dur.as_seconds().max(1e-3);
        // When FCP conforms a clip's frame rate (`<conform-rate srcFrameRate="24"/>` without
        // `scaleEnabled="0"`), effect & mask `<keyframe time="...">` values are stored in
        // conformed-rate time (`start * src_fps / seq_fps`).
        let kf_local_start = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("conform-rate"))
            .filter(|cr| cr.attribute("scaleEnabled") != Some("0"))
            .and_then(|cr| cr.attribute("srcFrameRate").and_then(|s| s.parse::<f64>().ok()))
            .filter(|&sf| sf.is_finite() && sf > 0.0 && seq_fps.as_f64() > 0.0)
            .map(|src_fps| {
                let scaled_sec = clip_local_start.as_seconds() * (src_fps / seq_fps.as_f64());
                FcpTime::new((scaled_sec * 10_000.0).round() as i128, 10_000)
            })
            .unwrap_or(clip_local_start);

        for child in node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "adjust-corners" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    let tl = child
                        .attribute("topLeft")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let tr = child
                        .attribute("topRight")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let bl = child
                        .attribute("botLeft")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let br = child
                        .attribute("botRight")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let cp = CornerPin {
                        top_left: tl,
                        top_right: tr,
                        bot_left: bl,
                        bot_right: br,
                    };
                    if !cp.is_identity() {
                        motion.corner_pin = Some(cp);
                    }
                }
                "adjust-conform" => {
                    explicit_conform = true;
                    conform_mode = match child.attribute("type").unwrap_or("fit") {
                        "fill" => FcpConformMode::Fill,
                        "none" => FcpConformMode::None,
                        _ => FcpConformMode::Fit,
                    };
                }
                "adjust-transform" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    if let Some(pos) = child.attribute("position") {
                        let vals = parse_f64_pair(pos);
                        if let Some((fx, fy)) = vals {
                            motion.position_x = (fx / 100.0) / aspect;
                            motion.position_y = fy / 100.0;
                        }
                    }
                    if let Some(sc) = child.attribute("scale")
                        && let Some((sx, sy)) = parse_f64_pair(sc)
                    {
                        if sx < 0.0 {
                            motion.flip_h = true;
                        }
                        if sy < 0.0 {
                            motion.flip_v = true;
                        }
                        let abs_x = sx.abs();
                        let abs_y = sy.abs();
                        motion.scale = abs_x * 100.0;
                        if (abs_x - abs_y).abs() > 1e-4 {
                            motion.scale_y = Some(abs_y * 100.0);
                        }
                    }
                    if let Some(rot) = child
                        .attribute("rotation")
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                    {
                        // FCPXML rotation is CCW-positive; IR rotation is CW-positive (Premiere convention)
                        motion.rotation = -rot;
                    }
                    if let Some(anc) = child.attribute("anchor")
                        && let Some((ax, ay)) = parse_f64_pair(anc)
                    {
                        motion.anchor_x = (ax / 100.0) / aspect;
                        motion.anchor_y = -(ay / 100.0);
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        match pname.as_str() {
                            "position" => {
                                let kfs = parse_fcpxml_point_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |fx, fy| ((fx / 100.0) / aspect, fy / 100.0),
                                );
                                if let Some(first) = kfs.first() {
                                    motion.position_x = first.x;
                                    motion.position_y = first.y;
                                }
                                if kfs.len() > 1 {
                                    motion.position_keyframes = kfs;
                                    motion.has_keyframes = true;
                                }
                            }
                            "scale" => {
                                let kfs = parse_fcpxml_point_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |sx, sy| (sx * 100.0, sy * 100.0),
                                );
                                if let Some(first) = kfs.first() {
                                    if first.x < 0.0 {
                                        motion.flip_h = true;
                                    }
                                    if first.y < 0.0 {
                                        motion.flip_v = true;
                                    }
                                    let ax = first.x.abs();
                                    let ay = first.y.abs();
                                    motion.scale = ax;
                                    if (ax - ay).abs() > 1e-2 {
                                        motion.scale_y = Some(ay);
                                    }
                                }
                                if kfs.len() > 1 {
                                    let non_uniform =
                                        kfs.iter().any(|k| (k.x.abs() - k.y.abs()).abs() > 1e-2);
                                    motion.scale_keyframes = kfs
                                        .iter()
                                        .map(|k| ScalarKeyframe {
                                            time_sec: k.time_sec,
                                            value: k.x.abs(),
                                            interpolation: Default::default(),
                                        })
                                        .collect();
                                    if non_uniform {
                                        motion.scale_y_keyframes = kfs
                                            .iter()
                                            .map(|k| ScalarKeyframe {
                                                time_sec: k.time_sec,
                                                value: k.y.abs(),
                                                interpolation: Default::default(),
                                            })
                                            .collect();
                                    }
                                    motion.has_keyframes = true;
                                }
                            }
                            "rotation" => {
                                let kfs = parse_fcpxml_scalar_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |s| s.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|r| -r),
                                );
                                if let Some(first) = kfs.first() {
                                    motion.rotation = first.value;
                                }
                                if kfs.len() > 1 {
                                    motion.rotation_keyframes = kfs;
                                    motion.has_keyframes = true;
                                }
                            }
                            "anchor" => {
                                let kfs = parse_fcpxml_point_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |ax, ay| ((ax / 100.0) / aspect, -(ay / 100.0)),
                                );
                                if let Some(first) = kfs.first() {
                                    motion.anchor_x = first.x;
                                    motion.anchor_y = first.y;
                                }
                                if kfs.len() > 1 {
                                    motion.anchor_keyframes = kfs;
                                    motion.has_keyframes = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    if has_keyframe_animation(child) {
                        motion.has_keyframes = true;
                    }
                }
                "adjust-crop" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    if let Some(trim) = child
                        .children()
                        .find(|n| n.is_element() && n.has_tag_name("trim-rect"))
                    {
                        if let Some(v) = trim
                            .attribute("left")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_left = (v / aspect).clamp(0.0, 100.0);
                        }
                        if let Some(v) = trim
                            .attribute("right")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_right = (v / aspect).clamp(0.0, 100.0);
                        }
                        if let Some(v) = trim
                            .attribute("top")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_top = v.clamp(0.0, 100.0);
                        }
                        if let Some(v) = trim
                            .attribute("bottom")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_bottom = v.clamp(0.0, 100.0);
                        }
                        for param in trim
                            .children()
                            .filter(|n| n.is_element() && n.has_tag_name("param"))
                        {
                            let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                            match pname.as_str() {
                                "left" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| (v / aspect).clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_left = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_left_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                "right" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| (v / aspect).clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_right = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_right_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                "top" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| v.clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_top = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_top_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                "bottom" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| v.clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_bottom = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_bottom_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if has_keyframe_animation(child) {
                        motion.has_keyframes = true;
                    }
                }
                "adjust-blend" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    if let Some(amt) = child
                        .attribute("amount")
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                    {
                        opacity = (amt * 100.0).clamp(0.0, 100.0);
                    }
                    let (fi, fo) = parse_fcpxml_fades(child, seq_fps);
                    if fi > 0 {
                        video_fade_in_frames = fi;
                    }
                    if fo > 0 {
                        video_fade_out_frames = fo;
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        if pname == "amount" || pname == "opacity" {
                            let (pfi, pfo) = parse_fcpxml_fades(param, seq_fps);
                            if pfi > 0 {
                                video_fade_in_frames = pfi;
                            }
                            if pfo > 0 {
                                video_fade_out_frames = pfo;
                            }
                            let kfs = parse_fcpxml_scalar_keyframes(
                                param,
                                kf_local_start,
                                clip_dur_sec,
                                |s| {
                                    s.trim()
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite())
                                        .map(|v| (v * 100.0).clamp(0.0, 100.0))
                                },
                            );
                            if let Some(first) = kfs.first() {
                                opacity = first.value;
                            }
                            if kfs.len() > 1 {
                                opacity_keyframes = kfs;
                            }
                        }
                    }
                    if let Some(mode) = child.attribute("mode").filter(|m| {
                        let low = m.trim().to_ascii_lowercase();
                        !low.is_empty() && low != "normal" && !low.ends_with("(normal)")
                    }) {
                        if let Some(bm) = BlendMode::parse_name(mode) {
                            blend_mode = bm;
                        } else {
                            effects.push(EffectInstance {
                                id: self.alloc_id("fx"),
                                match_name: "fcp.compositing".to_string(),
                                display_name: format!("Blend Mode ({mode})"),
                                category: EffectCategory::Transform,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: has_keyframe_animation(child),
                                parameters: vec![EffectParameter {
                                    id: "mode".to_string(),
                                    name: "Blend Mode".to_string(),
                                    value: mode.to_string(),
                                    is_animated: false,
                                }],
                                masks: Vec::new(),
                            });
                        }
                    }
                }
                "adjust-volume" => {
                    if let Some(amt) = child.attribute("amount").and_then(parse_fcpxml_db) {
                        volume_db = amt;
                    }
                    let (fi, fo) = parse_fcpxml_fades(child, seq_fps);
                    if fi > 0 {
                        audio_fade_in_frames = fi;
                    }
                    if fo > 0 {
                        audio_fade_out_frames = fo;
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        if pname == "amount" || pname == "volume" || pname.is_empty() {
                            let (pfi, pfo) = parse_fcpxml_fades(param, seq_fps);
                            if pfi > 0 {
                                audio_fade_in_frames = pfi;
                            }
                            if pfo > 0 {
                                audio_fade_out_frames = pfo;
                            }
                            let kfs = parse_fcpxml_scalar_keyframes_unclamped(
                                param,
                                kf_local_start,
                                clip_dur_sec,
                                parse_fcpxml_db,
                            );
                            if let Some(first) = kfs.first() {
                                volume_db = first.value;
                            }
                            if kfs.len() > 1 {
                                volume_keyframes = kfs;
                            }
                        }
                    }
                }
                "adjust-panner" => {
                    if let Some(amt) = child
                        .attribute("amount")
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                    {
                        pan = amt.clamp(-100.0, 100.0);
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        if pname == "amount" || pname == "pan" || pname.is_empty() {
                            let kfs = parse_fcpxml_scalar_keyframes(
                                param,
                                kf_local_start,
                                clip_dur_sec,
                                |s| {
                                    s.trim()
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite())
                                        .map(|v| v.clamp(-100.0, 100.0))
                                },
                            );
                            if let Some(first) = kfs.first() {
                                pan = first.value;
                            }
                            if kfs.len() > 1 {
                                pan_keyframes = kfs;
                            }
                        }
                    }
                }
                "adjust-stabilization" => {
                    let stab_type = child.attribute("type").unwrap_or("automatic");
                    let mut params = vec![EffectParameter {
                        id: "type".to_string(),
                        name: "Method".to_string(),
                        value: stab_type.to_string(),
                        is_animated: false,
                    }];
                    for p in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        if let Some(pname) = p.attribute("name") {
                            params.push(EffectParameter {
                                id: pname.to_string(),
                                name: pname.to_string(),
                                value: p.attribute("value").unwrap_or("").to_string(),
                                is_animated: has_keyframe_animation(p),
                            });
                        }
                    }
                    effects.push(EffectInstance {
                        id: self.alloc_id("fx"),
                        match_name: "fcp.stabilization".to_string(),
                        display_name: "Stabilization".to_string(),
                        category: EffectCategory::Stabilization,
                        media_kind: TrackKind::Video,
                        enabled: child.attribute("enabled").map(|s| s != "0").unwrap_or(true),
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: params,
                        masks: Vec::new(),
                    });
                }
                "adjust-voiceIsolation" => {
                    let amt = child.attribute("amount").unwrap_or("50");
                    effects.push(EffectInstance {
                        id: self.alloc_id("fx"),
                        match_name: "fcp.voice_isolation".to_string(),
                        display_name: "Voice Isolation".to_string(),
                        category: EffectCategory::Audio,
                        media_kind: TrackKind::Audio,
                        enabled: child.attribute("enabled").map(|s| s != "0").unwrap_or(true),
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![EffectParameter {
                            id: "amount".to_string(),
                            name: "Amount".to_string(),
                            value: amt.to_string(),
                            is_animated: false,
                        }],
                        masks: Vec::new(),
                    });
                }
                "adjust-EQ" => {
                    let mode = child.attribute("mode").unwrap_or("flat");
                    effects.push(EffectInstance {
                        id: self.alloc_id("fx"),
                        match_name: "fcp.eq".to_string(),
                        display_name: "EQ".to_string(),
                        category: EffectCategory::Audio,
                        media_kind: TrackKind::Audio,
                        enabled: child.attribute("enabled").map(|s| s != "0").unwrap_or(true),
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![EffectParameter {
                            id: "mode".to_string(),
                            name: "Preset".to_string(),
                            value: mode.to_string(),
                            is_animated: false,
                        }],
                        masks: Vec::new(),
                    });
                }
                "filter-video-mask" => {
                    let mask_fx_enabled =
                        child.attribute("enabled").map(|s| s != "0").unwrap_or(true);
                    let mut mask_names = Vec::new();
                    let mut parsed_masks = Vec::new();
                    for mnode in child
                        .children()
                        .filter(|n| n.is_element() && n.tag_name().name().starts_with("mask-"))
                    {
                        let mname = mnode
                            .attribute("name")
                            .unwrap_or(mnode.tag_name().name())
                            .to_string();
                        mask_names.push(mname.clone());
                        if mnode.has_tag_name("mask-shape")
                            && let Some(layer) = parse_fcpxml_mask_shape(
                                mnode,
                                &mname,
                                mask_w,
                                mask_h,
                                kf_local_start,
                                clip_dur_sec,
                            )
                        {
                            parsed_masks.push(layer);
                        } else if mnode.has_tag_name("mask-semantic") {
                            let label = mnode.attribute("type").unwrap_or("").to_string();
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
                            parsed_masks.push(MaskLayer {
                                name: mname,
                                enabled: mnode.attribute("enabled").map(|v| v != "0").unwrap_or(true),
                                blend_mode,
                                inverted: false,
                                opacity: 100.0,
                                feather: 0.0,
                                expansion: 0.0,
                                geometry: MaskGeometry::AiMask {
                                    ai_kind: nle_core::AiMaskKind::AutoMask,
                                    prompts: Vec::new(),
                                    subject_hint: (!label.is_empty()).then_some(label),
                                },
                                keyframes: Vec::new(),
                            });
                        }
                    }
                    let is_inverted = child
                        .attribute("inverted")
                        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                        .unwrap_or(false);
                    if is_inverted && !parsed_masks.is_empty() {
                        parsed_masks = color::invert_masks_for_outside_grade(&parsed_masks);
                    }
                    let inner_filters: Vec<Node<'_, '_>> = child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("filter-video"))
                        .collect();
                    let is_dual_color_pair = inner_filters.len() == 2
                        && inner_filters.iter().all(|f| {
                            f.attribute("ref")
                                .and_then(|rid| self.effects.get(rid))
                                .is_some_and(|e| {
                                    e.uid == color::FCP_COLOR_ADJUSTMENTS_UID
                                        || e.uid == color::FCP_MATCH_COLOR_UID
                                })
                        });
                    for (fidx, inner) in inner_filters.into_iter().enumerate() {
                        let uid = inner
                            .attribute("ref")
                            .and_then(|rid| self.effects.get(rid))
                            .map(|e| e.uid.clone())
                            .unwrap_or_default();
                        if color::is_fcp_color_effect_uid(&uid) {
                            if !mask_fx_enabled {
                                continue;
                            }
                            let masks_for_grade = if is_dual_color_pair && fidx == 1 {
                                color::invert_masks_for_outside_grade(&parsed_masks)
                            } else {
                                parsed_masks.clone()
                            };
                            if let Some(lum) = color::parse_fcpxml_color_filter(
                                inner,
                                &uid,
                                &masks_for_grade,
                            ) {
                                lumetri_effects.push(lum);
                            }
                            continue;
                        }
                        let mut fx = self.parse_filter_node(inner, TrackKind::Video);
                        fx.enabled &= mask_fx_enabled;
                        if !mask_names.is_empty() {
                            fx.parameters.push(EffectParameter {
                                id: "mask".to_string(),
                                name: "Mask".to_string(),
                                value: mask_names.join(", "),
                                is_animated: false,
                            });
                        }
                        if !parsed_masks.is_empty() {
                            if parsed_masks.iter().any(|m| m.is_tracked()) {
                                fx.is_animated = true;
                            }
                            fx.masks = parsed_masks.clone();
                        }
                        effects.push(fx);
                    }
                }
                "filter-video" | "filter-audio" => {
                    if child.has_tag_name("filter-video") {
                        let uid = child
                            .attribute("ref")
                            .and_then(|rid| self.effects.get(rid))
                            .map(|e| e.uid.clone())
                            .unwrap_or_default();
                        if color::is_fcp_color_effect_uid(&uid) {
                            if let Some(lum) =
                                color::parse_fcpxml_color_filter(child, &uid, &[])
                            {
                                lumetri_effects.push(lum);
                            }
                            continue;
                        }
                    }
                    let kind = if child.has_tag_name("filter-audio") {
                        TrackKind::Audio
                    } else {
                        default_kind
                    };
                    effects.push(self.parse_filter_node(child, kind));
                }
                _ => {}
            }
        }

        ClipAdjustments {
            motion,
            conform_mode,
            explicit_conform,
            opacity,
            opacity_keyframes,
            blend_mode,
            volume_db,
            volume_keyframes,
            pan,
            pan_keyframes,
            video_fade_in_frames,
            video_fade_out_frames,
            audio_fade_in_frames,
            audio_fade_out_frames,
            lumetri_effects,
            effects,
        }
    }

    pub(super) fn parse_filter_node(&mut self, child: Node<'_, '_>, kind: TrackKind) -> EffectInstance {
        let res_info = child.attribute("ref").and_then(|rid| self.effects.get(rid));
        let display_name = child
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| res_info.map(|e| e.name.clone()))
            .unwrap_or_else(|| "Effect".to_string());
        let match_name = res_info
            .filter(|e| !e.uid.is_empty())
            .map(|e| format!("fcp.{}:{}", display_name, e.uid))
            .unwrap_or_else(|| format!("fcp.{display_name}"));
        let enabled = child.attribute("enabled").map(|s| s != "0").unwrap_or(true);
        let mut parameters = Vec::new();
        let mut is_animated = false;
        for p in child
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("param"))
        {
            let anim = has_keyframe_animation(p);
            is_animated |= anim;
            if let Some(pname) = p.attribute("name") {
                parameters.push(EffectParameter {
                    id: p.attribute("key").unwrap_or(pname).to_string(),
                    name: pname.to_string(),
                    value: p.attribute("value").unwrap_or("").to_string(),
                    is_animated: anim,
                });
            }
        }
        let category = infer_fcp_effect_category(&display_name, &match_name, kind);
        EffectInstance {
            id: self.alloc_id("fx"),
            match_name,
            display_name,
            category,
            media_kind: kind,
            enabled,
            is_intrinsic: false,
            is_animated,
            parameters,
            masks: Vec::new(),
        }
    }

    pub(super) fn collect_item_markers(
        &self,
        node: Node<'_, '_>,
        item_timeline_offset: FcpTime,
        item_local_start: FcpTime,
        tb: &TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        for child in node.children().filter(|n| n.is_element()) {
            let tag = child.tag_name().name();
            if !matches!(tag, "marker" | "chapter-marker") {
                continue;
            }
            let m_start = child
                .attribute("start")
                .and_then(FcpTime::parse)
                .unwrap_or(item_local_start);
            let m_dur = child
                .attribute("duration")
                .and_then(FcpTime::parse)
                .unwrap_or(FcpTime::ZERO);

            let timeline_pos = item_timeline_offset + (m_start - item_local_start);
            let frame = (timeline_pos - tb.tc_start).to_frames(tb.seq_fps).max(0);
            let duration_frames = m_dur.to_frames(tb.seq_fps).max(1);

            let name = child
                .attribute("value")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(if tag == "chapter-marker" {
                    "Chapter"
                } else {
                    "Marker"
                })
                .to_string();
            let comment = child.attribute("note").unwrap_or("").to_string();
            let color = if tag == "chapter-marker" {
                "Orange"
            } else {
                match child.attribute("completed") {
                    Some("0") => "Red",
                    Some("1") => "Green",
                    _ => "Blue",
                }
            }
            .to_string();

            markers.push(Marker {
                frame,
                duration_frames,
                name,
                comment,
                color,
                scope: MarkerScope::Sequence,
                marker_type: if tag == "chapter-marker" {
                    MarkerType::Chapter
                } else {
                    MarkerType::Comment
                },
                ..Default::default()
            });
        }
    }
}


pub(super) struct ClipAdjustments {
    pub(super) motion: MotionTransform,
    pub(super) conform_mode: FcpConformMode,
    pub(super) explicit_conform: bool,
    pub(super) opacity: f64,
    pub(super) opacity_keyframes: Vec<ScalarKeyframe>,
    pub(super) blend_mode: BlendMode,
    pub(super) volume_db: f64,
    pub(super) volume_keyframes: Vec<ScalarKeyframe>,
    pub(super) pan: f64,
    pub(super) pan_keyframes: Vec<ScalarKeyframe>,
    pub(super) video_fade_in_frames: i64,
    pub(super) video_fade_out_frames: i64,
    pub(super) audio_fade_in_frames: i64,
    pub(super) audio_fade_out_frames: i64,
    pub(super) lumetri_effects: Vec<LumetriData>,
    pub(super) effects: Vec<EffectInstance>,
}


pub(super) fn infer_fcp_effect_category(name: &str, match_name: &str, kind: TrackKind) -> EffectCategory {
    if kind == TrackKind::Audio {
        return EffectCategory::Audio;
    }
    let lower = format!("{name} {match_name}").to_ascii_lowercase();
    if lower.contains("color")
        || lower.contains("lut")
        || lower.contains("hue")
        || lower.contains("curves")
    {
        EffectCategory::Color
    } else if lower.contains("blur") || lower.contains("defocus") {
        EffectCategory::Blur
    } else if lower.contains("keyer") || lower.contains("key") || lower.contains("matte") {
        EffectCategory::Keying
    } else if lower.contains("stabiliz") {
        EffectCategory::Stabilization
    } else if lower.contains("sharpen")
        || lower.contains("vignette")
        || lower.contains("glow")
        || lower.contains("pixellate")
        || lower.contains("mosaic")
    {
        EffectCategory::Stylize
    } else if lower.contains("distort") || lower.contains("corner") || lower.contains("fisheye") {
        EffectCategory::Distort
    } else if lower.contains("title") || lower.contains("text") {
        EffectCategory::Title
    } else {
        EffectCategory::Plugin
    }
}


/// Extract `<param name="..." value="..."/>` entries from an FCPXML `<filter-video>` or
/// `<filter-audio>` transition child, normalizing `"Direction"` into `"direction"` (`left`/`right`/`up`/`down`).
pub(super) fn extract_fcpxml_transition_params(filter_node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for p in filter_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("param"))
    {
        let Some(name) = p.attribute("name").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(val) = p.attribute("value").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if name.eq_ignore_ascii_case("Graphics HDR Level") {
            continue;
        }
        out.insert(name.to_string(), val.to_string());
        if name.eq_ignore_ascii_case("Direction") {
            let lower = val.to_ascii_lowercase();
            let dir = if lower.contains("left to right") {
                Some("right")
            } else if lower.contains("right to left") {
                Some("left")
            } else if lower.contains("bottom to top") {
                Some("up")
            } else if lower.contains("top to bottom") {
                Some("down")
            } else if lower.contains("right") {
                Some("right")
            } else if lower.contains("left") {
                Some("left")
            } else if lower.contains("up") || lower.contains("top") {
                Some("up")
            } else if lower.contains("down") || lower.contains("bottom") {
                Some("down")
            } else {
                None
            };
            if let Some(d) = dir {
                out.insert("direction".to_string(), d.to_string());
            }
        }
    }
    out
}
