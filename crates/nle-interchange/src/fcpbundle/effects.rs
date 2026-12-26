use super::audio::extract_ozml_curve_value;
use super::bplist::PlistValue;
use super::graph::EventGraph;
use super::masks::{
    BundleTrackerTrack, collect_bundle_trackers, parse_bundle_mask_node,
    parse_ozml_motion_effect_values,
};
use crate::fcpxml::color::{
    FCP_COLOR_CORRECTION_UID, invert_masks_for_outside_grade, is_fcp_color_effect_uid,
    parse_ozml_color_effect,
};
use nle_core::{
    BlendMode, EffectCategory, EffectInstance, EffectParameter, LumetriData, MotionTransform,
    TrackKind,
};
use roxmltree::Document;
use std::collections::{HashMap, HashSet};

pub(super) fn extract_bundle_effects(
    graph: &EventGraph,
    stack_pks: &[i64],
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
    next_id: &mut usize,
) -> (
    MotionTransform,
    f64,
    BlendMode,
    f64,
    Vec<EffectInstance>,
    Vec<LumetriData>,
) {
    let mut motion = MotionTransform::default();
    let mut opacity = 100.0_f64;
    let mut blend_mode = BlendMode::Normal;
    let mut volume_db = 0.0_f64;
    let mut effects = Vec::new();
    let mut lumetri_effects = Vec::new();
    let mut visited = HashSet::new();
    let trackers = collect_bundle_trackers(graph, stack_pks, seq_width, seq_height, clip_start_sec);

    for &spk in stack_pks {
        let mut fx_pks = graph.named_child_items(spk, "intrinsicEffects");
        fx_pks.extend(graph.named_child_items(spk, "effects"));

        for fx_pk in fx_pks {
            if !visited.insert(fx_pk) {
                continue;
            }
            process_bundle_effect_node(
                graph,
                fx_pk,
                &trackers,
                seq_width,
                seq_height,
                clip_start_sec,
                &mut motion,
                &mut opacity,
                &mut blend_mode,
                &mut volume_db,
                &mut effects,
                &mut lumetri_effects,
                next_id,
                &mut visited,
                0,
            );
        }
    }

    for (idx, lum) in lumetri_effects.iter_mut().enumerate() {
        lum.order = idx;
    }

    (motion, opacity, blend_mode, volume_db, effects, lumetri_effects)
}

const MAX_BUNDLE_EFFECT_DEPTH: usize = 64;

#[allow(clippy::too_many_arguments)]
pub(super) fn process_bundle_effect_node(
    graph: &EventGraph,
    fx_pk: i64,
    trackers: &HashMap<String, BundleTrackerTrack>,
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
    motion: &mut MotionTransform,
    opacity: &mut f64,
    blend_mode: &mut BlendMode,
    volume_db: &mut f64,
    effects: &mut Vec<EffectInstance>,
    lumetri_effects: &mut Vec<LumetriData>,
    next_id: &mut usize,
    visited: &mut HashSet<i64>,
    depth: usize,
) {
    if depth >= MAX_BUNDLE_EFFECT_DEPTH {
        return;
    }
    let Some(node) = graph.nodes.get(&fx_pk) else {
        return;
    };
    let Some(pl) = &node.plist else {
        return;
    };

    match node.ztype.as_str() {
        "FFHeXForm3DEffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_transform(xml_bytes, seq_width, seq_height, motion);
            }
        }
        "FFHeCropEffect" | "FFCropEffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_crop(xml_bytes, seq_width, seq_height, motion);
            }
        }
        "FFHeBlendEffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_blend(xml_bytes, opacity, blend_mode, effects, next_id);
            }
        }
        "FFAudioGainEffect" | "FFHeAudioGainEffect" | "FFAudioGain" => {
            if let Some(db) = pl
                .get("amount")
                .or_else(|| pl.get("gain"))
                .or_else(|| pl.get("volume"))
                .and_then(PlistValue::as_f64)
                .filter(|v| v.is_finite())
            {
                *volume_db = db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
            } else if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_audio_gain(xml_bytes, volume_db);
            }
        }
        "FFStabilizationEffect" => {
            let id = format!("fcpb-fx-{}", *next_id);
            *next_id += 1;
            effects.push(EffectInstance {
                id,
                match_name: "fcp.stabilization".to_string(),
                display_name: "Stabilization".to_string(),
                category: EffectCategory::Stabilization,
                media_kind: TrackKind::Video,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: vec![EffectParameter {
                    id: "type".to_string(),
                    name: "Method".to_string(),
                    value: "automatic".to_string(),
                    is_animated: false,
                }],
                masks: Vec::new(),
            });
        }
        "FFSingleMaskedEffect" => {
            let mut parsed_masks = Vec::new();
            for mask_pk in graph.named_child_items(fx_pk, "masks") {
                if let Some(m) = parse_bundle_mask_node(
                    graph,
                    mask_pk,
                    trackers,
                    seq_width,
                    seq_height,
                    clip_start_sec,
                ) {
                    parsed_masks.push(m);
                }
            }
            let start_idx = effects.len();
            let lum_start_idx = lumetri_effects.len();
            for wrapped_pk in graph.named_child_items(fx_pk, "wrappedEffect") {
                if visited.insert(wrapped_pk) {
                    process_bundle_effect_node(
                        graph,
                        wrapped_pk,
                        trackers,
                        seq_width,
                        seq_height,
                        clip_start_sec,
                        motion,
                        opacity,
                        blend_mode,
                        volume_db,
                        effects,
                        lumetri_effects,
                        next_id,
                        visited,
                        depth + 1,
                    );
                }
            }
            if !parsed_masks.is_empty() {
                for fx in &mut effects[start_idx..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        fx.is_animated = true;
                    }
                    fx.masks.extend(parsed_masks.iter().cloned());
                }
                for lum in &mut lumetri_effects[lum_start_idx..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        lum.is_animated = true;
                    }
                    lum.masks.extend(parsed_masks.iter().cloned());
                }
            }
        }
        "FFInnerOuterCorrectionBaseEffect" | "FFInnerOuterCorrectionEffect" => {
            let mut parsed_masks = Vec::new();
            for mask_pk in graph.named_child_items(fx_pk, "masks") {
                if let Some(m) = parse_bundle_mask_node(
                    graph,
                    mask_pk,
                    trackers,
                    seq_width,
                    seq_height,
                    clip_start_sec,
                ) {
                    parsed_masks.push(m);
                }
            }
            let inner_fx_start = effects.len();
            let inner_lum_start = lumetri_effects.len();
            for inner_pk in graph.named_child_items(fx_pk, "innerCorrection") {
                if visited.insert(inner_pk) {
                    process_bundle_effect_node(
                        graph,
                        inner_pk,
                        trackers,
                        seq_width,
                        seq_height,
                        clip_start_sec,
                        motion,
                        opacity,
                        blend_mode,
                        volume_db,
                        effects,
                        lumetri_effects,
                        next_id,
                        visited,
                        depth + 1,
                    );
                }
            }
            if !parsed_masks.is_empty() {
                for fx in &mut effects[inner_fx_start..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        fx.is_animated = true;
                    }
                    fx.masks.extend(parsed_masks.iter().cloned());
                }
                for lum in &mut lumetri_effects[inner_lum_start..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        lum.is_animated = true;
                    }
                    lum.masks.extend(parsed_masks.iter().cloned());
                }
            }
            let outer_fx_start = effects.len();
            let outer_lum_start = lumetri_effects.len();
            for outer_pk in graph.named_child_items(fx_pk, "outerCorrection") {
                if visited.insert(outer_pk) {
                    process_bundle_effect_node(
                        graph,
                        outer_pk,
                        trackers,
                        seq_width,
                        seq_height,
                        clip_start_sec,
                        motion,
                        opacity,
                        blend_mode,
                        volume_db,
                        effects,
                        lumetri_effects,
                        next_id,
                        visited,
                        depth + 1,
                    );
                }
            }
            if !parsed_masks.is_empty() {
                let outer_masks = invert_masks_for_outside_grade(&parsed_masks);
                for fx in &mut effects[outer_fx_start..] {
                    if outer_masks.iter().any(|m| m.is_tracked()) {
                        fx.is_animated = true;
                    }
                    fx.masks.extend(outer_masks.iter().cloned());
                }
                for lum in &mut lumetri_effects[outer_lum_start..] {
                    if outer_masks.iter().any(|m| m.is_tracked()) {
                        lum.is_animated = true;
                    }
                    lum.masks.extend(outer_masks.iter().cloned());
                }
            }
        }
        "FFColorCorrectionHDREffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                let display_name = pl
                    .get("displayName")
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Color Correction");
                if let Some(lum) =
                    parse_ozml_color_effect(FCP_COLOR_CORRECTION_UID, display_name, xml_bytes, &[])
                {
                    lumetri_effects.push(lum);
                }
            }
        }
        "FFEffectBundleInternalBundle" => {
            let effect_id = pl
                .get("effectID")
                .and_then(PlistValue::as_str)
                .unwrap_or("");
            if effect_id.eq_ignore_ascii_case("EQ.audio.effectBundle")
                || pl
                    .get("displayName")
                    .and_then(PlistValue::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case("EQ"))
            {
                let preset_name = graph
                    .named_child_items(fx_pk, "effectBundleParts")
                    .into_iter()
                    .find_map(|ppk| {
                        graph
                            .nodes
                            .get(&ppk)
                            .and_then(|n| n.plist.as_ref())
                            .and_then(|p| p.get("name"))
                            .and_then(PlistValue::as_str)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_ascii_lowercase().replace(' ', "_"))
                    })
                    .unwrap_or_else(|| "flat".to_string());
                let id = format!("fcpb-fx-{}", *next_id);
                *next_id += 1;
                effects.push(EffectInstance {
                    id,
                    match_name: "fcp.eq".to_string(),
                    display_name: "EQ".to_string(),
                    category: EffectCategory::Audio,
                    media_kind: TrackKind::Audio,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "mode".to_string(),
                        name: "Preset".to_string(),
                        value: preset_name,
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
            }
        }
        "FFMotionEffect" | "FFFxPlugEffect" | "FFAudioUnitEffect" | "FFNoiseReduction" => {
            let raw_display_name = pl
                .get("displayName")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Effect")
                .to_string();
            if node.ztype == "FFAudioUnitEffect"
                && raw_display_name.eq_ignore_ascii_case("AUSoundIsolation")
            {
                let wet_dry = pl
                    .get("channelData")
                    .and_then(PlistValue::as_bytes)
                    .and_then(|b| extract_ozml_curve_value(b, "Wet/Dry Mix"))
                    .map(|v| format!("{}", v.round() as i64))
                    .unwrap_or_else(|| "50".to_string());
                let id = format!("fcpb-fx-{}", *next_id);
                *next_id += 1;
                effects.push(EffectInstance {
                    id,
                    match_name: "fcp.voice_isolation".to_string(),
                    display_name: "Voice Isolation".to_string(),
                    category: EffectCategory::Audio,
                    media_kind: TrackKind::Audio,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "amount".to_string(),
                        name: "Amount".to_string(),
                        value: wet_dry,
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
                return;
            }
            let display_name = raw_display_name;
            let effect_id = pl
                .get("effectID")
                .and_then(PlistValue::as_str)
                .unwrap_or("");
            if node.ztype == "FFFxPlugEffect" && is_fcp_color_effect_uid(effect_id) {
                if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes)
                    && let Some(lum) =
                        parse_ozml_color_effect(effect_id, &display_name, xml_bytes, &[])
                {
                    lumetri_effects.push(lum);
                }
                return;
            }
            let is_audio = node.ztype == "FFAudioUnitEffect"
                || pl
                    .get("effectType")
                    .and_then(PlistValue::as_str)
                    .map(|t| t.contains("audio"))
                    .unwrap_or(false);
            let match_name = if effect_id.is_empty() {
                format!("fcp.{display_name}")
            } else {
                format!("fcp.{display_name}:{effect_id}")
            };
            let parameters = parse_ozml_motion_effect_values(graph, fx_pk);
            let is_animated = parameters.iter().any(|p| p.is_animated);
            let lower_dn = display_name.to_ascii_lowercase();
            let category = if is_audio {
                EffectCategory::Audio
            } else if lower_dn.contains("gaussian") || lower_dn.contains("blur") {
                EffectCategory::Blur
            } else if lower_dn.contains("pixellate") || lower_dn.contains("mosaic") {
                EffectCategory::Stylize
            } else {
                EffectCategory::Plugin
            };
            let id = format!("fcpb-fx-{}", *next_id);
            *next_id += 1;
            effects.push(EffectInstance {
                id,
                match_name,
                display_name,
                category,
                media_kind: if is_audio {
                    TrackKind::Audio
                } else {
                    TrackKind::Video
                },
                enabled: true,
                is_intrinsic: false,
                is_animated,
                parameters,
                masks: Vec::new(),
            });
        }
        _ => {}
    }
}

pub(super) fn parse_ozml_transform(
    xml_bytes: &[u8],
    seq_width: u32,
    seq_height: u32,
    motion: &mut MotionTransform,
) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };
    let aspect = if seq_width > 0 && seq_height > 0 {
        seq_width as f64 / seq_height as f64
    } else {
        16.0 / 9.0
    };

    let mut scale_x: Option<f64> = None;
    let mut scale_y: Option<f64> = None;

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("");
        let parent_name = param
            .parent()
            .and_then(|p| p.attribute("name"))
            .unwrap_or("");
        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let Some(val) = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };

        match (parent_name, pname) {
            ("Rotation", "Z") => {
                // OZML Rotation Z is stored in radians (CCW-positive) -> IR degrees (CW-positive)
                motion.rotation = -val.to_degrees();
            }
            ("Scale (All)", "Scale X") => scale_x = Some(val),
            ("Scale (All)", "Scale Y") => scale_y = Some(val),
            ("Position", "X") => motion.position_x = (val / 100.0) / aspect,
            ("Position", "Y") => motion.position_y = val / 100.0,
            _ => {}
        }
    }

    if scale_x.is_some() || scale_y.is_some() {
        let sx = scale_x.unwrap_or(1.0);
        let sy = scale_y.unwrap_or(sx);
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
}

pub(super) fn parse_ozml_crop(
    xml_bytes: &[u8],
    seq_width: u32,
    seq_height: u32,
    motion: &mut MotionTransform,
) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };
    let aspect = if seq_width > 0 && seq_height > 0 {
        seq_width as f64 / seq_height as f64
    } else {
        16.0 / 9.0
    };

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("");
        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let Some(val) = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        if !val.is_finite() || val.abs() < 1e-6 {
            continue;
        }
        match pname {
            "Left" => motion.crop_left = (val / aspect).clamp(0.0, 100.0),
            "Right" => motion.crop_right = (val / aspect).clamp(0.0, 100.0),
            "Top" => motion.crop_top = val.clamp(0.0, 100.0),
            "Bottom" => motion.crop_bottom = val.clamp(0.0, 100.0),
            _ => {}
        }
    }
}

pub(super) fn parse_ozml_audio_gain(xml_bytes: &[u8], volume_db: &mut f64) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };
    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
        if (pname == "volume" || pname == "gain" || pname == "amount" || pname == "level")
            && let Some(val) = param
                .children()
                .find(|n| n.is_element() && n.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        {
            *volume_db = val.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
            return;
        }
    }
}

pub(super) fn parse_ozml_blend(
    xml_bytes: &[u8],
    opacity: &mut f64,
    blend_mode: &mut BlendMode,
    effects: &mut Vec<EffectInstance>,
    next_id: &mut usize,
) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("");
        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let Some(val) = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        if pname == "Opacity" {
            let pct = if val <= 1.0 { val * 100.0 } else { val };
            *opacity = pct.clamp(0.0, 100.0);
        } else if pname == "Blend Mode" && val.round() as i64 != 0 {
            let code = val.round() as i64;
            if let Some(bm) = BlendMode::from_fcp_code(code) {
                *blend_mode = bm;
            } else {
                let mode_label = fcp_blend_mode_name(code);
                let id = format!("fcpb-fx-{}", *next_id);
                *next_id += 1;
                effects.push(EffectInstance {
                    id,
                    match_name: "fcp.compositing".to_string(),
                    display_name: format!("Blend Mode ({mode_label})"),
                    category: EffectCategory::Transform,
                    media_kind: TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "mode".to_string(),
                        name: "Blend Mode".to_string(),
                        value: mode_label,
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
            }
        }
    }
}

pub(super) fn fcp_blend_mode_name(code: i64) -> String {
    match code {
        0 => "0 (Normal)".to_string(),
        2 => "2 (Subtract)".to_string(),
        3 => "3 (Multiply)".to_string(),
        4 => "4 (Screen)".to_string(),
        5 => "5 (Darken)".to_string(),
        6 => "6 (Lighten)".to_string(),
        7 => "7 (Add)".to_string(),
        14 => "14 (Overlay)".to_string(),
        15 => "15 (Soft Light)".to_string(),
        16 => "16 (Hard Light)".to_string(),
        17 => "17 (Color Dodge)".to_string(),
        18 => "18 (Color Burn)".to_string(),
        21 => "21 (Difference)".to_string(),
        22 => "22 (Exclusion)".to_string(),
        other => format!("{other}"),
    }
}
