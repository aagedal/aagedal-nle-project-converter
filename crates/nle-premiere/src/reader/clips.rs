use super::audio::{
    PremiereAudioLayoutIndex, parse_panner_component, parse_pitch_shifter_component,
    parse_volume_component,
};
use super::effects::{
    classify_effect_category, decode_premiere_color_matte, extract_effect_params,
    parse_ae_crop_component, parse_geometry2_component, parse_motion_component,
    parse_premiere_text_component,
};
use super::keyframes::{PremiereKeyframeCtx, parse_opacity_keyframes};
use super::media::{
    extract_audio_stream_channels, extract_video_stream_alpha_mode,
    extract_video_stream_color_space, extract_video_stream_fps, extract_video_stream_par,
    extract_video_stream_rotation, find_media_for_clip, find_proxy_media_for_clip,
    find_sequence_uid_for_clip, parse_frame_rect,
};
use super::retiming::{parse_native_clip_time_remapping, parse_time_remapping_component};
use super::sequences::{extract_sequence_geometry_and_fps, parse_marker_owner};
use super::{is_synthetic_media_node, resolve_node};
use crate::lumetri::{
    child_text, find_descendant, nested_text, parse_lumetri_component_with_hashes,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AlphaMode, BlendMode, Clip, ClipSourceKind, DataLevels, EffectCategory,
    EffectInstance, EffectParameter, LumetriData, Marker, MarkerScope, MediaAsset, MediaKind,
    MotionTransform, Rational, RetimeInterpolation, ScalarKeyframe, SolidColorData, SpeedKeyframe,
    TextStyle, TitleData, TitleKind, TrackKind, frames_to_timecode,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_clip(
    cti: Node<'_, '_>,
    ti_obj_id: &str,
    kind: TrackKind,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    link_map: &HashMap<String, String>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
    audio_layout_index: &PremiereAudioLayoutIndex,
    media_map: &mut BTreeMap<String, MediaAsset>,
) -> Clip {
    let ti_inner = cti.children().find(|n| n.has_tag_name("TrackItem"));
    let raw_start_ticks = ti_inner
        .and_then(|n| child_text(n, "Start"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let raw_end_ticks = ti_inner
        .and_then(|n| child_text(n, "End"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(raw_start_ticks);
    let start_frame = seq_fps.adobe_ticks_to_frames(raw_start_ticks);
    let end_frame = seq_fps.adobe_ticks_to_frames(raw_end_ticks);
    let (start_ticks, end_ticks) =
        if kind == TrackKind::Audio && raw_start_ticks >= 0 && raw_end_ticks >= 0 {
            let q_start = seq_fps.frames_to_adobe_ticks(start_frame);
            let q_end = seq_fps.frames_to_adobe_ticks(end_frame);
            if raw_start_ticks.abs_diff(q_start) > 1_000 || raw_end_ticks.abs_diff(q_end) > 1_000 {
                (Some(raw_start_ticks), Some(raw_end_ticks))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
    let enabled = !ti_inner
        .and_then(|n| child_text(n, "Deactivated"))
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let mut name = "(unnamed clip)".to_string();
    let mut media_path = String::new();
    let mut media_id = String::new();
    let mut media_kind = if kind == TrackKind::Audio {
        MediaKind::Audio
    } else {
        MediaKind::Video
    };
    let mut source_kind = ClipSourceKind::Media;
    let mut solid_color: Option<SolidColorData> = None;
    let mut active_angle: Option<String> = None;
    let mut source_fps = seq_fps;
    let mut source_w = seq_w;
    let mut source_h = seq_h;
    let mut source_in_ticks: Option<i64> = None;
    let mut source_out_ticks: Option<i64> = None;
    let mut source_in_frame = 0i64;
    let mut source_out_frame = end_frame.saturating_sub(start_frame).max(0);
    let mut source_full_duration = 0i64;
    let mut source_tc_frame = 0i64;
    let mut clip_log_mip_ticks: Option<i64> = None;
    let mut clip_log_mop_ticks: Option<i64> = None;
    let mut sample_rate = 48_000u32;
    let mut media_color_space: Option<String> = None;
    let mut media_alpha_mode = AlphaMode::Default;
    let mut media_par: Option<f64> = None;
    let mut media_rotation: Option<u16> = None;
    let mut media_proxy_path: Option<String> = None;
    let mut speed_percent = 100.0f64;
    let mut static_speed_factor = 1.0f64;
    let mut reversed = false;
    let mut speed_keyframes: Vec<SpeedKeyframe> = Vec::new();
    let mut has_native_time_remapping = false;
    let mut raw_clip_in_ticks: Option<i64> = None;
    let mut raw_clip_out_ticks: Option<i64> = None;
    let mut retime_interpolation = RetimeInterpolation::Default;
    let mut maintain_audio_pitch: Option<bool> = None;
    let mut audio_channel = 1u32;
    let mut audio_source_channels: Vec<(u32, u32)> = Vec::new();
    let mut clip_audio_channels_hint: Option<u32> = None;
    let mut label_name: Option<String> = None;
    let mut label_preset_index: Option<u8> = None;
    let mut clip_markers: Vec<Marker> = Vec::new();
    let mut is_adjustment_layer = false;
    let mut is_synthetic_graphic = false;
    let mut scale_to_frame_policy: u32 = 0;
    let mut master_clip_name: Option<String> = None;

    if let Some(sc_el) = cti
        .children()
        .find(|n| n.has_tag_name("SubClip"))
        .and_then(|r| resolve_node(r, by_id, by_uid))
    {
        let mut subclip_name_found = false;
        if let Some(n) = child_text(sc_el, "Name").filter(|s| !s.trim().is_empty()) {
            name = n;
            subclip_name_found = true;
        }
        // MasterClip -> Name, LoggingInfo & IsAdjustmentLayer
        if let Some(mc_el) = sc_el
            .children()
            .find(|n| n.has_tag_name("MasterClip"))
            .and_then(|r| resolve_node(r, by_id, by_uid))
        {
            master_clip_name = child_text(mc_el, "Name")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if child_text(mc_el, "IsAdjustmentLayer")
                .map(|v| v.eq_ignore_ascii_case("true"))
                .unwrap_or(false)
            {
                is_adjustment_layer = true;
            }
            if let Some(cli) = mc_el
                .children()
                .find(|n| n.has_tag_name("LoggingInfo"))
                .and_then(|r| resolve_node(r, by_id, by_uid))
            {
                if master_clip_name.is_none() {
                    master_clip_name = child_text(cli, "ClipName")
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                }
                if let Some(mfr_ticks) = child_text(cli, "MediaFrameRate")
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .filter(|&v| v > 0 && v < 9_000_000_000_000_000_000)
                {
                    let approx_hz = ADOBE_TICKS_PER_SECOND as f64 / mfr_ticks as f64;
                    if approx_hz > 1000.0 {
                        sample_rate = approx_hz.round().clamp(8_000.0, 384_000.0) as u32;
                    } else {
                        source_fps = Rational::from_adobe_frame_ticks(mfr_ticks);
                    }
                }
                let mip =
                    child_text(cli, "MediaInPoint").and_then(|s| s.trim().parse::<i64>().ok());
                let mop =
                    child_text(cli, "MediaOutPoint").and_then(|s| s.trim().parse::<i64>().ok());
                clip_log_mip_ticks = mip;
                clip_log_mop_ticks = mop;
                if let Some(mip_ticks) = mip.filter(|&v| v >= 0) {
                    source_tc_frame = source_fps.adobe_ticks_to_frames(mip_ticks);
                }
                if let (Some(mip_t), Some(mop_t)) = (mip, mop)
                    && mop_t > mip_t
                {
                    source_full_duration =
                        source_fps.adobe_ticks_to_frames(mop_t.saturating_sub(mip_t));
                }
            }
            if !subclip_name_found
                && let Some(ref mname) = master_clip_name
            {
                name = mname.clone();
            }
        }

        // SubClip -> Clip
        if let Some(clip_el) = sc_el
            .children()
            .find(|n| n.has_tag_name("Clip"))
            .and_then(|r| resolve_node(r, by_id, by_uid))
        {
            if child_text(clip_el, "AdjustmentLayer")
                .map(|v| v.eq_ignore_ascii_case("true"))
                .unwrap_or(false)
            {
                is_adjustment_layer = true;
            }
            if let Some(lbl) = find_descendant(clip_el, "asl.clip.label.name")
                .and_then(|n| n.text())
                .filter(|s| !s.is_empty())
            {
                label_name = Some(lbl.to_string());
                label_preset_index = lbl
                    .rsplit('.')
                    .next()
                    .and_then(|num| num.parse::<u8>().ok());
            }

            if let Some(seq_uid) = find_sequence_uid_for_clip(clip_el, by_id, by_uid) {
                media_id = seq_uid.clone();
                if let Some(&target_seq) = by_uid.get(seq_uid.as_str()) {
                    let (tw, th, tfps) = extract_sequence_geometry_and_fps(target_seq, by_id, by_uid);
                    if tw > 0 && th > 0 {
                        source_w = tw;
                        source_h = th;
                    }
                    if let Some(fps) = tfps {
                        source_fps = fps;
                    }
                }
                if let Some(orig_dur_ticks) = clip_el
                    .children()
                    .find(|n| n.has_tag_name("Clip"))
                    .and_then(|c| c.children().find(|n| n.has_tag_name("Source")))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                    .and_then(|s| child_text(s, "OriginalDuration"))
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .filter(|&v| v > 0)
                {
                    source_full_duration = source_fps.adobe_ticks_to_frames(orig_dur_ticks);
                }
                let inner_clip = clip_el.children().find(|n| n.has_tag_name("Clip"));
                let is_mc = inner_clip
                    .and_then(|c| child_text(c, "IsMulticam"))
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                if is_mc {
                    source_kind = ClipSourceKind::MulticamClip;
                    active_angle = inner_clip
                        .and_then(|c| child_text(c, "SelectedTrackIndex"))
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .map(|idx| format!("Camera {}", idx + 1));
                } else {
                    source_kind = ClipSourceKind::NestedSequence;
                }
            } else if let Some((path, mid, media_node)) =
                find_media_for_clip(clip_el, by_id, by_uid)
            {
                if is_synthetic_media_node(media_node) {
                    let mtitle = child_text(media_node, "Title").unwrap_or_default();
                    if path == "1196574294" || mtitle.eq_ignore_ascii_case("Graphic") {
                        is_synthetic_graphic = true;
                    } else if kind == TrackKind::Video && path == "1129270354" {
                        // Premiere Pro Color Matte ('COLR'): ImporterPrefs = [R, G, B, 0x00, 0x01, 0x00, 0x00, 0x00]
                        source_kind = ClipSourceKind::SolidColor;
                        solid_color = decode_premiere_color_matte(media_node, arb_hash_index)
                            .or(Some(SolidColorData::default()));
                        if name == "(unnamed clip)" && !mtitle.is_empty() {
                            name = mtitle;
                        }
                    } else if kind == TrackKind::Video && !is_adjustment_layer {
                        // Black Video ('BLAK' 1112293707), Transparent Video ('TRNV' 1414680150),
                        // Bars and Tone ('BARS' 1111577171), Counting Leader ('LEAD' 1279607108), etc.
                        source_kind = ClipSourceKind::SolidColor;
                        let alpha = if path == "1414680150" { 0.0 } else { 1.0 };
                        solid_color = Some(SolidColorData {
                            color_rgb: [0, 0, 0],
                            alpha,
                        });
                        if name == "(unnamed clip)" && !mtitle.is_empty() {
                            name = mtitle;
                        }
                    }
                } else {
                    media_path = path;
                    media_id = mid;
                    media_proxy_path = find_proxy_media_for_clip(clip_el, by_id, by_uid)
                        .filter(|p| !p.is_empty() && p != &media_path);
                }
                let ext = Path::new(&media_path.replace('\\', "/"))
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let is_infinite = child_text(media_node, "Infinite")
                    .map(|s| s.trim().eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                let has_vs = media_node.children().any(|n| n.has_tag_name("VideoStream"));
                let is_image_seq_ext = matches!(ext.as_str(), "exr" | "dpx" | "cin");
                if is_image_seq_ext && !is_infinite {
                    media_kind = MediaKind::Video;
                } else if matches!(
                    ext.as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "tif"
                        | "tiff"
                        | "psd"
                        | "bmp"
                        | "webp"
                        | "heic"
                        | "heif"
                        | "avif"
                        | "svg"
                        | "tga"
                        | "gif"
                        | "arw"
                        | "cr2"
                        | "cr3"
                        | "nef"
                        | "dng"
                ) || (is_image_seq_ext && is_infinite)
                {
                    media_kind = MediaKind::Image;
                } else if has_vs {
                    media_kind = MediaKind::Video;
                } else if kind == TrackKind::Audio {
                    media_kind = MediaKind::Audio;
                }

                let mut clip_color_space: Option<String> = None;
                if let Some(vs) = media_node
                    .children()
                    .find(|n| n.has_tag_name("VideoStream"))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                {
                    media_rotation = extract_video_stream_rotation(vs);
                    if let Some((rw, rh)) = parse_frame_rect(child_text(vs, "FrameRect").as_deref())
                    {
                        if matches!(media_rotation, Some(90) | Some(270)) {
                            source_w = rh;
                            source_h = rw;
                        } else {
                            source_w = rw;
                            source_h = rh;
                        }
                    }
                    if let Some(overridden_fps) = extract_video_stream_fps(vs) {
                        source_fps = overridden_fps;
                        if let Some(mip_ticks) = clip_log_mip_ticks.filter(|&v| v >= 0) {
                            source_tc_frame = source_fps.adobe_ticks_to_frames(mip_ticks);
                        }
                        if let (Some(mip_t), Some(mop_t)) = (clip_log_mip_ticks, clip_log_mop_ticks)
                            && mop_t > mip_t
                        {
                            source_full_duration =
                                source_fps.adobe_ticks_to_frames(mop_t.saturating_sub(mip_t));
                        }
                    }
                    clip_color_space = extract_video_stream_color_space(vs);
                    media_alpha_mode = extract_video_stream_alpha_mode(vs);
                    media_par = extract_video_stream_par(vs);
                }
                if clip_color_space.is_some() {
                    media_color_space = clip_color_space;
                }
            }

            if let Some(ti_type) = child_text(clip_el, "TimeInterpolationType")
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                retime_interpolation = match ti_type {
                    0 => RetimeInterpolation::FrameSampling,
                    1 => RetimeInterpolation::FrameBlending,
                    2 => RetimeInterpolation::OpticalFlow,
                    _ => RetimeInterpolation::Default,
                };
            }
            if let Some(stfp) = child_text(clip_el, "ScaleToFramePolicy")
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                scale_to_frame_policy = stfp;
            }

            if let Some(inner) = clip_el.children().find(|n| n.has_tag_name("Clip")) {
                clip_markers = parse_marker_owner(
                    inner.children().find(|n| n.has_tag_name("MarkerOwner")),
                    by_id,
                    seq_fps,
                    MarkerScope::Clip,
                );
                if let Some(ip) =
                    child_text(inner, "InPoint").and_then(|s| s.trim().parse::<i64>().ok())
                {
                    source_in_ticks = Some(ip);
                    raw_clip_in_ticks = Some(ip);
                    source_in_frame = source_fps.adobe_ticks_to_frames(ip);
                }
                if let Some(op) =
                    child_text(inner, "OutPoint").and_then(|s| s.trim().parse::<i64>().ok())
                {
                    source_out_ticks = Some(op);
                    raw_clip_out_ticks = Some(op);
                    source_out_frame = source_fps.adobe_ticks_to_frames(op);
                }
                if let Some(mp) = child_text(inner, "MaintainAudioPitch")
                    .or_else(|| child_text(clip_el, "MaintainAudioPitch"))
                {
                    if mp.trim().eq_ignore_ascii_case("true") {
                        maintain_audio_pitch = Some(true);
                    } else if mp.trim().eq_ignore_ascii_case("false") {
                        maintain_audio_pitch = Some(false);
                    }
                } else if let Some(ats) = child_text(clip_el, "AudioTimeScalerSettings") {
                    if ats.contains("\"mp\":true") || ats.contains("\"mp\": true") {
                        maintain_audio_pitch = Some(true);
                    } else if ats.contains("\"mp\":false") || ats.contains("\"mp\": false") {
                        maintain_audio_pitch = Some(false);
                    }
                }
                if let Some(ps) = child_text(inner, "PlaybackSpeed")
                    .or_else(|| child_text(clip_el, "PlaybackSpeed"))
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                {
                    speed_percent = ps * 100.0;
                }
                if child_text(inner, "PlayBackwards")
                    .or_else(|| child_text(clip_el, "PlayBackwards"))
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false)
                {
                    reversed = true;
                    if speed_percent > 0.0 {
                        speed_percent = -speed_percent;
                    }
                } else if speed_percent < 0.0 {
                    reversed = true;
                }

                // Native Premiere Pro Time Remapping lives directly on <Clip><TimeRemapping ObjectRef="..."/>
                // and composes with static <PlaybackSpeed>, <PlayBackwards>, and remap-domain <InPoint>/<OutPoint>.
                if let Some(tr_node) = inner
                    .children()
                    .find(|n| n.has_tag_name("TimeRemapping"))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                {
                    let clip_dur_sec =
                        (end_frame.saturating_sub(start_frame).max(1) as f64) / seq_fps.as_f64().max(1.0);
                    let static_speed = if speed_percent.is_finite() && speed_percent.abs() > 1e-4 {
                        speed_percent.abs() / 100.0
                    } else {
                        1.0
                    };
                    if let Some(composed) = parse_native_clip_time_remapping(
                        tr_node,
                        by_id,
                        by_uid,
                        raw_clip_in_ticks,
                        raw_clip_out_ticks,
                        source_in_frame,
                        source_fps,
                        clip_dur_sec,
                        static_speed,
                        reversed,
                    ) {
                        has_native_time_remapping = true;
                        static_speed_factor = static_speed;
                        speed_percent = composed.speed_percent;
                        reversed = composed.reversed;
                        speed_keyframes = composed.speed_keyframes;
                        let s_in_ticks = (composed.source_min_sec * ADOBE_TICKS_PER_SECOND as f64)
                            .round() as i64;
                        let s_out_ticks = (composed.source_max_sec * ADOBE_TICKS_PER_SECOND as f64)
                            .round() as i64;
                        source_in_ticks = Some(s_in_ticks.max(0));
                        source_out_ticks = Some(s_out_ticks.max(s_in_ticks.max(0).saturating_add(1)));
                        source_in_frame =
                            (composed.source_min_sec * source_fps.as_f64()).round() as i64;
                        source_out_frame = ((composed.source_max_sec * source_fps.as_f64()).round()
                            as i64)
                            .max(source_in_frame.saturating_add(1));
                        if composed.media_dur_sec > 0.0 {
                            let ub_frames =
                                (composed.media_dur_sec * source_fps.as_f64()).round() as i64;
                            if source_full_duration < ub_frames {
                                source_full_duration = ub_frames;
                            }
                        }
                    }
                }
            }

            // Extract ordered 1-based `(stream_1based, chan_in_stream_1based)` source audio channel
            // routing from ALL `SecondaryContents/SecondaryContentItem` elements on the `AudioClip`.
            if kind == TrackKind::Audio {
                clip_audio_channels_hint = extract_audio_stream_channels(clip_el);
                if let Some(sec_contents) = clip_el
                    .children()
                    .find(|n| n.has_tag_name("SecondaryContents"))
                {
                    for sec_item in sec_contents
                        .children()
                        .filter(|n| n.has_tag_name("SecondaryContentItem"))
                    {
                        let Some(sec_node) = resolve_node(sec_item, by_id, by_uid) else {
                            continue;
                        };
                        let ch_idx = child_text(sec_node, "ChannelIndex")
                            .and_then(|s| s.trim().parse::<u32>().ok())
                            .unwrap_or(0);
                        let mut stream_1based: Option<u32> = None;
                        if let Some(content_ref) = sec_node
                            .children()
                            .find(|n| n.has_tag_name("Content"))
                        {
                            if let Some(oref) = content_ref.attribute("ObjectRef")
                                && let Some(&st) =
                                    audio_layout_index.source_id_to_stream_idx.get(oref)
                            {
                                stream_1based = Some(st);
                            }
                            if stream_1based.is_none()
                                && let Some(src_el) = resolve_node(content_ref, by_id, by_uid)
                                && let Some(ms) =
                                    src_el.children().find(|n| n.has_tag_name("MediaSource"))
                                && let Some(mref) = ms.children().find(|n| n.has_tag_name("Media"))
                                && let Some(muid) = mref
                                    .attribute("ObjectURef")
                                    .or_else(|| mref.attribute("ObjectRef"))
                                && let Some(&st) =
                                    audio_layout_index.media_uid_to_stream_idx.get(muid)
                            {
                                stream_1based = Some(st);
                            }
                        }
                        let st = stream_1based.unwrap_or_else(|| {
                            audio_layout_index
                                .media_uid_to_stream_idx
                                .get(&media_id)
                                .copied()
                                .unwrap_or(1)
                        });
                        audio_source_channels.push((st, ch_idx + 1));
                    }
                }
                // Unify secondary audio-stream Media UIDs (e.g. Stream 3/4 of a 4× mono `.mov`)
                // onto the MasterClip's primary Media UID so all streams share one MediaAsset.
                if let Some(primary_uid) = audio_layout_index
                    .secondary_media_uid_to_primary
                    .get(&media_id)
                {
                    media_id = primary_uid.clone();
                }
                if let Some(&(first_st, first_ch)) = audio_source_channels.first() {
                    if let Some(streams) = audio_layout_index
                        .primary_uid_to_stream_channels
                        .get(&media_id)
                    {
                        let prior: u32 = streams
                            .iter()
                            .take(first_st.saturating_sub(1) as usize)
                            .sum();
                        audio_channel = (prior + first_ch).max(1);
                    } else if first_st > 1 && first_ch == 1 {
                        audio_channel = first_st;
                    } else {
                        audio_channel = first_ch.max(1);
                    }
                }
            }
        }
    }

    // Register or update media asset record
    if is_adjustment_layer && kind == TrackKind::Video {
        source_kind = ClipSourceKind::AdjustmentLayer;
        solid_color = None;
        media_id.clear();
        media_path.clear();
    } else if is_synthetic_graphic && kind == TrackKind::Video {
        source_kind = ClipSourceKind::Title;
        solid_color = None;
        media_id.clear();
        media_path.clear();
    } else if source_kind == ClipSourceKind::SolidColor {
        media_id.clear();
        media_path.clear();
    }

    let resolved_media_id = if source_kind.is_synthetic() {
        String::new()
    } else if !media_id.is_empty() {
        media_id.clone()
    } else if !media_path.is_empty() {
        media_path.clone()
    } else {
        name.clone()
    };

    let dur_est = source_full_duration
        .max(source_out_frame)
        .max((end_frame - start_frame).max(1));

    // Register or update media asset record only for actual media-backed clips
    // (never pollute media_assets with nested sequence / multicam / synthetic title / adjustment layer containers).
    if source_kind == ClipSourceKind::Media && !media_path.is_empty() {
        media_map
            .entry(resolved_media_id.clone())
            .and_modify(|existing| {
                if existing.duration_frames < dur_est {
                    existing.duration_frames = dur_est;
                }
                if existing.width == 0 && source_w > 0 && kind == TrackKind::Video {
                    existing.width = source_w;
                    existing.height = source_h;
                }
                if existing.media_kind == MediaKind::Audio && media_kind == MediaKind::Video {
                    existing.media_kind = MediaKind::Video;
                }
                if existing.color_space.is_none() && media_color_space.is_some() {
                    existing.color_space = media_color_space.clone();
                }
                if existing.alpha_mode == AlphaMode::Default
                    && media_alpha_mode != AlphaMode::Default
                {
                    existing.alpha_mode = media_alpha_mode;
                }
                if existing.pixel_aspect_ratio.is_none() && media_par.is_some() {
                    existing.pixel_aspect_ratio = media_par;
                }
                if existing.rotation_deg.is_none() && media_rotation.is_some() {
                    existing.rotation_deg = media_rotation;
                }
                if kind == TrackKind::Audio && audio_channel > existing.audio_channels {
                    existing.audio_channels = audio_channel;
                }
                if existing.proxy_path.is_none() && media_proxy_path.is_some() {
                    existing.proxy_path = media_proxy_path.clone();
                }
                if let Some(ref mname) = master_clip_name {
                    let norm_path = media_path.replace('\\', "/");
                    let fname = Path::new(&norm_path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    let proxy_fname = existing.proxy_path.as_deref().and_then(|p| {
                        let norm = p.replace('\\', "/");
                        Path::new(&norm)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(str::to_string)
                    });
                    let existing_is_raw = existing.name == fname
                        || proxy_fname.as_deref().is_some_and(|pf| existing.name == pf);
                    let mname_is_raw =
                        mname == fname || proxy_fname.as_deref().is_some_and(|pf| mname == pf);
                    if existing_is_raw && !mname_is_raw {
                        existing.name = mname.clone();
                    }
                }
            })
            .or_insert_with(|| MediaAsset {
                id: resolved_media_id.clone(),
                name: master_clip_name
                    .clone()
                    .or_else(|| {
                        Path::new(&media_path.replace('\\', "/"))
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_else(|| name.clone()),
                path: media_path.clone(),
                proxy_path: media_proxy_path.clone(),
                audio_stream_channels: audio_layout_index
                    .primary_uid_to_stream_channels
                    .get(&resolved_media_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        clip_audio_channels_hint
                            .filter(|_| kind == TrackKind::Audio)
                            .map(|c| vec![c])
                            .unwrap_or_default()
                    }),
                audio_track_mappings: Vec::new(),
                media_kind,
                width: if kind == TrackKind::Video {
                    source_w
                } else {
                    0
                },
                height: if kind == TrackKind::Video {
                    source_h
                } else {
                    0
                },
                frame_rate: source_fps,
                duration_frames: dur_est,
                source_tc_frame,
                source_tc_string: frames_to_timecode(source_tc_frame, source_fps),
                audio_channels: audio_layout_index
                    .primary_uid_to_stream_channels
                    .get(&resolved_media_id)
                    .map(|v| v.iter().sum::<u32>())
                    .filter(|&sum| sum > 0)
                    .unwrap_or_else(|| {
                        if kind == TrackKind::Audio {
                            clip_audio_channels_hint
                                .unwrap_or(2)
                                .max(audio_channel)
                        } else {
                            2
                        }
                    }),
                audio_sample_rate: sample_rate,
                color_space: media_color_space.clone(),
                video_codec: None,
                audio_codec: None,
                alpha_mode: media_alpha_mode,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: media_par,
                rotation_deg: media_rotation,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            });
    }

    // Extract components (Motion, Opacity, Volume, Lumetri, Time Remapping, and ALL other video/audio effects!)
    let mut motion = MotionTransform::default();
    let mut opacity = 100.0f64;
    let mut opacity_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut blend_mode = BlendMode::Normal;
    let mut volume_db = 0.0f64;
    let mut volume_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut pan = 0.0f64;
    let mut pan_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut pitch_semitones = 0.0f64;
    let mut lumetri_effects: Vec<LumetriData> = Vec::new();
    let mut effects: Vec<EffectInstance> = Vec::new();
    let mut title_data: Option<TitleData> = None;
    let mut geometry2_opacity: Option<(f64, Vec<ScalarKeyframe>)> = None;

    let clip_dur_sec =
        (end_frame.saturating_sub(start_frame).max(1) as f64) / seq_fps.as_f64().max(1.0);
    let kf_ctx = PremiereKeyframeCtx {
        start_ticks: seq_fps.frames_to_adobe_ticks(start_frame.max(0)),
        end_ticks: seq_fps.frames_to_adobe_ticks(end_frame.max(start_frame.saturating_add(1))),
        in_ticks: raw_clip_in_ticks
            .or(source_in_ticks)
            .unwrap_or_else(|| source_fps.frames_to_adobe_ticks(source_in_frame.max(0))),
        out_ticks: raw_clip_out_ticks.or(source_out_ticks).unwrap_or_else(|| {
            source_fps.frames_to_adobe_ticks(source_out_frame.max(source_in_frame.saturating_add(1)))
        }),
        speed_factor: if has_native_time_remapping {
            static_speed_factor
        } else if speed_percent.is_finite() && speed_percent.abs() > 1e-3 {
            speed_percent.abs() / 100.0
        } else {
            1.0
        },
        clip_dur_sec,
    };

    if let Some(chain) = cti
        .children()
        .find(|n| n.has_tag_name("ComponentOwner"))
        .and_then(|co| co.children().find(|n| n.has_tag_name("Components")))
        .and_then(|r| resolve_node(r, by_id, by_uid))
    {
        let comp_list = chain
            .children()
            .find(|n| n.has_tag_name("Components"))
            .or_else(|| {
                chain
                    .children()
                    .find(|n| n.has_tag_name("ComponentChain"))
                    .and_then(|cc| cc.children().find(|n| n.has_tag_name("Components")))
            });

        if let Some(comp_list) = comp_list {
            for comp_ref in comp_list.children().filter(|n| n.has_tag_name("Component")) {
                let Some(component) = resolve_node(comp_ref, by_id, by_uid) else {
                    continue;
                };
                let match_name = child_text(component, "MatchName")
                    .or_else(|| child_text(component, "FilterMatchName"))
                    .unwrap_or_default();
                let lower = match_name.to_ascii_lowercase();
                let is_intrinsic = find_descendant(component, "Intrinsic")
                    .and_then(|n| n.text())
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                let is_bypassed = nested_text(component, &["Component", "Bypass"])
                    .or_else(|| child_text(component, "Bypass"))
                    .or_else(|| {
                        find_descendant(component, "Bypass")
                            .and_then(|n| n.text())
                            .map(|s| s.to_string())
                    })
                    .map(|v| v.trim().eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                let display_name = child_text(component, "InstanceName")
                    .or_else(|| nested_text(component, &["Component", "DisplayName"]))
                    .or_else(|| {
                        find_descendant(component, "DisplayName")
                            .and_then(|n| n.text())
                            .map(|s| s.to_string())
                    })
                    .or_else(|| child_text(component, "Name"))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| match_name.clone());

                if lower.contains("adbe motion") {
                    if !is_bypassed {
                        parse_motion_component(component, by_id, &kf_ctx, &mut motion);
                    }
                    continue;
                }
                if source_kind == ClipSourceKind::AdjustmentLayer
                    && (lower == "ae.adbe geometry2" || lower.contains("adbe geometry2"))
                {
                    if !is_bypassed
                        && let Some(op) =
                            parse_geometry2_component(component, by_id, &kf_ctx, &mut motion)
                    {
                        geometry2_opacity = Some(op);
                    }
                    continue;
                }
                if lower.contains("time remapping")
                    || lower.contains("timeremapping")
                    || display_name.eq_ignore_ascii_case("time remapping")
                {
                    if !has_native_time_remapping
                        && !is_bypassed
                        && let Some((ramp_speed, ramp_rev, kfs)) = parse_time_remapping_component(
                            component,
                            by_id,
                            start_frame,
                            end_frame,
                            source_in_frame,
                            source_in_ticks,
                            source_fps,
                            seq_fps,
                        )
                    {
                        speed_percent = ramp_speed;
                        reversed = ramp_rev;
                        speed_keyframes = kfs;
                    }
                    continue;
                }
                if kind == TrackKind::Video
                    && (lower == "ae.adbe horizontal flip"
                        || lower.contains("horizontal flip")
                        || display_name.eq_ignore_ascii_case("horizontal flip"))
                {
                    if !is_bypassed {
                        motion.flip_h = !motion.flip_h;
                    }
                    continue;
                }
                if kind == TrackKind::Video
                    && (lower == "ae.adbe vertical flip"
                        || lower.contains("vertical flip")
                        || display_name.eq_ignore_ascii_case("vertical flip"))
                {
                    if !is_bypassed {
                        motion.flip_v = !motion.flip_v;
                    }
                    continue;
                }
                if lower.contains("lumetri") {
                    if !is_bypassed {
                        let order = lumetri_effects.len();
                        let mut lum = parse_lumetri_component_with_hashes(
                            component,
                            order,
                            by_id,
                            arb_hash_index,
                        );
                        if kind == TrackKind::Video {
                            let masks = crate::masks::parse_filter_masks(
                                component,
                                by_id,
                                arb_hash_index,
                                kf_ctx.in_ticks,
                                kf_ctx.speed_factor,
                                seq_w.max(1) as f64,
                                seq_h.max(1) as f64,
                            );
                            if !masks.is_empty() {
                                lum.is_animated |= masks.iter().any(|m| m.is_tracked());
                                lum.masks = masks;
                            }
                        }
                        lumetri_effects.push(lum);
                    }
                    continue;
                }
                if lower.contains("adbe opacity") {
                    if is_bypassed {
                        continue;
                    }
                    let params = extract_effect_params(component, by_id);
                    let mut has_unhandled_animation = false;
                    let mut p2_code: Option<i64> = None;
                    let mut p3_code: Option<i64> = None;
                    for p in &params {
                        match p.id.as_str() {
                            "1" => {
                                if let Ok(val) = p.value.parse::<f64>()
                                    && val.is_finite()
                                {
                                    opacity = val.clamp(0.0, 100.0);
                                }
                            }
                            "2" => {
                                p2_code = p
                                    .value
                                    .parse::<f64>()
                                    .ok()
                                    .filter(|v| v.is_finite())
                                    .map(|v| v.round() as i64);
                                if p.is_animated {
                                    has_unhandled_animation = true;
                                }
                            }
                            "3" => {
                                p3_code = p
                                    .value
                                    .parse::<f64>()
                                    .ok()
                                    .filter(|v| v.is_finite())
                                    .map(|v| v.round() as i64);
                                if p.is_animated {
                                    has_unhandled_animation = true;
                                }
                            }
                            _ => {
                                if p.is_animated {
                                    has_unhandled_animation = true;
                                }
                            }
                        }
                    }
                    if let Some(op_kfs) = parse_opacity_keyframes(component, by_id, &kf_ctx) {
                        if let Some(first) = op_kfs.first() {
                            opacity = first.value.clamp(0.0, 100.0);
                        }
                        if op_kfs.len() > 1 {
                            opacity_keyframes = op_kfs;
                        }
                    } else if params.iter().any(|p| p.id == "1" && p.is_animated) {
                        has_unhandled_animation = true;
                    }
                    if let Some(bm) = p3_code
                        .filter(|&c| c != 0)
                        .and_then(BlendMode::from_premiere_param3)
                        .or_else(|| {
                            p2_code
                                .filter(|&c| c != 18)
                                .and_then(BlendMode::from_premiere_param2)
                        })
                    {
                        blend_mode = bm;
                    }
                    // Only flag Opacity as a manual-review effect when it has unhandled animation
                    // (e.g. animated blend mode or unparseable mask/opacity curve); standard Opacity
                    // keyframes and static opacity/blend modes are natively represented in IR.
                    let opacity_masks = if kind == TrackKind::Video {
                        crate::masks::parse_filter_masks(
                            component,
                            by_id,
                            arb_hash_index,
                            kf_ctx.in_ticks,
                            kf_ctx.speed_factor,
                            seq_w.max(1) as f64,
                            seq_h.max(1) as f64,
                        )
                    } else {
                        Vec::new()
                    };
                    if has_unhandled_animation || !opacity_masks.is_empty() {
                        effects.push(EffectInstance {
                            id: component.attribute("ObjectID").unwrap_or("").to_string(),
                            match_name,
                            display_name: "Opacity".to_string(),
                            category: EffectCategory::Transform,
                            media_kind: kind,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: has_unhandled_animation
                                || opacity_masks.iter().any(|m| m.is_tracked()),
                            parameters: params,
                            masks: opacity_masks,
                        });
                    }
                    continue;
                }
                // Parse intrinsic audio clip volume (`AE.ADBE Volume` / `Internal Volume`)
                if kind == TrackKind::Audio
                    && (lower.contains("adbe volume")
                        || lower.starts_with("internal volume")
                        || component.tag_name().name() == "AudioFader")
                    && !lower.contains("channel volume")
                {
                    if !is_bypassed {
                        parse_volume_component(
                            component,
                            by_id,
                            &kf_ctx,
                            &mut volume_db,
                            &mut volume_keyframes,
                        );
                    }
                    continue;
                }
                // Parse intrinsic audio clip panner / balance (`AE.ADBE Panner` / `Internal Balance` / `*PanProcessor`)
                if kind == TrackKind::Audio
                    && (lower.contains("adbe panner")
                        || lower.contains("adbe balance")
                        || lower.starts_with("internal panner")
                        || lower.starts_with("internal balance")
                        || component.tag_name().name().ends_with("PanProcessor"))
                {
                    if !is_bypassed {
                        parse_panner_component(
                            component,
                            by_id,
                            &kf_ctx,
                            &mut pan,
                            &mut pan_keyframes,
                        );
                    }
                    continue;
                }
                // Parse Premiere Essential Graphics Text (`AE.ADBE Text`) into canonical TitleData
                if kind == TrackKind::Video && lower == "ae.adbe text" {
                    if !is_bypassed
                        && let Some((txt, mut st)) = parse_premiere_text_component(
                            component,
                            by_id,
                            arb_hash_index,
                            seq_w,
                            seq_h,
                        )
                    {
                        if let Some(existing) = title_data.as_mut() {
                            if !txt.is_empty() {
                                if !existing.text.is_empty() {
                                    existing.text.push('\n');
                                }
                                existing.text.push_str(&txt);
                            }
                        } else {
                            if st.font_family.is_none() && st.font_size.is_none() {
                                st.template_name = Some("Essential Graphics".to_string());
                            }
                            title_data = Some(TitleData {
                                text: txt,
                                kind: TitleKind::EssentialGraphic,
                                style: st,
                            });
                        }
                        source_kind = ClipSourceKind::Title;
                        media_path.clear();
                    }
                    continue;
                }
                // Parse Premiere Crop effect (`AE.ADBE AECrop` / `AE.ADBE Crop`) directly into
                // canonical `MotionTransform.crop_*` when unmasked and `Zoom` (`PID=5`) is off.
                if kind == TrackKind::Video
                    && (lower == "ae.adbe aecrop" || lower == "ae.adbe crop")
                {
                    let has_masks = !crate::masks::parse_filter_masks(
                        component,
                        by_id,
                        arb_hash_index,
                        kf_ctx.in_ticks,
                        kf_ctx.speed_factor,
                        seq_w.max(1) as f64,
                        seq_h.max(1) as f64,
                    )
                    .is_empty();
                    if !has_masks
                        && (is_bypassed
                            || parse_ae_crop_component(component, by_id, &kf_ctx, &mut motion))
                    {
                        continue;
                    }
                }
                // Parse Premiere Pitch Shifter (`AE.ADBE PitchShifter` / `Pitch Shifter`)
                if kind == TrackKind::Audio
                    && (lower.contains("pitchshifter")
                        || lower.contains("pitch shifter")
                        || lower.contains("adbe pitch")
                        || display_name.eq_ignore_ascii_case("pitch shifter"))
                {
                    if !is_bypassed {
                        parse_pitch_shifter_component(component, by_id, &mut pitch_semitones);
                    }
                    continue;
                }
                // Skip remaining intrinsic audio channel volume components
                if is_intrinsic
                    || lower.contains("adbe volume")
                    || lower.contains("adbe panner")
                    || lower.contains("adbe channel volume")
                    || lower.starts_with("internal volume")
                    || lower.starts_with("internal channel volume")
                {
                    continue;
                }

                if !match_name.is_empty() {
                    let params = extract_effect_params(component, by_id);
                    let masks = if kind == TrackKind::Video {
                        crate::masks::parse_filter_masks(
                            component,
                            by_id,
                            arb_hash_index,
                            kf_ctx.in_ticks,
                            kf_ctx.speed_factor,
                            seq_w.max(1) as f64,
                            seq_h.max(1) as f64,
                        )
                    } else {
                        Vec::new()
                    };
                    let is_animated = params.iter().any(|p| p.is_animated)
                        || masks.iter().any(|m| m.is_tracked());
                    let category = classify_effect_category(&lower, kind);
                    effects.push(EffectInstance {
                        id: component.attribute("ObjectID").unwrap_or("").to_string(),
                        match_name,
                        display_name,
                        category,
                        media_kind: kind,
                        enabled: !is_bypassed,
                        is_intrinsic: false,
                        is_animated,
                        parameters: params,
                        masks,
                    });
                }
            }
        }
    }

    if let Some((geom_op, geom_op_kfs)) = geometry2_opacity {
        let base_op = opacity;
        let geom_clamped = if geom_op.is_finite() {
            geom_op.clamp(0.0, 100.0)
        } else {
            100.0
        };
        opacity = (base_op * geom_clamped / 100.0).clamp(0.0, 100.0);
        if !geom_op_kfs.is_empty() && opacity_keyframes.is_empty() {
            opacity_keyframes = geom_op_kfs
                .into_iter()
                .map(|kf| ScalarKeyframe {
                    time_sec: kf.time_sec,
                    value: (base_op * kf.value.clamp(0.0, 100.0) / 100.0).clamp(0.0, 100.0),
                    interpolation: kf.interpolation,
                })
                .collect();
        } else if geom_op_kfs.is_empty() && !opacity_keyframes.is_empty() {
            let factor = geom_clamped / 100.0;
            for kf in &mut opacity_keyframes {
                kf.value = (kf.value * factor).clamp(0.0, 100.0);
            }
        } else if !geom_op_kfs.is_empty() && !opacity_keyframes.is_empty() {
            let eval_curve = |sorted: &[ScalarKeyframe], t: f64| -> f64 {
                if t <= sorted[0].time_sec {
                    return sorted[0].value;
                }
                let last = sorted.last().unwrap();
                if t >= last.time_sec {
                    return last.value;
                }
                for w in sorted.windows(2) {
                    if t <= w[1].time_sec {
                        let dt = w[1].time_sec - w[0].time_sec;
                        if dt.abs() < 1e-9 {
                            return w[1].value;
                        }
                        let frac = ((t - w[0].time_sec) / dt).clamp(0.0, 1.0);
                        return w[0].value + (w[1].value - w[0].value) * frac;
                    }
                }
                last.value
            };
            let mut sa = opacity_keyframes;
            sa.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            let mut sb = geom_op_kfs;
            sb.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            let mut times: Vec<f64> = sa
                .iter()
                .chain(sb.iter())
                .map(|k| k.time_sec)
                .filter(|t| t.is_finite())
                .collect();
            times.sort_by(|a, b| a.total_cmp(b));
            let mut deduped: Vec<f64> = Vec::with_capacity(times.len());
            for t in times {
                if deduped.last().is_none_or(|&prev| (t - prev).abs() > 1e-4) {
                    deduped.push(t);
                }
            }
            opacity_keyframes = deduped
                .into_iter()
                .map(|t| {
                    let a = eval_curve(&sa, t).clamp(0.0, 100.0);
                    let b = eval_curve(&sb, t).clamp(0.0, 100.0);
                    ScalarKeyframe {
                        time_sec: t,
                        value: (a * b / 100.0).clamp(0.0, 100.0),
                        interpolation: Default::default(),
                    }
                })
                .collect();
            if let Some(first) = opacity_keyframes.first() {
                opacity = first.value;
            }
        }
    }

    // Detect Adobe Essential Sound panel processing stored in TrackItem Properties (ESP.*)
    if kind == TrackKind::Audio
        && let Some(props) = ti_inner.and_then(|n| find_descendant(n, "Properties"))
        && let Some(mode) = child_text(props, "ESP.AdjustmentsModeID").filter(|s| !s.is_empty())
    {
        let mut esp_params = Vec::new();
        for p in props.children().filter(|n| n.is_element()) {
            let tag = p.tag_name().name();
            if (tag.starts_with("ESP.RestorationSection.")
                || tag.starts_with("ESP.ClaritySection.")
                || tag.starts_with("ESP.Loudness")
                || tag.starts_with("ESP.CreativeSection.")
                || tag.starts_with("ESP.SoundEffectsSection.")
                || tag.starts_with("ESP.EnhanceSpeech"))
                && let Some(val) = p.text().map(str::trim).filter(|v| {
                    !v.is_empty()
                        && !v.eq_ignore_ascii_case("false")
                        && *v != "0"
                        && *v != "0.0"
                })
            {
                esp_params.push(EffectParameter {
                    id: tag.to_string(),
                    name: tag.trim_start_matches("ESP.").to_string(),
                    value: val.to_string(),
                    is_animated: false,
                });
            }
        }
        if !esp_params.is_empty() {
            let mode_label = match mode.as_str() {
                "dialog" => "Dialogue",
                "music" => "Music",
                "sfx" => "SFX",
                "ambience" => "Ambience",
                other => other,
            };
            effects.push(EffectInstance {
                id: format!("esp-{ti_obj_id}"),
                match_name: format!("Premiere.EssentialSound.{mode}"),
                display_name: format!("Essential Sound ({mode_label})"),
                category: EffectCategory::Audio,
                media_kind: TrackKind::Audio,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: esp_params,
                masks: Vec::new(),
            });
        }
    }

    // Premiere Pro `ScaleToFramePolicy == 1` ("Scale to Frame Size") pre-scales the source
    // raster `(source_w * par, source_h)` to fit inside `(seq_w, seq_h)` BEFORE `AE.ADBE Motion`
    // Scale runs. Convert into canonical native-pixel scale so Resolve / FCP / Kdenlive / Premiere
    // writers reproduce the exact same on-screen size.
    if kind == TrackKind::Video
        && scale_to_frame_policy == 1
        && (source_kind == ClipSourceKind::Media || source_kind.is_nested_container())
        && source_w > 0
        && source_h > 0
        && seq_w > 0
        && seq_h > 0
    {
        let par = media_par
            .filter(|p| p.is_finite() && *p > 0.0)
            .unwrap_or(1.0);
        let eff_w = (source_w as f64) * par;
        let fit = (seq_w as f64 / eff_w).min(seq_h as f64 / source_h as f64);
        if fit.is_finite() && fit > 1e-6 && (fit - 1.0).abs() > 1e-4 {
            motion.scale *= fit;
            if let Some(sy) = motion.scale_y.as_mut() {
                *sy *= fit;
            }
            for kf in &mut motion.scale_keyframes {
                kf.value *= fit;
            }
            for kf in &mut motion.scale_y_keyframes {
                kf.value *= fit;
            }
        }
    }

    if source_kind == ClipSourceKind::Title {
        if let Some(ref td) = title_data {
            if let Some(first_line) = td
                .text
                .lines()
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                name = first_line.to_string();
            }
        } else {
            title_data = Some(TitleData {
                text: name.clone(),
                kind: TitleKind::EssentialGraphic,
                style: TextStyle::default(),
            });
        }
    }

    Clip {
        id: if ti_obj_id.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            ti_obj_id.to_string()
        },
        name,
        media_id: if source_kind.is_synthetic() {
            String::new()
        } else {
            resolved_media_id
        },
        media_path,
        media_kind,
        source_kind,
        solid_color,
        active_angle,
        start_frame,
        end_frame,
        start_ticks,
        end_ticks,
        source_in_frame,
        source_out_frame,
        source_in_ticks,
        source_out_ticks,
        source_fps,
        source_width: source_w,
        source_height: source_h,
        speed_percent,
        reversed,
        speed_keyframes,
        retime_interpolation,
        maintain_audio_pitch,
        enabled,
        audio_channel,
        audio_source_channels,
        link_group_id: link_map.get(ti_obj_id).cloned(),
        label_name,
        label_preset_index,
        motion,
        opacity,
        opacity_keyframes,
        blend_mode,
        volume_db,
        volume_keyframes,
        pan,
        pan_keyframes,
        pitch_semitones,
        fade_in_frames: 0,
        fade_out_frames: 0,
        fade_in_curve: None,
        fade_out_curve: None,
        lumetri_effects,
        effects,
        markers: clip_markers,
        title_data,
    }
}
