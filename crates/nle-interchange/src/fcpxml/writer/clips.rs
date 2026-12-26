use super::WriteStats;
use super::audio::{
    fcpxml_kf_time, write_audio_adjustments_xml, write_marker_element, write_timemap_element,
};
use super::effects::{write_clip_lumetri_filters, write_filter_video_element};
use super::resources::ResourceRegistry;
use super::sequence::{
    ConnectedCaption, ConnectedItem, EmbeddedAudioChannel, clip_local_start_time,
    resolve_fcpxml_angle_id,
};
use crate::fcpxml::audio::infer_fcp_role_from_track;
use crate::fcpxml::time::{FcpTime, xml_escape};
use nle_core::{
    Clip, ClipSourceKind, ConversionOptions, Marker, MediaKind, Rational, Sequence, TextAlignment,
    TextStyle,
};
use std::collections::BTreeMap;

#[allow(clippy::too_many_arguments)]
pub(super) fn write_clip_element(
    clip: &Clip,
    offset: FcpTime,
    lane: Option<i32>,
    is_audio_only: bool,
    audio_track_channels: u32,
    has_embedded_audio: bool,
    embedded_audio: &[EmbeddedAudioChannel<'_>],
    seq: &Sequence,
    res: &ResourceRegistry<'_>,
    options: &ConversionOptions,
    connected: &[ConnectedItem<'_>],
    captions: &[ConnectedCaption<'_>],
    seq_markers: &[&Marker],
    indent: usize,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let pad = " ".repeat(indent);
    let dur = FcpTime::from_frames(clip.duration_frames().max(1), seq.frame_rate);
    let local_start = clip_local_start_time(clip, res);
    let lane_attr = lane.map(|l| format!(" lane=\"{l}\"")).unwrap_or_default();
    let enabled_attr = if clip.enabled { "" } else { " enabled=\"0\"" };

    let (tag, ref_id, mc_angle_id, disable_audio_on_av_asset) = match clip.source_kind {
        ClipSourceKind::Title => {
            let Some(eid) = res.basic_title_effect_id() else {
                return;
            };
            ("title", eid, None, false)
        }
        ClipSourceKind::AdjustmentLayer => {
            let Some(eid) = res.adjustment_layer_effect_id() else {
                return;
            };
            ("video", eid, None, false)
        }
        ClipSourceKind::SolidColor => {
            let Some(eid) = res.solid_color_effect_id() else {
                return;
            };
            ("video", eid, None, false)
        }
        ClipSourceKind::CompoundClip | ClipSourceKind::NestedSequence => {
            if let Some(mid) = res.media_seq_ids.get(&clip.media_id) {
                ("ref-clip", mid.as_str(), None, false)
            } else if let Some(reg) = res.lookup_asset_for_clip(clip) {
                ("asset-clip", reg.res_id.as_str(), None, false)
            } else {
                return;
            }
        }
        ClipSourceKind::MulticamClip => {
            if let Some(mid) = res.media_seq_ids.get(&clip.media_id) {
                let angle_id = res.multicam_angles.get(&clip.media_id).and_then(|angles| {
                    clip.active_angle
                        .as_deref()
                        .and_then(|wanted| resolve_fcpxml_angle_id(angles, wanted))
                        .or_else(|| angles.first().map(|(_, id)| id.as_str()))
                });
                ("mc-clip", mid.as_str(), angle_id, false)
            } else if let Some(reg) = res.lookup_asset_for_clip(clip) {
                ("asset-clip", reg.res_id.as_str(), None, false)
            } else {
                return;
            }
        }
        ClipSourceKind::Media => {
            let Some(reg) = res.lookup_asset_for_clip(clip) else {
                return;
            };
            if is_audio_only {
                // FCPXML 1.11: audio-only reference to an A/V (or audio) asset MUST use <audio>,
                // because <asset-clip> does not support srcEnable="audio" and would import video.
                ("audio", reg.res_id.as_str(), None, false)
            } else {
                let mute_av_audio = !has_embedded_audio && reg.has_video && reg.has_audio;
                ("asset-clip", reg.res_id.as_str(), None, mute_av_audio)
            }
        }
    };

    let asset_reg = res.lookup_asset_for_clip(clip);
    let total_asset_ch = asset_reg.map(|a| a.audio_channels).unwrap_or(2).clamp(1, 64);
    let asset_start = asset_reg
        .map(|a| FcpTime::from_frames(a.start_tc_frame, a.fps))
        .unwrap_or(FcpTime::ZERO);
    let asset_end = asset_reg.and_then(|a| {
        if a.media_kind == MediaKind::Image || a.duration_frames <= 0 {
            None
        } else {
            Some(asset_start + FcpTime::from_frames(a.duration_frames, a.fps))
        }
    });

    let is_retimed = (clip.speed_percent - 100.0).abs() > 0.05
        || clip.reversed
        || clip.speed_keyframes.len() > 2;

    // Compute clamped per-channel source ranges and overall audio envelope for attached audio
    // on <asset-clip> (supports J/L-cut split edits via audioStart/audioDuration + per-channel
    // <audio-channel-source>).
    let mut channel_ranges: Vec<(EmbeddedAudioChannel<'_>, FcpTime, FcpTime)> =
        Vec::with_capacity(embedded_audio.len());
    if tag == "asset-clip" && !embedded_audio.is_empty() {
        for &emb in embedded_audio {
            if is_retimed {
                if emb.clip.start_frame == clip.start_frame && emb.clip.end_frame == clip.end_frame
                {
                    channel_ranges.push((emb, local_start, dur));
                } else {
                    let raw_start = local_start
                        + FcpTime::from_frames(
                            emb.clip.start_frame - clip.start_frame,
                            seq.frame_rate,
                        );
                    let c_dur =
                        FcpTime::from_frames(emb.clip.duration_frames().max(1), seq.frame_rate);
                    channel_ranges.push((emb, raw_start, c_dur));
                }
                continue;
            }
            let raw_start = local_start
                + FcpTime::from_frames(emb.clip.start_frame - clip.start_frame, seq.frame_rate);
            let raw_end =
                raw_start + FcpTime::from_frames(emb.clip.duration_frames().max(1), seq.frame_rate);
            let c_start = if raw_start.as_seconds() < asset_start.as_seconds() {
                asset_start
            } else {
                raw_start
            };
            let mut c_end = if let Some(ae) = asset_end {
                if raw_end.as_seconds() > ae.as_seconds() {
                    ae
                } else {
                    raw_end
                }
            } else {
                raw_end
            };
            if c_end.as_seconds() <= c_start.as_seconds() {
                c_end = c_start + FcpTime::from_frames(1, seq.frame_rate);
            }
            channel_ranges.push((emb, c_start, c_end - c_start));
        }
    }

    let use_channel_sources = tag == "asset-clip"
        && !channel_ranges.is_empty()
        && (channel_ranges.len() > 1
            || channel_ranges.iter().any(|(e, _, _)| !e.clip.enabled)
            || (total_asset_ch > 1 && channel_ranges[0].0.track_channels < total_asset_ch));

    let mut audio_env_start = local_start;
    let mut audio_env_dur = dur;
    let mut audio_timing_attrs = String::new();
    if tag == "asset-clip" && !channel_ranges.is_empty() {
        let mut min_start: Option<FcpTime> = None;
        let mut max_end: Option<FcpTime> = None;
        for (emb, c_start, c_dur) in &channel_ranges {
            if !emb.clip.enabled {
                continue;
            }
            let c_end = *c_start + *c_dur;
            min_start = Some(match min_start {
                Some(prev) if prev.as_seconds() <= c_start.as_seconds() => prev,
                _ => *c_start,
            });
            max_end = Some(match max_end {
                Some(prev) if prev.as_seconds() >= c_end.as_seconds() => prev,
                _ => c_end,
            });
        }
        if let (Some(ms), Some(me)) = (min_start, max_end)
            && me.as_seconds() > ms.as_seconds()
        {
            audio_env_start = ms;
            audio_env_dur = me - ms;
            if audio_env_start != local_start || audio_env_dur != dur {
                audio_timing_attrs = format!(
                    " audioStart=\"{}\" audioDuration=\"{}\"",
                    audio_env_start.to_fcpxml_string(),
                    audio_env_dur.to_fcpxml_string()
                );
            }
        }
    }

    let src_ch_attr = if tag == "audio" {
        let max_ch = total_asset_ch;
        let ch = clip.audio_channel.clamp(1, max_ch);
        if max_ch == 1 {
            " srcCh=\"1\"".to_string()
        } else if audio_track_channels == 1 && clip.audio_channel > 0 {
            // Mono track explicitly selecting a single channel from a multi-channel asset
            format!(" srcCh=\"{ch}\"")
        } else if audio_track_channels > 1 && audio_track_channels < max_ch {
            let start = ch;
            let end = start
                .saturating_add(audio_track_channels)
                .saturating_sub(1)
                .min(max_ch);
            let list: Vec<String> = (start..=end).map(|c| c.to_string()).collect();
            format!(" srcCh=\"{}\"", list.join(", "))
        } else {
            // Stereo / full-width multi-channel track: omit srcCh so FCP uses all asset channels
            String::new()
        }
    } else {
        String::new()
    };

    let role_attr = if clip.source_kind == ClipSourceKind::AdjustmentLayer {
        " role=\"adjustments\""
    } else {
        ""
    };
    let src_enable_attr = if tag == "ref-clip" {
        if is_audio_only {
            " srcEnable=\"audio\""
        } else if !has_embedded_audio {
            " srcEnable=\"video\""
        } else {
            ""
        }
    } else {
        ""
    };

    xml.push_str(&format!(
        "{pad}<{tag} ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{}\" start=\"{}\" duration=\"{}\"{role_attr}{src_enable_attr}{audio_timing_attrs}{src_ch_attr}{enabled_attr}>\n",
        offset.to_fcpxml_string(),
        xml_escape(&clip.name),
        local_start.to_fcpxml_string(),
        dur.to_fcpxml_string(),
    ));

    let cpad = " ".repeat(indent + 2);
    // Per FCPXML 1.11 DTD, <title> requires (param*, text*, text-style-def*, note?, adjust-*, ...)
    if clip.source_kind == ClipSourceKind::Title {
        let td = clip.title_data.as_ref();
        let text = td.map(|t| t.text.as_str()).unwrap_or(&clip.name);
        let default_style = TextStyle::default();
        let style = td.map(|t| &t.style).unwrap_or(&default_style);
        let ts_id = stats.alloc_text_style_id("ts", &clip.id);
        write_fcpxml_text_and_style_def(text, style, &ts_id, &cpad, xml);
    } else if clip.source_kind == ClipSourceKind::SolidColor
        && let Some(sc) = clip.solid_color.as_ref()
        && sc.color_rgb != [0, 0, 0]
    {
        let r = sc.color_rgb[0] as f64 / 255.0;
        let g = sc.color_rgb[1] as f64 / 255.0;
        let b = sc.color_rgb[2] as f64 / 255.0;
        xml.push_str(&format!(
            "{cpad}<param name=\"Color\" key=\"9999/999166631/999166633/5/999166767/2\" value=\"{r:.6} {g:.6} {b:.6}\"/>\n"
        ));
    }
    let is_mc_clip = tag == "mc-clip";
    // Per FCPXML 1.11 DTD, <mc-clip> places video intrinsic params and <filter-video> inside <mc-source>,
    // whereas <asset-clip> and <ref-clip> place them directly under the clip element.
    let mut mc_video_inner = String::new();
    let v_indent_pad = if is_mc_clip {
        " ".repeat(indent + 4)
    } else {
        cpad.clone()
    };

    // 1. Retiming (<timeMap>)
    if is_retimed {
        write_timemap_element(clip, local_start, dur, seq.frame_rate, res, &cpad, xml);
    }

    // 2. Crop (<adjust-crop>), 3. Transform (<adjust-transform>), 4. Opacity/Blend (<adjust-blend>)
    if !is_audio_only {
        let xml: &mut String = if is_mc_clip { &mut mc_video_inner } else { xml };
        let cpad = &v_indent_pad;
        let m = &clip.motion;
        let aspect = if seq.height > 0 {
            seq.width as f64 / seq.height as f64
        } else {
            16.0 / 9.0
        };
        let has_crop_kfs = m.crop_left_keyframes.len() > 1
            || m.crop_right_keyframes.len() > 1
            || m.crop_top_keyframes.len() > 1
            || m.crop_bottom_keyframes.len() > 1;
        if has_crop_kfs
            || m.crop_left.abs() > 1e-4
            || m.crop_right.abs() > 1e-4
            || m.crop_top.abs() > 1e-4
            || m.crop_bottom.abs() > 1e-4
        {
            xml.push_str(&format!("{cpad}<adjust-crop mode=\"trim\">\n"));
            if has_crop_kfs {
                xml.push_str(&format!(
                    "{cpad}  <trim-rect left=\"{:.4}\" right=\"{:.4}\" top=\"{:.4}\" bottom=\"{:.4}\">\n",
                    m.crop_left * aspect,
                    m.crop_right * aspect,
                    m.crop_top,
                    m.crop_bottom
                ));
                let crop_curves: [(&str, &[nle_core::ScalarKeyframe], f64); 4] = [
                    ("left", &m.crop_left_keyframes, aspect),
                    ("right", &m.crop_right_keyframes, aspect),
                    ("top", &m.crop_top_keyframes, 1.0),
                    ("bottom", &m.crop_bottom_keyframes, 1.0),
                ];
                for (name, kfs, scale) in crop_curves {
                    if kfs.len() > 1 {
                        xml.push_str(&format!(
                            "{cpad}    <param name=\"{name}\">\n{cpad}      <keyframeAnimation>\n"
                        ));
                        for kf in kfs {
                            let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                            xml.push_str(&format!(
                                "{cpad}        <keyframe time=\"{}\" value=\"{:.4}\"/>\n",
                                t.to_fcpxml_string(),
                                kf.value * scale
                            ));
                        }
                        xml.push_str(&format!(
                            "{cpad}      </keyframeAnimation>\n{cpad}    </param>\n"
                        ));
                    }
                }
                xml.push_str(&format!("{cpad}  </trim-rect>\n"));
            } else {
                xml.push_str(&format!(
                    "{cpad}  <trim-rect left=\"{:.4}\" right=\"{:.4}\" top=\"{:.4}\" bottom=\"{:.4}\"/>\n",
                    m.crop_left * aspect,
                    m.crop_right * aspect,
                    m.crop_top,
                    m.crop_bottom
                ));
            }
            xml.push_str(&format!("{cpad}</adjust-crop>\n"));
        }

        // 2b. Corner Pin (<adjust-corners>)
        if let Some(cp) = m.corner_pin.filter(|c| {
            !c.is_identity()
                && [
                    c.bot_left.0,
                    c.bot_left.1,
                    c.top_left.0,
                    c.top_left.1,
                    c.top_right.0,
                    c.top_right.1,
                    c.bot_right.0,
                    c.bot_right.1,
                ]
                .into_iter()
                .all(f64::is_finite)
        }) {
            xml.push_str(&format!(
                "{cpad}<adjust-corners botLeft=\"{:.6} {:.6}\" topLeft=\"{:.6} {:.6}\" topRight=\"{:.6} {:.6}\" botRight=\"{:.6} {:.6}\"/>\n",
                cp.bot_left.0,
                cp.bot_left.1,
                cp.top_left.0,
                cp.top_left.1,
                cp.top_right.0,
                cp.top_right.1,
                cp.bot_right.0,
                cp.bot_right.1,
            ));
        }

        // 3. Transform (<adjust-transform>)
        // Final Cut Pro defaults to Spatial Conform = Fit (scale="1 1" fits source into sequence),
        // whereas canonical MotionTransform.scale uses Premiere pixel-native percent (e.g. 50% fits
        // 4K into 1080p). Normalize scale by the source-to-sequence fit ratio so cross-resolution
        // clips (4K media / 4K nested / 4K multicam in 1080p) do not double-shrink in FCP.
        let fit = if res.pixel_native_scale
            && clip.source_width > 0
            && clip.source_height > 0
            && seq.width > 0
            && seq.height > 0
        {
            (seq.width as f64 / clip.source_width as f64)
                .min(seq.height as f64 / clip.source_height as f64)
                .max(1e-6)
        } else {
            1.0
        };
        let norm_sx = (m.scale / 100.0) / fit;
        let norm_sy = (m.scale_y.unwrap_or(m.scale) / 100.0) / fit;
        let has_transform_kfs = m.position_keyframes.len() > 1
            || m.scale_keyframes.len() > 1
            || m.scale_y_keyframes.len() > 1
            || m.rotation_keyframes.len() > 1
            || m.anchor_keyframes.len() > 1;
        let has_transform = (norm_sx - 1.0).abs() > 1e-4
            || (norm_sy - 1.0).abs() > 1e-4
            || m.position_x.abs() > 1e-4
            || m.position_y.abs() > 1e-4
            || m.rotation.abs() > 1e-4
            || m.anchor_x.abs() > 1e-4
            || m.anchor_y.abs() > 1e-4
            || m.flip_h
            || m.flip_v
            || has_transform_kfs;
        if has_transform {
            let sx_sign = if m.flip_h { -1.0 } else { 1.0 };
            let sy_sign = if m.flip_v { -1.0 } else { 1.0 };
            let sx = norm_sx * sx_sign;
            let sy = norm_sy * sy_sign;
            let px = m.position_x * aspect * 100.0;
            let py = m.position_y * 100.0;
            let rot = -m.rotation; // IR CW-positive -> FCPXML CCW-positive
            let mut attrs = format!("position=\"{px:.4} {py:.4}\" scale=\"{sx:.4} {sy:.4}\"");
            if rot.abs() > 1e-4 {
                attrs.push_str(&format!(" rotation=\"{rot:.3}\""));
            }
            if m.anchor_x.abs() > 1e-4 || m.anchor_y.abs() > 1e-4 {
                let ax = m.anchor_x * aspect * 100.0;
                let ay = -m.anchor_y * 100.0;
                attrs.push_str(&format!(" anchor=\"{ax:.4} {ay:.4}\""));
            }
            if !has_transform_kfs {
                xml.push_str(&format!("{cpad}<adjust-transform {attrs}/>\n"));
            } else {
                xml.push_str(&format!("{cpad}<adjust-transform {attrs}>\n"));
                if m.position_keyframes.len() > 1 {
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"position\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for kf in &m.position_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        let kx = kf.x * aspect * 100.0;
                        let ky = kf.y * 100.0;
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{kx:.4} {ky:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                if m.scale_keyframes.len() > 1 || m.scale_y_keyframes.len() > 1 {
                    let mut times: Vec<f64> = m
                        .scale_keyframes
                        .iter()
                        .chain(m.scale_y_keyframes.iter())
                        .map(|kf| kf.time_sec)
                        .filter(|t| t.is_finite())
                        .collect();
                    times.sort_by(|a, b| a.total_cmp(b));
                    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
                    let sample_scalar = |kfs: &[nle_core::ScalarKeyframe], t: f64, fallback: f64| -> f64 {
                        if kfs.is_empty() {
                            return fallback;
                        }
                        if t <= kfs[0].time_sec {
                            return kfs[0].value;
                        }
                        for w in kfs.windows(2) {
                            if t <= w[1].time_sec {
                                let dt = w[1].time_sec - w[0].time_sec;
                                if dt.abs() < 1e-9 {
                                    return w[1].value;
                                }
                                let frac = (t - w[0].time_sec) / dt;
                                return w[0].value + (w[1].value - w[0].value) * frac;
                            }
                        }
                        kfs.last().map(|k| k.value).unwrap_or(fallback)
                    };
                    let base_y = m.scale_y.unwrap_or(m.scale);
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"scale\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for t_sec in times {
                        let t = fcpxml_kf_time(local_start, t_sec, seq.frame_rate);
                        let vx = sample_scalar(&m.scale_keyframes, t_sec, m.scale);
                        let vy = if m.scale_y_keyframes.is_empty() {
                            if m.scale_y.is_some() { base_y } else { vx }
                        } else {
                            sample_scalar(&m.scale_y_keyframes, t_sec, base_y)
                        };
                        let ksx = ((vx / 100.0) / fit) * sx_sign;
                        let ksy = ((vy / 100.0) / fit) * sy_sign;
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{ksx:.4} {ksy:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                if m.rotation_keyframes.len() > 1 {
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"rotation\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for kf in &m.rotation_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{:.3}\"/>\n",
                            t.to_fcpxml_string(),
                            -kf.value
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                if m.anchor_keyframes.len() > 1 {
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"anchor\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for kf in &m.anchor_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        let kax = kf.x * aspect * 100.0;
                        let kay = -kf.y * 100.0;
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{kax:.4} {kay:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                xml.push_str(&format!("{cpad}</adjust-transform>\n"));
            }
        }

        // 4. Opacity & Blend Mode (<adjust-blend>)
        let has_opacity = (clip.opacity - 100.0).abs() > 1e-3;
        let has_opacity_kfs = clip.opacity_keyframes.len() > 1;
        let has_video_fades = clip.fade_in_frames > 0 || clip.fade_out_frames > 0;
        let has_blend = !clip.blend_mode.is_normal();
        if has_opacity || has_opacity_kfs || has_video_fades || has_blend {
            let amt = (clip.opacity / 100.0).clamp(0.0, 1.0);
            let mut attrs = String::new();
            if has_opacity || has_opacity_kfs {
                attrs.push_str(&format!(" amount=\"{amt:.4}\""));
            }
            if has_blend {
                attrs.push_str(&format!(" mode=\"{}\"", clip.blend_mode.to_fcpxml_mode()));
            }
            if !has_opacity_kfs && !has_video_fades {
                xml.push_str(&format!("{cpad}<adjust-blend{attrs}/>\n"));
            } else {
                xml.push_str(&format!("{cpad}<adjust-blend{attrs}>\n"));
                xml.push_str(&format!("{cpad}  <param name=\"amount\">\n"));
                if clip.fade_in_frames > 0 {
                    let fd = FcpTime::from_frames(clip.fade_in_frames, seq.frame_rate);
                    xml.push_str(&format!(
                        "{cpad}    <fadeIn type=\"easeIn\" duration=\"{}\"/>\n",
                        fd.to_fcpxml_string()
                    ));
                }
                if clip.fade_out_frames > 0 {
                    let fd = FcpTime::from_frames(clip.fade_out_frames, seq.frame_rate);
                    xml.push_str(&format!(
                        "{cpad}    <fadeOut type=\"easeOut\" duration=\"{}\"/>\n",
                        fd.to_fcpxml_string()
                    ));
                }
                if has_opacity_kfs {
                    xml.push_str(&format!("{cpad}    <keyframeAnimation>\n"));
                    for kf in &clip.opacity_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        let val = (kf.value / 100.0).clamp(0.0, 1.0);
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{val:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!("{cpad}    </keyframeAnimation>\n"));
                }
                xml.push_str(&format!("{cpad}  </param>\n"));
                xml.push_str(&format!("{cpad}</adjust-blend>\n"));
            }
        }
    }

    // 4b. Audio Volume & Fade Handles (<adjust-volume>) — follows video intrinsic params per FCPXML DTD.
    // When multi-channel <audio-channel-source> elements are emitted below, each channel carries its own
    // <adjust-volume>/<adjust-panner> instead of duplicating them on the parent <asset-clip>.
    if !use_channel_sources {
        let (audio_src, audio_ref_start) = if is_audio_only {
            (Some(clip), local_start)
        } else {
            (
                embedded_audio.first().map(|e| e.clip),
                if tag == "asset-clip" {
                    audio_env_start
                } else {
                    local_start
                },
            )
        };
        if let Some(ac) = audio_src {
            write_audio_adjustments_xml(ac, audio_ref_start, seq.frame_rate, &cpad, xml);
        }
    }

    // 5. Multicam <mc-source> (contains video intrinsic params + <filter-video> per FCPXML 1.11 DTD)
    if let Some(aid) = mc_angle_id {
        let split_audio_aid: Option<&str> = if !is_audio_only && has_embedded_audio {
            let desired_audio_aid = embedded_audio
                .first()
                .and_then(|e| e.clip.active_angle.as_deref())
                .and_then(|wanted| {
                    res.multicam_angles
                        .get(&clip.media_id)
                        .and_then(|angles| resolve_fcpxml_angle_id(angles, wanted))
                })
                .or_else(|| {
                    if embedded_audio
                        .first()
                        .is_some_and(|e| e.clip.active_angle.is_none())
                    {
                        res.multicam_default_audio_angle
                            .get(&clip.media_id)
                            .map(String::as_str)
                    } else {
                        None
                    }
                });
            desired_audio_aid.filter(|&a| a != aid)
        } else {
            None
        };
        let src_enable = if is_audio_only {
            "audio"
        } else if has_embedded_audio && split_audio_aid.is_none() {
            "all"
        } else {
            "video"
        };
        if !is_audio_only {
            let (clip_w, clip_h) = res.clip_frame_dims(clip, seq);
            let allow_mask_anim = clip.source_kind != ClipSourceKind::AdjustmentLayer;
            for eff in &clip.effects {
                if let Some((fx_rid, fx_name)) = res.clip_filter_effect_id(eff) {
                    write_filter_video_element(
                        eff,
                        fx_rid,
                        fx_name,
                        local_start,
                        seq.frame_rate,
                        clip_w,
                        clip_h,
                        allow_mask_anim,
                        &v_indent_pad,
                        &mut mc_video_inner,
                    );
                }
            }
            if options.include_lumetri_grades {
                stats.grades_attached += write_clip_lumetri_filters(
                    clip,
                    res,
                    local_start,
                    seq.frame_rate,
                    clip_w,
                    clip_h,
                    allow_mask_anim,
                    &v_indent_pad,
                    &mut mc_video_inner,
                );
            }
        }
        if let Some(audio_aid) = split_audio_aid {
            xml.push_str(&format!(
                "{cpad}<mc-source angleID=\"{}\" srcEnable=\"audio\"/>\n",
                xml_escape(audio_aid)
            ));
        }
        if mc_video_inner.is_empty() {
            xml.push_str(&format!(
                "{cpad}<mc-source angleID=\"{}\" srcEnable=\"{src_enable}\"/>\n",
                xml_escape(aid)
            ));
        } else {
            xml.push_str(&format!(
                "{cpad}<mc-source angleID=\"{}\" srcEnable=\"{src_enable}\">\n{mc_video_inner}{cpad}</mc-source>\n",
                xml_escape(aid)
            ));
        }
    }

    // 6. Connected clips & captions anchored to this clip
    for conn in connected {
        let rel_off = local_start
            + FcpTime::from_frames(conn.clip.start_frame - clip.start_frame, seq.frame_rate);
        write_clip_element(
            conn.clip,
            rel_off,
            Some(conn.lane),
            conn.is_audio_only,
            conn.audio_track_channels,
            conn.has_embedded_audio,
            &conn.embedded_audio,
            seq,
            res,
            options,
            &[],
            &[],
            &[],
            indent + 2,
            xml,
            stats,
        );
    }
    for cap in captions {
        let rel_off = local_start
            + FcpTime::from_frames(cap.cue.start_frame - clip.start_frame, seq.frame_rate);
        write_caption_element(cap, rel_off, seq.frame_rate, indent + 2, xml, stats);
    }

    // 7. Sequence markers falling within this clip + clip-level markers
    if options.include_markers {
        for m in seq_markers {
            let m_start =
                local_start + FcpTime::from_frames(m.frame - clip.start_frame, seq.frame_rate);
            write_marker_element(m, m_start, seq.frame_rate, indent + 2, xml);
            stats.markers_written += 1;
        }
        for m in &clip.markers {
            let m_start = local_start + FcpTime::from_frames(m.frame, seq.frame_rate);
            write_marker_element(m, m_start, seq.frame_rate, indent + 2, xml);
            stats.markers_written += 1;
        }
    }

    // 7b. Attached per-channel <audio-channel-source> components (or mute all channels on video-only clips).
    // Per FCPXML 1.11 DTD, <audio-channel-source> follows anchored clips & markers and precedes <filter-video>.
    if tag == "asset-clip" && use_channel_sources {
        let mut by_ch: BTreeMap<u32, (EmbeddedAudioChannel<'_>, FcpTime, FcpTime)> =
            BTreeMap::new();
        for &(emb, c_start, c_dur) in &channel_ranges {
            let ch = emb.clip.audio_channel.clamp(1, total_asset_ch);
            by_ch.entry(ch).or_insert((emb, c_start, c_dur));
        }
        let inner_pad = format!("{cpad}  ");
        let mut ch = 1u32;
        while ch <= total_asset_ch {
            let role = if let Some(&(emb, _, _)) = by_ch.get(&ch) {
                infer_fcp_role_from_track(emb.track_name, emb.bus_name, ch, total_asset_ch > 1)
            } else if total_asset_ch > 1 {
                format!("dialogue.dialogue-{ch}")
            } else {
                "dialogue".to_string()
            };
            let role_esc = xml_escape(&role);
            if let Some(&(emb, c_start, c_dur)) = by_ch.get(&ch) {
                // Only span multiple channels (e.g. "1, 2") when no subsequent channel inside that
                // span has its own discrete audio clip (Premiere Standard tracks report width=2
                // even when holding discrete mono MXF channels on A1..A4).
                let span_end = ch.saturating_add(emb.track_channels);
                let span_clear = emb.track_channels > 1
                    && span_end.saturating_sub(1) <= total_asset_ch
                    && ((ch.saturating_add(1))..span_end).all(|c| !by_ch.contains_key(&c));
                let width = if span_clear {
                    emb.track_channels.min(total_asset_ch)
                } else {
                    1
                };
                let src_ch = if width == 1 {
                    ch.to_string()
                } else {
                    (ch..ch.saturating_add(width))
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                if !emb.clip.enabled {
                    xml.push_str(&format!(
                        "{cpad}<audio-channel-source srcCh=\"{src_ch}\" role=\"{role_esc}\" active=\"0\"/>\n"
                    ));
                } else {
                    let timing = if c_start != audio_env_start || c_dur != audio_env_dur {
                        format!(
                            " start=\"{}\" duration=\"{}\"",
                            c_start.to_fcpxml_string(),
                            c_dur.to_fcpxml_string()
                        )
                    } else {
                        String::new()
                    };
                    let mut inner = String::new();
                    write_audio_adjustments_xml(
                        emb.clip,
                        c_start,
                        seq.frame_rate,
                        &inner_pad,
                        &mut inner,
                    );
                    if inner.is_empty() {
                        xml.push_str(&format!(
                            "{cpad}<audio-channel-source srcCh=\"{src_ch}\" role=\"{role_esc}\"{timing}/>\n"
                        ));
                    } else {
                        xml.push_str(&format!(
                            "{cpad}<audio-channel-source srcCh=\"{src_ch}\" role=\"{role_esc}\"{timing}>\n{inner}{cpad}</audio-channel-source>\n"
                        ));
                    }
                }
                ch += width;
            } else {
                xml.push_str(&format!(
                    "{cpad}<audio-channel-source srcCh=\"{ch}\" role=\"{role_esc}\" active=\"0\"/>\n"
                ));
                ch += 1;
            }
        }
    } else if tag == "asset-clip" && disable_audio_on_av_asset {
        let is_mono_sources = asset_reg.map(|a| a.mono_audio_sources).unwrap_or(false);
        if total_asset_ch == 2 && !is_mono_sources {
            xml.push_str(&format!(
                "{cpad}<audio-channel-source srcCh=\"1, 2\" role=\"dialogue\" active=\"0\"/>\n"
            ));
        } else if total_asset_ch == 1 {
            xml.push_str(&format!(
                "{cpad}<audio-channel-source srcCh=\"1\" role=\"dialogue\" active=\"0\"/>\n"
            ));
        } else {
            for i in 1..=total_asset_ch {
                xml.push_str(&format!(
                    "{cpad}<audio-channel-source srcCh=\"{i}\" role=\"dialogue.dialogue-{i}\" active=\"0\"/>\n"
                ));
            }
        }
    }

    // 8. Matched native FCP FxPlug / Motion Effect filters (<filter-video> / <filter-video-mask>)
    // Per FCPXML 1.11 DTD, <filter-video> follows connected clips and <marker>s on <asset-clip>/<ref-clip>/<video>
    // (on <mc-clip> it is already emitted inside <mc-source> above).
    if !is_audio_only && !is_mc_clip {
        let (clip_w, clip_h) = res.clip_frame_dims(clip, seq);
        let allow_mask_anim = clip.source_kind != ClipSourceKind::AdjustmentLayer;
        for eff in &clip.effects {
            if let Some((fx_rid, fx_name)) = res.clip_filter_effect_id(eff) {
                write_filter_video_element(
                    eff,
                    fx_rid,
                    fx_name,
                    local_start,
                    seq.frame_rate,
                    clip_w,
                    clip_h,
                    allow_mask_anim,
                    &cpad,
                    xml,
                );
            }
        }
        if options.include_lumetri_grades {
            stats.grades_attached += write_clip_lumetri_filters(
                clip,
                res,
                local_start,
                seq.frame_rate,
                clip_w,
                clip_h,
                allow_mask_anim,
                &cpad,
                xml,
            );
        }
    }

    xml.push_str(&format!("{pad}</{tag}>\n"));
}


pub(super) fn sanitize_xml_id(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if s.is_empty() { "1".to_string() } else { s }
}

pub(super) fn write_fcpxml_text_and_style_def(
    text: &str,
    style: &TextStyle,
    ts_id: &str,
    pad: &str,
    xml: &mut String,
) {
    xml.push_str(&format!(
        "{pad}<text>\n{pad}  <text-style ref=\"{ts_id}\">{}</text-style>\n{pad}</text>\n",
        xml_escape(text)
    ));
    let mut attrs = String::new();
    // DaVinci Resolve bundles "Open Sans" privately inside Resolve.app; on macOS without it
    // installed, Final Cut Pro drops the font descriptor and falls back to microscopic 12pt text.
    let (mapped_font, mapped_face) = match style.font_family.as_deref() {
        Some(f) if f.eq_ignore_ascii_case("Open Sans") => {
            let face = match style.font_style.as_deref() {
                Some(fs) if fs.eq_ignore_ascii_case("Semibold") => Some("Medium"),
                other => other,
            };
            (Some("Helvetica Neue"), face)
        }
        other => (other, style.font_style.as_deref()),
    };
    if let Some(f) = mapped_font {
        attrs.push_str(&format!(" font=\"{}\"", xml_escape(f)));
    }
    if let Some(fs) = mapped_face {
        attrs.push_str(&format!(" fontFace=\"{}\"", xml_escape(fs)));
    }
    if let Some(sz) = style.font_size {
        if (sz - sz.round()).abs() < 0.05 {
            attrs.push_str(&format!(" fontSize=\"{}\"", sz.round() as i64));
        } else {
            attrs.push_str(&format!(" fontSize=\"{sz:.1}\""));
        }
    }
    if let Some([r, g, b]) = style.color_rgb {
        attrs.push_str(&format!(
            " fontColor=\"{:.4} {:.4} {:.4} 1\"",
            r as f64 / 255.0,
            g as f64 / 255.0,
            b as f64 / 255.0
        ));
    }
    let align_str = match style.alignment {
        TextAlignment::Left => "left",
        TextAlignment::Center => "center",
        TextAlignment::Right => "right",
    };
    attrs.push_str(&format!(" alignment=\"{align_str}\""));
    if style.shadow_enabled {
        attrs.push_str(" shadowColor=\"0 0 0 0.75\" shadowOffset=\"2 315\"");
    }
    xml.push_str(&format!(
        "{pad}<text-style-def id=\"{ts_id}\">\n{pad}  <text-style{attrs}/>\n{pad}</text-style-def>\n"
    ));
}

pub(super) fn write_caption_element(
    cap: &ConnectedCaption<'_>,
    offset: FcpTime,
    seq_fps: Rational,
    indent: usize,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let pad = " ".repeat(indent);
    let cpad = " ".repeat(indent + 2);
    let dur = FcpTime::from_frames(cap.cue.duration_frames().max(1), seq_fps);
    let enabled_attr = if cap.cue.enabled { "" } else { " enabled=\"0\"" };
    let lang = cap
        .track
        .language
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("en");
    let role = format!("iTT?captionFormat=ITT.{lang}");
    let title = cap
        .cue
        .text
        .lines()
        .next()
        .unwrap_or("Caption")
        .trim();
    xml.push_str(&format!(
        "{pad}<caption lane=\"{}\" offset=\"{}\" name=\"{}\" start=\"0s\" duration=\"{}\" role=\"{}\"{enabled_attr}>\n",
        cap.lane,
        offset.to_fcpxml_string(),
        xml_escape(title),
        dur.to_fcpxml_string(),
        xml_escape(&role),
    ));
    let style = cap.cue.style_override.as_ref().unwrap_or(&cap.track.style);
    let ts_id = stats.alloc_text_style_id("cap", &cap.cue.id);
    write_fcpxml_text_and_style_def(&cap.cue.text, style, &ts_id, &cpad, xml);
    xml.push_str(&format!("{pad}</caption>\n"));
}

