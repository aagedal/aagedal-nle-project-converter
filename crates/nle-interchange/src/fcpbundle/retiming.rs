use super::bplist::PlistValue;
use super::graph::EventGraph;
use super::masks::parse_ozml_rational_time_sec;
use super::multicam::collect_angle_video_effect_stacks;
use crate::fcpxml::time::FcpTime;
use nle_core::{
    MotionTransform, Rational, RetimeInterpolation, SpeedKeyframe, slice_speed_curve,
};
use roxmltree::Document;

pub(super) struct BundleRetiming {
    pub(super) speed_percent: f64,
    pub(super) reversed: bool,
    pub(super) speed_keyframes: Vec<SpeedKeyframe>,
    pub(super) retime_interpolation: RetimeInterpolation,
    pub(super) maintain_audio_pitch: Option<bool>,
    pub(super) source_range_sec: Option<(f64, f64)>,
    pub(super) freeze_hold_sec: Option<f64>,
}

impl Default for BundleRetiming {
    fn default() -> Self {
        Self {
            speed_percent: 100.0,
            reversed: false,
            speed_keyframes: Vec::new(),
            retime_interpolation: RetimeInterpolation::Default,
            maintain_audio_pitch: None,
            source_range_sec: None,
            freeze_hold_sec: None,
        }
    }
}

pub(super) fn resolve_bundle_source_frames(
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
    asset_start: FcpTime,
    fps: Rational,
    retiming: &BundleRetiming,
) -> (i64, i64) {
    let fps_f = fps.as_f64().max(1.0);
    let asset_start_sec = asset_start.as_seconds();
    if let Some(hold_sec) = retiming.freeze_hold_sec {
        let h = ((hold_sec - asset_start_sec).max(0.0) * fps_f).round() as i64;
        return (h, h.saturating_add(1));
    }
    if let Some((s_min, s_max)) = retiming.source_range_sec {
        let s_in = ((s_min - asset_start_sec).max(0.0) * fps_f).round() as i64;
        let s_out = (((s_max - asset_start_sec).max(0.0) * fps_f).round() as i64)
            .max(s_in.saturating_add(1));
        return (s_in, s_out);
    }
    let src_in = (clipped_start - asset_start).to_frames(fps).max(0);
    let src_out = ((clipped_start + clipped_dur) - asset_start)
        .to_frames(fps)
        .max(src_in.saturating_add(1));
    (src_in, src_out)
}

pub(super) fn offset_bundle_speed_keyframes(kfs: &[SpeedKeyframe], base_start: FcpTime) -> Vec<SpeedKeyframe> {
    if kfs.is_empty() {
        return Vec::new();
    }
    let base_sec = base_start.as_seconds();
    kfs.iter()
        .map(|kf| SpeedKeyframe {
            timeline_sec: kf.timeline_sec,
            source_sec: (kf.source_sec - base_sec).max(0.0),
            ease_in_sec: kf.ease_in_sec,
            ease_out_sec: kf.ease_out_sec,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BundleSpatialConform {
    Fit,
    Fill,
    None,
}

pub(super) fn extract_bundle_spatial_conform_mode(pl: &PlistValue) -> BundleSpatialConform {
    if let Some(v) = pl.get("spatialConformType").and_then(PlistValue::as_i64) {
        return match v {
            1 => BundleSpatialConform::Fill,
            2 => BundleSpatialConform::None,
            _ => BundleSpatialConform::Fit,
        };
    }
    if let Some(s) = pl.get("spatialConformType").and_then(PlistValue::as_str) {
        return match s.trim().to_ascii_lowercase().as_str() {
            "fill" => BundleSpatialConform::Fill,
            "none" => BundleSpatialConform::None,
            _ => BundleSpatialConform::Fit,
        };
    }
    BundleSpatialConform::Fit
}

pub(super) fn apply_bundle_spatial_conform(
    motion: &mut MotionTransform,
    mode: BundleSpatialConform,
    src_w: u32,
    src_h: u32,
    seq_w: u32,
    seq_h: u32,
) {
    if mode == BundleSpatialConform::None
        || src_w == 0
        || src_h == 0
        || seq_w == 0
        || seq_h == 0
        || (src_w == seq_w && src_h == seq_h)
    {
        return;
    }
    let rx = seq_w as f64 / src_w as f64;
    let ry = seq_h as f64 / src_h as f64;
    let factor = match mode {
        BundleSpatialConform::Fit => rx.min(ry),
        BundleSpatialConform::Fill => rx.max(ry),
        BundleSpatialConform::None => 1.0,
    };
    if !factor.is_finite() || factor <= 1e-6 || (factor - 1.0).abs() <= 1e-6 {
        return;
    }
    motion.scale *= factor;
    if let Some(sy) = motion.scale_y.as_mut() {
        *sy *= factor;
    }
    for kf in &mut motion.scale_keyframes {
        kf.value *= factor;
    }
    for kf in &mut motion.scale_y_keyframes {
        kf.value *= factor;
    }
}

/// Parse Final Cut Pro OZML `FFRetimingVideoEffect` (`FFRetime`) / `FFRetimingAudioEffect`
/// (`FFRetimeAudio`) `channelData` XML.
pub(super) fn parse_ozml_retiming(
    xml_bytes: &[u8],
) -> Option<(Vec<SpeedKeyframe>, RetimeInterpolation, Option<bool>)> {
    let text = std::str::from_utf8(xml_bytes).ok()?;
    let cleaned = nle_core::strip_safe_xml_doctype(text).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;

    let mut raw_pts: Vec<(f64, f64, Option<f64>, Option<f64>)> = Vec::new();
    let mut interp = RetimeInterpolation::Default;
    let mut preserve_pitch: Option<bool> = None;

    for param in doc.descendants().filter(|n| n.has_tag_name("parameter")) {
        let name = param.attribute("name").unwrap_or("");
        let pid = param.attribute("id").unwrap_or("");
        if name == "Time Map" || pid == "1002" {
            if let Some(curve) = param.children().find(|n| n.has_tag_name("curve")) {
                for kp in curve.children().filter(|n| n.has_tag_name("keypoint")) {
                    let t = kp
                        .children()
                        .find(|n| n.has_tag_name("time"))
                        .and_then(|n| n.text())
                        .and_then(parse_ozml_rational_time_sec);
                    let v = kp
                        .children()
                        .find(|n| n.has_tag_name("value"))
                        .and_then(|n| n.text())
                        .and_then(|s| s.trim().parse::<f64>().ok());
                    let in_tan = kp
                        .children()
                        .find(|n| n.has_tag_name("inputTangentValue"))
                        .and_then(|n| n.text())
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .filter(|x| x.is_finite() && *x > 1e-6);
                    let out_tan = kp
                        .children()
                        .find(|n| n.has_tag_name("outputTangentValue"))
                        .and_then(|n| n.text())
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .filter(|x| x.is_finite() && *x > 1e-6);
                    if let (Some(t_sec), Some(src_sec)) = (t, v)
                        && t_sec.is_finite()
                        && src_sec.is_finite()
                    {
                        raw_pts.push((t_sec, src_sec, in_tan, out_tan));
                    }
                }
            }
        } else if name == "Frame Sampling" || pid == "1003" {
            if let Some(val) = param
                .children()
                .find(|n| n.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                interp = match val {
                    0 => RetimeInterpolation::Default,
                    1 => RetimeInterpolation::FrameSampling,
                    2 => RetimeInterpolation::FrameBlending,
                    3..=6 => RetimeInterpolation::OpticalFlow,
                    _ => RetimeInterpolation::Default,
                };
            }
        } else if (name == "Preserve Pitch" || pid == "1016")
            && let Some(val) = param
                .children()
                .find(|n| n.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.trim().parse::<i32>().ok())
        {
            preserve_pitch = Some(val != 0);
        }
    }

    if raw_pts.len() < 2 {
        return None;
    }
    raw_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Convert FCP OZML tangent fractions (`inputTangentValue` / `outputTangentValue` > 0)
    // into ease-in / ease-out durations in seconds along incoming / outgoing segments.
    let n = raw_pts.len();
    let mut knots = Vec::with_capacity(n);
    for i in 0..n {
        let (t, v, in_frac, out_frac) = raw_pts[i];
        let ease_in = if i > 0 {
            in_frac
                .map(|f| f * (t - raw_pts[i - 1].0).max(0.0))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let ease_out = if i + 1 < n {
            out_frac
                .map(|f| f * (raw_pts[i + 1].0 - t).max(0.0))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        knots.push(SpeedKeyframe::eased(t, v, ease_in, ease_out));
    }

    Some((knots, interp, preserve_pitch))
}

pub(super) fn extract_bundle_retiming(
    graph: &EventGraph,
    clip_pk: i64,
    clip_pl: &PlistValue,
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
) -> BundleRetiming {
    // 1. Primary: Inspect FCP 11 FFRetimingVideoEffect / FFRetimingAudioEffect inside the
    //    clip's own videoEffects / videoEffectsDict (for FFAnchoredAngle) / audioEffects stacks
    //    (ignoring child FFAnchoredMediaComponent stacks, which hold identity 100% retiming).
    let mut clip_stacks = graph.named_child_items(clip_pk, "videoEffects");
    let active_video_angle = clip_pl
        .get("videoAngle")
        .and_then(PlistValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    clip_stacks.extend(collect_angle_video_effect_stacks(
        graph,
        clip_pk,
        active_video_angle,
    ));
    clip_stacks.extend(graph.named_child_items(clip_pk, "audioEffects"));

    let mut video_knots: Option<Vec<SpeedKeyframe>> = None;
    let mut audio_knots: Option<Vec<SpeedKeyframe>> = None;
    let mut retime_interp = RetimeInterpolation::Default;
    let mut maintain_audio_pitch: Option<bool> = None;

    for spk in clip_stacks {
        let mut fx_pks = graph.named_child_items(spk, "intrinsicEffects");
        fx_pks.extend(graph.named_child_items(spk, "effects"));
        for fx_pk in fx_pks {
            let Some(fx_node) = graph.nodes.get(&fx_pk) else {
                continue;
            };
            let is_v_retime = fx_node.ztype == "FFRetimingVideoEffect";
            let is_a_retime = fx_node.ztype == "FFRetimingAudioEffect";
            if !is_v_retime && !is_a_retime {
                continue;
            }
            let Some(fx_pl) = &fx_node.plist else {
                continue;
            };
            let Some(xml_bytes) = fx_pl.get("channelData").and_then(PlistValue::as_bytes) else {
                continue;
            };
            if let Some((knots, interp, pitch)) = parse_ozml_retiming(xml_bytes) {
                if is_v_retime {
                    video_knots = Some(knots);
                    if interp != RetimeInterpolation::Default {
                        retime_interp = interp;
                    }
                } else {
                    audio_knots = Some(knots);
                    if pitch.is_some() {
                        maintain_audio_pitch = pitch;
                    }
                }
            }
        }
    }

    if let Some(knots) = video_knots.or(audio_knots) {
        let t_start = clipped_start.as_seconds();
        let dur_sec = clipped_dur.as_seconds();
        if let Some(sliced) = slice_speed_curve(&knots, t_start, dur_sec) {
            let is_identity = sliced.speed_keyframes.is_empty()
                && sliced.freeze_hold_sec.is_none()
                && !sliced.reversed
                && (sliced.speed_percent - 100.0).abs() < 0.05;
            return BundleRetiming {
                speed_percent: if is_identity {
                    100.0
                } else {
                    sliced.speed_percent
                },
                reversed: if is_identity { false } else { sliced.reversed },
                speed_keyframes: sliced.speed_keyframes,
                retime_interpolation: retime_interp,
                maintain_audio_pitch,
                source_range_sec: Some((sliced.source_min_sec, sliced.source_max_sec)),
                freeze_hold_sec: sliced.freeze_hold_sec,
            };
        }
    }

    // 2. Fallback: direct speed / reverse properties on the collection plist (legacy/synthetic)
    if let Some(rate) = clip_pl
        .get("rate")
        .or_else(|| clip_pl.get("speed"))
        .and_then(PlistValue::as_f64)
        && rate.is_finite()
        && (rate - 1.0).abs() > 1e-4
    {
        let pct = if rate.abs() <= 20.0 {
            rate * 100.0
        } else {
            rate
        };
        return BundleRetiming {
            speed_percent: pct.abs(),
            reversed: pct < 0.0,
            ..Default::default()
        };
    }

    // 3. Fallback: child timeMap / FFTimeMap nodes (legacy/synthetic)
    let mut tm_pks = graph.named_child_items(clip_pk, "timeMap");
    tm_pks.extend(graph.named_child_items(clip_pk, "timeRemap"));
    for comp_pk in graph.named_child_items(clip_pk, "containedItems") {
        tm_pks.extend(graph.named_child_items(comp_pk, "timeMap"));
    }

    for tpk in tm_pks {
        let Some(tnode) = graph.nodes.get(&tpk) else {
            continue;
        };
        let Some(tpl) = &tnode.plist else {
            continue;
        };
        if let Some(pts_arr) = tpl
            .get("timePoints")
            .or_else(|| tpl.get("points"))
            .and_then(PlistValue::as_array)
        {
            let mut pts: Vec<SpeedKeyframe> = Vec::new();
            for pt in pts_arr {
                let t = pt
                    .get("time")
                    .and_then(PlistValue::as_str)
                    .and_then(FcpTime::parse)
                    .map(|ft| ft.num as f64 / ft.den.max(1) as f64)
                    .or_else(|| pt.get("time").and_then(PlistValue::as_f64));
                let v = pt
                    .get("value")
                    .and_then(PlistValue::as_str)
                    .and_then(FcpTime::parse)
                    .map(|ft| ft.num as f64 / ft.den.max(1) as f64)
                    .or_else(|| pt.get("value").and_then(PlistValue::as_f64));
                if let (Some(timeline_sec), Some(source_sec)) = (t, v)
                    && timeline_sec.is_finite()
                    && source_sec.is_finite()
                {
                    pts.push(SpeedKeyframe::linear(timeline_sec, source_sec));
                }
            }
            if pts.len() >= 2 {
                let dt = pts.last().unwrap().timeline_sec - pts[0].timeline_sec;
                let dv = pts.last().unwrap().source_sec - pts[0].source_sec;
                if dt.abs() > 1e-6 {
                    let speed = (dv / dt) * 100.0;
                    let kfs = if pts.len() > 2 { pts } else { Vec::new() };
                    return BundleRetiming {
                        speed_percent: speed.abs(),
                        reversed: speed < 0.0,
                        speed_keyframes: kfs,
                        ..Default::default()
                    };
                }
            }
        }
        if let Some(rate) = tpl.get("rate").and_then(PlistValue::as_f64)
            && rate.is_finite()
            && (rate - 1.0).abs() > 1e-4
        {
            let pct = if rate.abs() <= 20.0 {
                rate * 100.0
            } else {
                rate
            };
            return BundleRetiming {
                speed_percent: pct.abs(),
                reversed: pct < 0.0,
                ..Default::default()
            };
        }
    }

    BundleRetiming::default()
}

// ── Effect & OZML Decoding ──────────────────────────────────────────────

pub(super) fn extract_bundle_fades(clip_pl: &PlistValue, seq_fps: Rational) -> (i64, i64) {
    let parse_dur = |key: &str| -> i64 {
        clip_pl
            .get(key)
            .and_then(|v| {
                v.as_str()
                    .and_then(FcpTime::parse)
                    .map(|t| t.to_frames(seq_fps).max(0))
                    .or_else(|| {
                        v.as_f64()
                            .filter(|s| s.is_finite() && *s > 0.0)
                            .map(|sec| (sec * seq_fps.as_f64().max(1.0)).round() as i64)
                    })
            })
            .unwrap_or(0)
    };
    let fade_in = parse_dur("fadeInDuration").max(parse_dur("fadeInOffset"));
    let fade_out = parse_dur("fadeOutDuration").max(parse_dur("fadeOutOffset"));
    (fade_in, fade_out)
}

