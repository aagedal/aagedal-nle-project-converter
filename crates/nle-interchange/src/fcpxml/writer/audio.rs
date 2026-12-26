use super::resources::ResourceRegistry;
use super::{
    FCP_CROSS_DISSOLVE_UID, FCP_CROSS_ZOOM_UID, FCP_FADE_TO_COLOR_UID, FCP_FLOW_UID,
    FCP_FOCUS_UID, FCP_PUSH_UID, FCP_SLIDE_UID, FCP_WIPE_UID,
};
use crate::fcpxml::time::{FcpTime, xml_escape};
use nle_core::{Clip, ClipSourceKind, Marker, MarkerType, Rational, Transition};

pub(super) fn write_audio_adjustments_xml(
    ac: &Clip,
    ref_start: FcpTime,
    seq_fps: Rational,
    cpad: &str,
    xml: &mut String,
) {
    let has_vol = ac.volume_db.abs() > 1e-3;
    let has_vol_kfs = ac.volume_keyframes.len() > 1;
    let has_fades = ac.fade_in_frames > 0 || ac.fade_out_frames > 0;
    if has_vol || has_vol_kfs || has_fades {
        let amt_str = format_fcpxml_db(ac.volume_db);
        if !has_vol_kfs && !has_fades {
            xml.push_str(&format!("{cpad}<adjust-volume amount=\"{amt_str}\"/>\n"));
        } else {
            xml.push_str(&format!("{cpad}<adjust-volume amount=\"{amt_str}\">\n"));
            xml.push_str(&format!("{cpad}  <param name=\"amount\">\n"));
            if ac.fade_in_frames > 0 {
                let fd = FcpTime::from_frames(ac.fade_in_frames, seq_fps);
                xml.push_str(&format!(
                    "{cpad}    <fadeIn type=\"easeIn\" duration=\"{}\"/>\n",
                    fd.to_fcpxml_string()
                ));
            }
            if ac.fade_out_frames > 0 {
                let fd = FcpTime::from_frames(ac.fade_out_frames, seq_fps);
                xml.push_str(&format!(
                    "{cpad}    <fadeOut type=\"easeOut\" duration=\"{}\"/>\n",
                    fd.to_fcpxml_string()
                ));
            }
            if has_vol_kfs {
                xml.push_str(&format!("{cpad}    <keyframeAnimation>\n"));
                for kf in &ac.volume_keyframes {
                    let t = fcpxml_kf_time(ref_start, kf.time_sec, seq_fps);
                    xml.push_str(&format!(
                        "{cpad}      <keyframe time=\"{}\" value=\"{}\"/>\n",
                        t.to_fcpxml_string(),
                        format_fcpxml_db(kf.value)
                    ));
                }
                xml.push_str(&format!("{cpad}    </keyframeAnimation>\n"));
            }
            xml.push_str(&format!("{cpad}  </param>\n"));
            xml.push_str(&format!("{cpad}</adjust-volume>\n"));
        }
    }
    let has_pan = ac.pan.abs() > 1e-3;
    let has_pan_kfs = ac.pan_keyframes.len() > 1;
    if has_pan || has_pan_kfs {
        let pan_val = ac.pan.clamp(-100.0, 100.0);
        if !has_pan_kfs {
            xml.push_str(&format!("{cpad}<adjust-panner amount=\"{pan_val:.2}\"/>\n"));
        } else {
            xml.push_str(&format!("{cpad}<adjust-panner amount=\"{pan_val:.2}\">\n"));
            xml.push_str(&format!(
                "{cpad}  <param name=\"amount\">\n{cpad}    <keyframeAnimation>\n"
            ));
            for kf in &ac.pan_keyframes {
                let t = fcpxml_kf_time(ref_start, kf.time_sec, seq_fps);
                xml.push_str(&format!(
                    "{cpad}      <keyframe time=\"{}\" value=\"{:.2}\"/>\n",
                    t.to_fcpxml_string(),
                    kf.value.clamp(-100.0, 100.0)
                ));
            }
            xml.push_str(&format!(
                "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n{cpad}</adjust-panner>\n"
            ));
        }
    }
}


pub(super) fn write_timemap_element(
    clip: &Clip,
    local_start: FcpTime,
    dur: FcpTime,
    seq_fps: Rational,
    res: &ResourceRegistry<'_>,
    pad: &str,
    xml: &mut String,
) {
    let asset_tc = if clip.source_kind == ClipSourceKind::Media {
        res.lookup_asset_for_clip(clip)
            .map(|a| FcpTime::from_frames(a.start_tc_frame, a.fps))
            .unwrap_or(FcpTime::ZERO)
    } else if clip.source_kind.is_nested_container() {
        res.media_seq_start_tc
            .get(&clip.media_id)
            .copied()
            .unwrap_or(FcpTime::ZERO)
    } else {
        FcpTime::ZERO
    };

    let src_in = asset_tc + FcpTime::from_frames(clip.source_in_frame.max(0), clip.source_fps);
    let src_out = asset_tc
        + FcpTime::from_frames(
            clip.source_out_frame.max(clip.source_in_frame + 1),
            clip.source_fps,
        );

    if clip.speed_keyframes.len() > 2 {
        xml.push_str(&format!("{pad}<timeMap>\n"));
        let mut prev_t: Option<FcpTime> = None;
        for (idx, pt) in clip.speed_keyframes.iter().enumerate() {
            let is_endpoint = idx == 0 || idx + 1 == clip.speed_keyframes.len();
            let t_frames = (pt.timeline_sec * seq_fps.as_f64()).round() as i64;
            let mut t_time = FcpTime::from_frames(t_frames.max(0), seq_fps);
            if let Some(prev) = prev_t
                && t_time <= prev
            {
                let fine = FcpTime::new(
                    (pt.timeline_sec.max(0.0) * 60_000.0).round() as i128,
                    60_000,
                );
                if fine > prev {
                    t_time = fine;
                } else if is_endpoint {
                    t_time = prev + FcpTime::new(1, 60_000);
                } else {
                    continue;
                }
            }
            prev_t = Some(t_time);

            let v_frames = (pt.source_sec * clip.source_fps.as_f64()).round() as i64;
            let v_time = asset_tc + FcpTime::from_frames(v_frames.max(0), clip.source_fps);
            let has_ease = pt.ease_in_sec > 1e-4 || pt.ease_out_sec > 1e-4;
            let interp = if has_ease { "smooth2" } else { "linear" };
            let mut extra_attrs = String::new();
            if pt.ease_in_sec > 1e-4 {
                let in_t = FcpTime::from_frames(
                    (pt.ease_in_sec * seq_fps.as_f64()).round().max(1.0) as i64,
                    seq_fps,
                );
                extra_attrs.push_str(&format!(" inTime=\"{}\"", in_t.to_fcpxml_string()));
            }
            if pt.ease_out_sec > 1e-4 {
                let out_t = FcpTime::from_frames(
                    (pt.ease_out_sec * seq_fps.as_f64()).round().max(1.0) as i64,
                    seq_fps,
                );
                extra_attrs.push_str(&format!(" outTime=\"{}\"", out_t.to_fcpxml_string()));
            }
            xml.push_str(&format!(
                "{pad}  <timept time=\"{}\" value=\"{}\" interp=\"{interp}\"{extra_attrs}/>\n",
                t_time.to_fcpxml_string(),
                v_time.to_fcpxml_string()
            ));
        }
        xml.push_str(&format!("{pad}</timeMap>\n"));
        return;
    }

    let safe_speed = if clip.speed_percent.is_finite() {
        clip.speed_percent
    } else {
        100.0
    };
    let is_reversed = clip.reversed || safe_speed < 0.0;
    let (v0, v1) = if safe_speed.abs() < 1e-4 {
        // Freeze frame
        (src_in, src_in)
    } else if is_reversed {
        // Reversed: play from src_out down to src_in
        (src_out, src_in)
    } else {
        // Forward speed change (convert timeline duration seconds to source frames at clip.source_fps)
        let span_src_frames = (dur.as_f64() * (safe_speed.abs() / 100.0) * clip.source_fps.as_f64())
            .round()
            .max(1.0) as i64;
        let end_v = local_start + FcpTime::from_frames(span_src_frames, clip.source_fps);
        (local_start, end_v)
    };

    xml.push_str(&format!("{pad}<timeMap>\n"));
    xml.push_str(&format!(
        "{pad}  <timept time=\"0s\" value=\"{}\" interp=\"smooth2\"/>\n",
        v0.to_fcpxml_string()
    ));
    xml.push_str(&format!(
        "{pad}  <timept time=\"{}\" value=\"{}\" interp=\"smooth2\"/>\n",
        dur.to_fcpxml_string(),
        v1.to_fcpxml_string()
    ));
    xml.push_str(&format!("{pad}</timeMap>\n"));
}

pub(super) fn sanitize_fcp_transition_name(name: &str) -> &str {
    let trimmed = name.rsplit('→').next().unwrap_or(name).trim();
    if trimmed.is_empty() {
        "Cross Dissolve"
    } else {
        trimmed
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_fcp_transition_effect(tr: &Transition) -> (&'static str, &'static str) {
    let lower = format!("{} {}", tr.name, tr.effect_id).to_ascii_lowercase();
    if lower.contains("dip")
        || lower.contains("fade to color")
        || lower.contains("fade to black")
        || lower.contains("impact_blur_to_color")
    {
        ("Fade To Color", FCP_FADE_TO_COLOR_UID)
    } else if lower.contains("cross zoom")
        || lower.contains("zoom blur")
        || lower.contains("fcp.cross_zoom")
    {
        ("Cross Zoom", FCP_CROSS_ZOOM_UID)
    } else if lower.contains("flow")
        || lower.contains("morph cut")
        || lower.contains("smooth cut")
        || lower.contains("fcp.flow")
    {
        ("Flow", FCP_FLOW_UID)
    } else if lower.contains("wipe") {
        ("Wipe", FCP_WIPE_UID)
    } else if lower.contains("slide") {
        ("Slide", FCP_SLIDE_UID)
    } else if lower.contains("push") {
        ("Push", FCP_PUSH_UID)
    } else if lower.contains("focus") || lower.contains("fcp.blur") || lower.contains("blur") {
        ("Focus", FCP_FOCUS_UID)
    } else {
        ("Cross Dissolve", FCP_CROSS_DISSOLVE_UID)
    }
}

pub(super) enum TransitionChannels<'a> {
    VideoOnly(&'a Transition),
    VideoAndAudio(&'a Transition),
    AudioOnly(&'a Transition),
}

pub(super) fn write_transition_element(
    channels: TransitionChannels<'_>,
    tc_start: FcpTime,
    fps: Rational,
    res: &ResourceRegistry<'_>,
    indent: usize,
    xml: &mut String,
) {
    let (video_tr, include_audio, timing_tr) = match channels {
        TransitionChannels::VideoOnly(tr) => (Some(tr), false, tr),
        TransitionChannels::VideoAndAudio(tr) => (Some(tr), true, tr),
        TransitionChannels::AudioOnly(tr) => (None, true, tr),
    };
    let pad = " ".repeat(indent);
    let off = tc_start + FcpTime::from_frames(timing_tr.start_frame.max(0), fps);
    let dur = FcpTime::from_frames((timing_tr.end_frame - timing_tr.start_frame).max(1), fps);
    let display_name = sanitize_fcp_transition_name(&timing_tr.name);
    xml.push_str(&format!(
        "{pad}<transition name=\"{}\" offset=\"{}\" duration=\"{}\">\n",
        xml_escape(display_name),
        off.to_fcpxml_string(),
        dur.to_fcpxml_string()
    ));
    if let Some(vtr) = video_tr
        && let Some((fx_rid, fx_name)) = res.transition_effect_id(vtr)
    {
        xml.push_str(&format!(
            "{pad}  <filter-video ref=\"{fx_rid}\" name=\"{}\"/>\n",
            xml_escape(fx_name)
        ));
    }
    if include_audio && let Some((fx_rid, fx_name)) = res.audio_transition_effect_id() {
        xml.push_str(&format!(
            "{pad}  <filter-audio ref=\"{fx_rid}\" name=\"{}\"/>\n",
            xml_escape(fx_name)
        ));
    }
    xml.push_str(&format!("{pad}</transition>\n"));
}

pub(super) fn write_marker_element(
    m: &Marker,
    start: FcpTime,
    fps: Rational,
    indent: usize,
    xml: &mut String,
) {
    let pad = " ".repeat(indent);
    let dur = FcpTime::from_frames(m.duration_frames.max(1), fps);
    let note_attr = if m.comment.is_empty() {
        String::new()
    } else {
        format!(" note=\"{}\"", xml_escape(&m.comment))
    };
    if m.marker_type == MarkerType::Chapter {
        let poster = FcpTime::from_frames(1, fps);
        xml.push_str(&format!(
            "{pad}<chapter-marker start=\"{}\" duration=\"{}\" value=\"{}\" posterOffset=\"{}\"{note_attr}/>\n",
            start.to_fcpxml_string(),
            dur.to_fcpxml_string(),
            xml_escape(&m.name),
            poster.to_fcpxml_string()
        ));
        return;
    }
    let completed_attr = match m.color.to_ascii_lowercase().as_str() {
        "red" => " completed=\"0\"",
        "green" => " completed=\"1\"",
        _ => "",
    };
    xml.push_str(&format!(
        "{pad}<marker start=\"{}\" duration=\"{}\" value=\"{}\"{completed_attr}{note_attr}/>\n",
        start.to_fcpxml_string(),
        dur.to_fcpxml_string(),
        xml_escape(&m.name)
    ));
}


pub(super) fn fcpxml_kf_time(local_start: FcpTime, time_sec: f64, fps: Rational) -> FcpTime {
    let frames = (time_sec.max(0.0) * fps.as_f64().max(1.0)).round() as i64;
    local_start + FcpTime::from_frames(frames, fps)
}

pub(super) fn format_fcpxml_db(db: f64) -> String {
    if !db.is_finite() || db <= nle_core::AUDIO_SILENCE_DB {
        "-96dB".to_string()
    } else if db.abs() < 1e-4 {
        "0dB".to_string()
    } else {
        format!("{db:.2}dB")
    }
}
