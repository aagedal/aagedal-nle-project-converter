use super::child_text;
use super::effects::{decode_effect_filters, parse_resolve_in_frames_f64};
use super::media_pool::{decode_resolve_fps, is_still_image_path};
use super::transitions::{
    decode_clip_fields_blob, decode_resolve_transition_params, decode_transition_template_id,
};
use crate::audio::{decode_virtual_audio_track, decode_virtual_audio_track_channels};
use crate::grade::{
    decode_drx_body_top, has_resolve_stabilization_from_top,
    parse_resolve_grade_nodes_with_context_from_top,
};
use crate::state::resolve_color_to_premiere_label;
use crate::timemap::decode_media_timemap_full;
use crate::titles::{
    decode_fusion_text_plus_composition, decode_fusion_title_template_name,
    decode_subtitle_fields_text,
};
use crate::windows::parse_resolve_ofx_and_windows_from_top;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, Clip, ClipSourceKind, EffectCategory, EffectInstance, Marker,
    MediaAsset, MediaKind, Rational, ScalarKeyframe, SubtitleCue, SubtitleTrack, TextStyle,
    TitleData, TitleKind, Track, TrackKind, Transition, slice_speed_curve,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap};

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_resolve_tracks(
    root: Node<'_, '_>,
    vec_tag: &str,
    kind: TrackKind,
    width: u32,
    height: u32,
    seq_fps: Rational,
    start_tc_frame: i64,
    mp_container_by_id: &HashMap<String, (ClipSourceKind, String)>,
    seq_dims_by_id: &HashMap<String, (u32, u32)>,
    clip_markers_by_id: &HashMap<String, Vec<Marker>>,
    clip_color_by_id: &HashMap<String, u32>,
    media_assets: &mut BTreeMap<String, MediaAsset>,
    seq_idx: usize,
    pending_nested_reversals: &mut Vec<(usize, bool, usize, usize, i64, i64)>,
) -> Vec<Track> {
    let Some(vec_el) = root.children().find(|n| n.has_tag_name(vec_tag)) else {
        return Vec::new();
    };
    let mut tracks = Vec::new();
    for (idx, elem) in vec_el
        .children()
        .filter(|n| n.has_tag_name("Element"))
        .enumerate()
    {
        let Some(track_el) = elem.children().find(|n| n.has_tag_name("Sm2TiTrack")) else {
            continue;
        };
        let flags: u32 = child_text(track_el, "Flags")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let locked = (flags & 1) != 0;
        let disabled = (flags & 2) != 0;
        let name = child_text(track_el, "UserDefinedName")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if kind == TrackKind::Video {
                    format!("V{}", idx + 1)
                } else {
                    format!("A{}", idx + 1)
                }
            });

        let clip_tag = if kind == TrackKind::Video {
            "Sm2TiVideoClip"
        } else {
            "Sm2TiAudioClip"
        };
        let mut clips = Vec::new();
        let mut transitions = Vec::new();
        if let Some(items_el) = track_el.children().find(|n| n.has_tag_name("Items")) {
            for item_el in items_el.children().filter(|n| n.has_tag_name("Element")) {
                if let Some(tnode) = item_el
                    .children()
                    .find(|n| n.has_tag_name("Sm2TiTransition"))
                {
                    let raw_start = child_text(tnode, "Start")
                        .and_then(|s| parse_resolve_in_frames_f64(&s))
                        .map(|v| v.round() as i64)
                        .unwrap_or(0);
                    let dur = child_text(tnode, "Duration")
                        .and_then(|s| parse_resolve_in_frames_f64(&s))
                        .map(|v| v.round() as i64)
                        .unwrap_or(0);
                    if dur > 0 {
                        let start = raw_start.saturating_sub(start_tc_frame).max(0);
                        let ptype = child_text(tnode, "PrettyType")
                            .filter(|s| !s.is_empty())
                            .or_else(|| child_text(tnode, "Name").filter(|s| !s.is_empty()))
                            .unwrap_or_else(|| "Transition".to_string());
                        let tr_params = child_text(tnode, "EffectFiltersBA")
                            .as_deref()
                            .map(decode_resolve_transition_params)
                            .unwrap_or_default();
                        let (name, effect_id) = if ptype.eq_ignore_ascii_case("Fusion Transition") {
                            let template_id = child_text(tnode, "FieldsBlob")
                                .as_deref()
                                .and_then(decode_transition_template_id);
                            let raw_name = child_text(tnode, "Name")
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Transition"));
                            let resolved_name = raw_name
                                .or_else(|| {
                                    template_id
                                        .as_deref()
                                        .and_then(|t| t.rsplit('/').next())
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                })
                                .unwrap_or_else(|| ptype.clone());
                            let resolved_id =
                                template_id.unwrap_or_else(|| resolved_name.clone());
                            (resolved_name, resolved_id)
                        } else if ptype.eq_ignore_ascii_case("Push")
                            || ptype.eq_ignore_ascii_case("Slide")
                        {
                            let mut label = ptype.clone();
                            if tr_params.get("direction").map(String::as_str) == Some("right") {
                                label.push_str(" Right");
                            }
                            if let Some(mb) = tr_params
                                .get("motion_blur")
                                .and_then(|s| s.parse::<f64>().ok())
                                && mb > 0.0
                            {
                                let pct = (mb * 100.0).round() as u32;
                                if pct >= 100 {
                                    label.push_str(" (Motion Blur)");
                                } else {
                                    label.push_str(&format!(" (Motion Blur {pct}%)"));
                                }
                            }
                            (label.clone(), label)
                        } else {
                            (ptype.clone(), ptype)
                        };
                        let align_code = child_text(tnode, "AlignmentType")
                            .and_then(|s| s.trim().parse::<u32>().ok())
                            .unwrap_or(2);
                        let alignment = match align_code {
                            1 => "start".to_string(),
                            3 => "end".to_string(),
                            _ => "center".to_string(),
                        };
                        transitions.push(Transition {
                            name,
                            effect_id,
                            start_frame: start,
                            end_frame: start.saturating_add(dur),
                            alignment,
                            parameters: tr_params,
                        });
                    }
                    continue;
                }

                // Generators on video tracks: Basic Title (`Rich`), Solid Color, and test-pattern generators
                if kind == TrackKind::Video
                    && let Some(gnode) = item_el
                        .children()
                        .find(|n| n.has_tag_name("Sm2TiGenerator"))
                {
                    let pretty = child_text(gnode, "PrettyType").unwrap_or_default();
                    let raw_start = child_text(gnode, "Start")
                        .and_then(|s| parse_resolve_in_frames_f64(&s))
                        .map(|v| v.round() as i64)
                        .unwrap_or(0);
                    let dur = child_text(gnode, "Duration")
                        .and_then(|s| parse_resolve_in_frames_f64(&s))
                        .map(|v| v.round() as i64)
                        .unwrap_or(0);
                    if dur > 0 {
                        let start = raw_start.saturating_sub(start_tc_frame).max(0);
                        let g_db_id = gnode.attribute("DbId").unwrap_or("").to_string();
                        let g_name = child_text(gnode, "Name")
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| {
                                if pretty.is_empty() {
                                    "Title".to_string()
                                } else {
                                    pretty.clone()
                                }
                            });
                        let fx = child_text(gnode, "EffectFiltersBA")
                            .map(|h| decode_effect_filters(&h, 0, dur, seq_fps))
                            .unwrap_or_default();
                        let g_flags: u32 = child_text(gnode, "Flags")
                            .and_then(|s| s.trim().parse().ok())
                            .unwrap_or(0);
                        let label_preset_index = clip_color_by_id
                            .get(&g_db_id)
                            .and_then(|&c| resolve_color_to_premiere_label(c));
                        let label_name = label_preset_index
                            .map(|idx| format!("BE.Prefs.LabelColors.{idx}"));
                        let clip_markers = clip_markers_by_id
                            .get(&g_db_id)
                            .cloned()
                            .unwrap_or_default();

                        let pretty_lower = pretty.to_ascii_lowercase();
                        let is_solid_or_pattern = pretty_lower == "solid color"
                            || fx.solid_color.is_some()
                            || pretty_lower.contains("color bar")
                            || pretty_lower.contains("grey scale")
                            || pretty_lower.contains("gray scale")
                            || pretty_lower.contains("window")
                            || pretty_lower.contains("four color");

                        if let Some(title_data) = fx.rich_title.or_else(|| {
                            if pretty.eq_ignore_ascii_case("Rich")
                                || pretty.eq_ignore_ascii_case("Text")
                                || pretty_lower.contains("title")
                            {
                                Some(TitleData {
                                    text: g_name.clone(),
                                    kind: TitleKind::Basic,
                                    style: TextStyle::default(),
                                })
                            } else {
                                None
                            }
                        }) {
                            let display_name = title_data
                                .text
                                .lines()
                                .next()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .unwrap_or(g_name);
                            clips.push(Clip {
                                id: g_db_id,
                                name: display_name,
                                media_id: String::new(),
                                media_path: String::new(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::Title,
                                start_frame: start,
                                end_frame: start.saturating_add(dur),
                                source_in_frame: 0,
                                source_out_frame: dur,
                                source_fps: seq_fps,
                                source_width: width,
                                source_height: height,
                                enabled: (g_flags & 2) == 0,
                                label_name,
                                label_preset_index,
                                motion: fx.motion,
                                opacity: fx.opacity,
                                opacity_keyframes: fx.opacity_keyframes,
                                blend_mode: fx.blend_mode,
                                fade_in_frames: fx.video_fade_in_frames,
                                fade_out_frames: fx.video_fade_out_frames,
                                effects: fx.edit_ofx_effects,
                                markers: clip_markers,
                                title_data: Some(title_data),
                                ..Default::default()
                            });
                        } else if is_solid_or_pattern {
                            clips.push(Clip {
                                id: g_db_id,
                                name: g_name,
                                media_id: String::new(),
                                media_path: String::new(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::SolidColor,
                                solid_color: Some(fx.solid_color.unwrap_or_default()),
                                start_frame: start,
                                end_frame: start.saturating_add(dur),
                                source_in_frame: 0,
                                source_out_frame: dur,
                                source_fps: seq_fps,
                                source_width: width,
                                source_height: height,
                                enabled: (g_flags & 2) == 0,
                                label_name,
                                label_preset_index,
                                motion: fx.motion,
                                opacity: fx.opacity,
                                opacity_keyframes: fx.opacity_keyframes,
                                blend_mode: fx.blend_mode,
                                fade_in_frames: fx.video_fade_in_frames,
                                fade_out_frames: fx.video_fade_out_frames,
                                effects: fx.edit_ofx_effects,
                                markers: clip_markers,
                                ..Default::default()
                            });
                        }
                    }
                    continue;
                }

                let Some(cnode) = item_el.children().find(|n| n.has_tag_name(clip_tag)) else {
                    continue;
                };
                // Resolve writes sub-frame audio edits as `integer|<f64le hex>` on <Start>,
                // <Duration>, and <In>. Parse all three with fractional precision so sub-frame
                // audio clips are never dropped and exact tick boundaries survive to Premiere.
                let raw_start_f64 = child_text(cnode, "Start")
                    .and_then(|s| parse_resolve_in_frames_f64(&s))
                    .unwrap_or(0.0);
                let dur_f64 = child_text(cnode, "Duration")
                    .and_then(|s| parse_resolve_in_frames_f64(&s))
                    .unwrap_or(0.0);
                if dur_f64 <= 0.0 {
                    continue;
                }
                let start_f64 = (raw_start_f64 - start_tc_frame as f64).max(0.0);
                let end_f64 = start_f64 + dur_f64;
                let start = start_f64.round() as i64;
                let end = (end_f64.round() as i64).max(start.saturating_add(1));
                let dur = (end - start).max(1);
                let ticks_per_seq_frame = if seq_fps.num > 0 && seq_fps.den > 0 {
                    (ADOBE_TICKS_PER_SECOND as f64) * (seq_fps.den as f64) / (seq_fps.num as f64)
                } else {
                    ADOBE_TICKS_PER_SECOND as f64 / 25.0
                };
                let has_subframe_timeline = kind == TrackKind::Audio
                    && ((start_f64 - start as f64).abs() > 1e-4
                        || (end_f64 - end as f64).abs() > 1e-4
                        || (dur_f64 - dur as f64).abs() > 1e-4);
                let clip_start_ticks = has_subframe_timeline
                    .then(|| (start_f64 * ticks_per_seq_frame).round() as i64);
                let clip_end_ticks = has_subframe_timeline.then(|| {
                    ((end_f64 * ticks_per_seq_frame).round() as i64)
                        .max(clip_start_ticks.unwrap_or(0).saturating_add(1))
                });
                let in_raw = child_text(cnode, "In");
                let in_frame_f64 = in_raw
                    .as_deref()
                    .and_then(parse_resolve_in_frames_f64)
                    .unwrap_or(0.0);
                let in_frame = in_frame_f64.floor() as i64;
                let clip_fps = child_text(cnode, "MediaFrameRate")
                    .and_then(|h| decode_resolve_fps(&h))
                    .unwrap_or(seq_fps);
                let media_path = child_text(cnode, "MediaFilePath").unwrap_or_default();
                let media_id = child_text(cnode, "MediaRef").unwrap_or_else(|| media_path.clone());
                let mut cname = child_text(cnode, "Name").unwrap_or_else(|| "Clip".into());
                let vat_hex = child_text(cnode, "VirtualAudioTrackBA");
                let audio_source_channels = if kind == TrackKind::Audio {
                    vat_hex
                        .as_deref()
                        .map(decode_virtual_audio_track_channels)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let audio_channel = vat_hex
                    .as_deref()
                    .and_then(decode_virtual_audio_track)
                    .map(|(_, ch)| ch)
                    .or_else(|| {
                        child_text(cnode, "MediaTrackIdx")
                            .and_then(|s| s.trim().parse::<u32>().ok())
                            .filter(|&c| c > 0)
                    })
                    .unwrap_or(1);

                let clip_db_id = cnode.attribute("DbId").unwrap_or("").to_string();
                let pretty_type = child_text(cnode, "PrettyType").unwrap_or_default();
                let mut title_data: Option<TitleData> = None;
                let (source_kind, resolved_media_id) =
                    if kind == TrackKind::Video && pretty_type.eq_ignore_ascii_case("Adjustment Clip")
                    {
                        (ClipSourceKind::AdjustmentLayer, String::new())
                    } else if kind == TrackKind::Video
                        && pretty_type.eq_ignore_ascii_case("Fusion Title")
                    {
                        let comp_ba = cnode
                            .descendants()
                            .find(|n| n.has_tag_name("CompositionBA"))
                            .and_then(|n| n.text())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        title_data = comp_ba
                            .and_then(decode_fusion_text_plus_composition)
                            .or_else(|| {
                                let (tpl_name, tpl_path) = child_text(cnode, "FieldsBlob")
                                    .as_deref()
                                    .and_then(decode_fusion_title_template_name)
                                    .unwrap_or_else(|| (cname.clone(), None));
                                if cname.eq_ignore_ascii_case("Fusion Title")
                                    && !tpl_name.is_empty()
                                {
                                    cname = tpl_name.clone();
                                }
                                Some(TitleData {
                                    text: tpl_name,
                                    kind: TitleKind::FusionTextPlus,
                                    style: TextStyle {
                                        template_name: tpl_path,
                                        ..Default::default()
                                    },
                                })
                            });
                        (ClipSourceKind::Title, String::new())
                    } else {
                        match mp_container_by_id.get(&media_id) {
                            Some((sk, inner_seq_id)) => (*sk, inner_seq_id.clone()),
                            None => (ClipSourceKind::Media, media_id.clone()),
                        }
                    };

                let (mut speed_percent, mut reversed, mut freeze_hold_sec, mut speed_keyframes) =
                    child_text(cnode, "MediaTimemapBA")
                        .and_then(|h| decode_media_timemap_full(&h))
                        .unwrap_or((100.0, false, None, Vec::new()));
                let asset_is_image = match media_assets.get(&resolved_media_id) {
                    Some(a) => a.media_kind == MediaKind::Image,
                    None => is_still_image_path(&media_path),
                };
                let is_still_clip = kind == TrackKind::Video
                    && source_kind == ClipSourceKind::Media
                    && (asset_is_image
                        || (in_frame == 86_400
                            && freeze_hold_sec.is_some_and(|h| h.abs() < 1e-6)
                            && speed_keyframes.is_empty()));
                if is_still_clip {
                    speed_percent = 100.0;
                    reversed = false;
                    freeze_hold_sec = None;
                    speed_keyframes.clear();
                    if let Some(a) = media_assets.get_mut(&resolved_media_id) {
                        a.media_kind = MediaKind::Image;
                    }
                }
                let mut sliced_source_range: Option<(f64, f64)> = None;
                if speed_keyframes.len() > 2 && dur > 0 {
                    let clip_in_sec = in_frame_f64.max(0.0) / seq_fps.as_f64().max(1.0);
                    let clip_dur_sec = (dur as f64) / seq_fps.as_f64().max(1.0);
                    if let Some(sliced) =
                        slice_speed_curve(&speed_keyframes, clip_in_sec, clip_dur_sec)
                    {
                        speed_keyframes = sliced.speed_keyframes;
                        speed_percent = sliced.speed_percent;
                        reversed = sliced.reversed;
                        if sliced.freeze_hold_sec.is_some() {
                            freeze_hold_sec = sliced.freeze_hold_sec;
                        }
                        sliced_source_range = Some((sliced.source_min_sec, sliced.source_max_sec));
                    }
                }
                let (
                    effective_in_frame,
                    effective_out_frame,
                    effective_in_ticks,
                    effective_out_ticks,
                ) = if is_still_clip {
                    (0, dur.max(1), None, None)
                } else if let Some(hold_sec) = freeze_hold_sec {
                    let h = (hold_sec * clip_fps.as_f64()).round() as i64;
                    let h_ticks = (hold_sec.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
                    (h, h.saturating_add(dur.max(1)), Some(h_ticks), None)
                } else if let Some((s_min, s_max)) = sliced_source_range {
                    let s_in = (s_min.max(0.0) * clip_fps.as_f64()).round() as i64;
                    let s_out = ((s_max.max(s_min) * clip_fps.as_f64()).round() as i64)
                        .max(s_in.saturating_add(1));
                    let s_in_t = (s_min.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
                    let s_out_t = ((s_max.max(s_min) * ADOBE_TICKS_PER_SECOND as f64).round()
                        as i64)
                        .max(s_in_t.saturating_add(1));
                    (s_in, s_out, Some(s_in_t), Some(s_out_t))
                } else if let Some(first_kf) = speed_keyframes.first() {
                    let s_in = (first_kf.source_sec.max(0.0) * clip_fps.as_f64()).round() as i64;
                    let s_max = speed_keyframes
                        .iter()
                        .map(|k| k.source_sec)
                        .fold(first_kf.source_sec, f64::max);
                    let s_out = ((s_max.max(0.0) * clip_fps.as_f64()).round() as i64)
                        .max(s_in.saturating_add(1));
                    let s_in_t =
                        (first_kf.source_sec.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round()
                            as i64;
                    let s_out_t = ((s_max.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64)
                        .max(s_in_t.saturating_add(1));
                    (s_in, s_out, Some(s_in_t), Some(s_out_t))
                } else {
                    let fps_ratio = if seq_fps.as_f64() > 0.0
                        && clip_fps.as_f64() > 0.0
                        && (seq_fps.as_f64() - clip_fps.as_f64()).abs() > 1e-3
                    {
                        clip_fps.as_f64() / seq_fps.as_f64()
                    } else {
                        1.0
                    };
                    let spd = if speed_percent.is_finite() && speed_percent.abs() > 1e-3 {
                        speed_percent.abs() / 100.0
                    } else {
                        1.0
                    };
                    // Resolve stores `<In>` in record-domain frames (`source / source_fps / |speed| * seq_fps`,
                    // and measured backwards from media end when `reversed == true`). Normalize back into
                    // canonical source-media frames here AND preserve exact Adobe ticks so sub-source-frame
                    // J/L-cut sync (e.g. 25fps clips on odd 50fps timeline frames) survives round-trips.
                    let scaled_in = ((in_frame_f64.max(0.0)) * fps_ratio * spd).round() as i64;
                    let s_dur = ((dur_f64.max(1e-3)) * fps_ratio * spd).round().max(1.0) as i64;
                    let scaled_in_ticks =
                        (in_frame_f64.max(0.0) * spd * ticks_per_seq_frame).round() as i64;
                    let s_dur_ticks = (dur_f64.max(1e-3) * spd * ticks_per_seq_frame)
                        .round()
                        .max(1.0) as i64;
                    if reversed {
                        if source_kind.is_nested_container() {
                            pending_nested_reversals.push((
                                seq_idx,
                                kind == TrackKind::Video,
                                tracks.len(),
                                clips.len(),
                                scaled_in,
                                s_dur,
                            ));
                            (scaled_in, scaled_in.saturating_add(s_dur), None, None)
                        } else {
                            let asset_dur = media_assets
                                .get(&media_id)
                                .map(|a| a.duration_frames)
                                .unwrap_or(0);
                            if asset_dur > 0 {
                                let s_out = asset_dur.saturating_sub(scaled_in).max(s_dur);
                                let s_in = s_out.saturating_sub(s_dur).max(0);
                                let asset_ticks = clip_fps.frames_to_adobe_ticks(asset_dur);
                                let s_out_t =
                                    asset_ticks.saturating_sub(scaled_in_ticks).max(s_dur_ticks);
                                let s_in_t = s_out_t.saturating_sub(s_dur_ticks).max(0);
                                (s_in, s_out, Some(s_in_t), Some(s_out_t))
                            } else {
                                (
                                    scaled_in,
                                    scaled_in.saturating_add(s_dur),
                                    Some(scaled_in_ticks),
                                    Some(scaled_in_ticks.saturating_add(s_dur_ticks)),
                                )
                            }
                        }
                    } else {
                        (
                            scaled_in,
                            scaled_in.saturating_add(s_dur),
                            Some(scaled_in_ticks),
                            Some(scaled_in_ticks.saturating_add(s_dur_ticks)),
                        )
                    }
                };

                let (active_angle, link_group_id) = child_text(cnode, "FieldsBlob")
                    .map(|h| decode_clip_fields_blob(&h, &clip_db_id))
                    .unwrap_or((None, None));

                let mut fx = child_text(cnode, "EffectFiltersBA")
                    .map(|h| decode_effect_filters(&h, in_frame, dur, seq_fps))
                    .unwrap_or_default();

                // Backfill MediaAsset full path when Resolve 21.2 zstd-compressed BtVideoInfo/Clip
                // could not be unpacked directly from MpFolder.xml.
                let mut clip_w = width;
                let mut clip_h = height;
                let mut clip_par = 1.0_f64;
                if source_kind.is_nested_container() {
                    if let Some(&(sw, sh)) = seq_dims_by_id.get(&resolved_media_id)
                        && sw > 0
                        && sh > 0
                    {
                        clip_w = sw;
                        clip_h = sh;
                    }
                } else if let Some(asset) = media_assets.get_mut(&media_id) {
                    if !media_path.is_empty() && (asset.path.is_empty() || asset.path == asset.name)
                    {
                        asset.path = media_path.clone();
                    }
                    if asset.width > 0 && asset.height > 0 {
                        clip_w = asset.width;
                        clip_h = asset.height;
                    }
                    if let Some(par) = asset.pixel_aspect_ratio.filter(|p| p.is_finite() && *p > 0.0)
                    {
                        clip_par = par;
                    }
                }

                // Resolve's ZoomX/ZoomY are relative to the fitted frame ("Scale entire image to fit"),
                // whereas our canonical MotionTransform.scale (and Premiere's Motion Scale) is relative
                // to the clip's native source pixel dimensions. Convert fitted zoom -> native pixel scale.
                if kind == TrackKind::Video
                    && (source_kind == ClipSourceKind::Media || source_kind.is_nested_container())
                    && clip_w > 0
                    && clip_h > 0
                    && width > 0
                    && height > 0
                    && (clip_w != width || clip_h != height || (clip_par - 1.0).abs() > 1e-3)
                {
                    let eff_w = (clip_w as f64) * clip_par;
                    let (fit_x, fit_y) = match fx.scaling_mode {
                        // 1 = Crop (1:1 native pixels, no pre-scaling)
                        Some(1) => (1.0, 1.0),
                        // 3 = Fill (cover)
                        Some(3) => {
                            let f = (width as f64 / eff_w).max(height as f64 / clip_h as f64);
                            (f, f)
                        }
                        // 4 = Stretch (independent X/Y stretch to timeline frame)
                        Some(4) => (width as f64 / eff_w, height as f64 / clip_h as f64),
                        // 0 / 2 / None = Fit (contain)
                        _ => {
                            let f = (width as f64 / eff_w).min(height as f64 / clip_h as f64);
                            (f, f)
                        }
                    };
                    if fit_x.is_finite() && fit_x > 1e-6 && fit_y.is_finite() && fit_y > 1e-6 {
                        let base_y_before = fx.motion.scale_y.unwrap_or(fx.motion.scale);
                        fx.motion.scale *= fit_x;
                        if let Some(sy) = fx.motion.scale_y.as_mut() {
                            *sy *= fit_y;
                        } else if (fit_x - fit_y).abs() > 1e-4 {
                            fx.motion.scale_y = Some(base_y_before * fit_y);
                        }
                        for kf in &mut fx.motion.scale_keyframes {
                            kf.value *= fit_x;
                        }
                        if !fx.motion.scale_y_keyframes.is_empty() {
                            for kf in &mut fx.motion.scale_y_keyframes {
                                kf.value *= fit_y;
                            }
                        } else if !fx.motion.scale_keyframes.is_empty()
                            && (fit_x - fit_y).abs() > 1e-4
                        {
                            fx.motion.scale_y_keyframes = fx
                                .motion
                                .scale_keyframes
                                .iter()
                                .map(|kf| ScalarKeyframe {
                                    time_sec: kf.time_sec,
                                    value: (kf.value / fit_x) * fit_y,
                                    interpolation: kf.interpolation,
                                })
                                .collect();
                        }
                    }
                }

                let label_preset_index = clip_color_by_id
                    .get(&clip_db_id)
                    .and_then(|&c| resolve_color_to_premiere_label(c));
                let label_name =
                    label_preset_index.map(|idx| format!("BE.Prefs.LabelColors.{idx}"));
                let clip_markers = clip_markers_by_id
                    .get(&clip_db_id)
                    .cloned()
                    .unwrap_or_default();

                let mut clip_effects = fx.edit_ofx_effects;
                let mut lumetri_effects = Vec::new();
                if kind == TrackKind::Video
                    && let Some(vt) = cnode.children().find(|n| n.has_tag_name("pLmVerTable"))
                {
                    let active_id = vt
                        .descendants()
                        .find(|n| n.has_tag_name("pActive"))
                        .and_then(|n| n.text())
                        .map(|s| s.trim().to_string());
                    let versions: Vec<_> = vt
                        .descendants()
                        .filter(|n| n.tag_name().name().ends_with("LmVersion"))
                        .collect();
                    let active_body = active_id
                        .as_deref()
                        .and_then(|aid| {
                            versions
                                .iter()
                                .find(|v| v.attribute("DbId") == Some(aid))
                                .and_then(|v| {
                                    v.children()
                                        .find(|c| c.has_tag_name("Body"))
                                        .and_then(|b| b.text())
                                })
                        })
                        .or_else(|| {
                            vt.descendants()
                                .filter(|n| n.has_tag_name("Body"))
                                .filter_map(|b| b.text())
                                .next()
                        });

                    if let Some(body) = active_body
                        && let Some(top) = decode_drx_body_top(body)
                    {
                        let drx_in_frame = if is_still_clip {
                            in_frame
                        } else {
                            effective_in_frame
                        };
                        lumetri_effects = parse_resolve_grade_nodes_with_context_from_top(
                            &top,
                            drx_in_frame,
                            clip_fps.as_f64(),
                            width,
                            height,
                        );
                        let ofx_and_windows = parse_resolve_ofx_and_windows_from_top(
                            &top,
                            drx_in_frame,
                            clip_fps.as_f64(),
                            width,
                            height,
                        );
                        clip_effects.extend(ofx_and_windows);
                        if has_resolve_stabilization_from_top(&top) {
                            clip_effects.push(EffectInstance {
                                id: "resolve-stab".to_string(),
                                match_name: "resolve.inspector.stabilization".to_string(),
                                display_name: "Stabilization".to_string(),
                                category: EffectCategory::Stabilization,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: false,
                                parameters: Vec::new(),
                                masks: Vec::new(),
                            });
                        }
                    }
                }

                let clip_flags: u32 = child_text(cnode, "Flags")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                let clip_enabled = (clip_flags & 2) == 0;

                let clip_display_name = if let Some(ref td) = title_data {
                    td.text
                        .lines()
                        .next()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or(cname)
                } else {
                    cname
                };

                clips.push(Clip {
                    id: clip_db_id,
                    name: clip_display_name,
                    media_id: resolved_media_id,
                    media_path,
                    media_kind: if kind == TrackKind::Video {
                        if is_still_clip {
                            MediaKind::Image
                        } else {
                            MediaKind::Video
                        }
                    } else {
                        MediaKind::Audio
                    },
                    source_kind,
                    solid_color: None,
                    active_angle,
                    start_frame: start,
                    end_frame: end,
                    start_ticks: clip_start_ticks,
                    end_ticks: clip_end_ticks,
                    source_in_frame: effective_in_frame,
                    source_out_frame: effective_out_frame,
                    source_in_ticks: effective_in_ticks,
                    source_out_ticks: effective_out_ticks,
                    source_fps: clip_fps,
                    source_width: clip_w,
                    source_height: clip_h,
                    speed_percent,
                    reversed,
                    speed_keyframes,
                    retime_interpolation: fx.retime_interpolation,
                    maintain_audio_pitch: None,
                    enabled: clip_enabled,
                    audio_channel,
                    audio_source_channels,
                    link_group_id,
                    label_name,
                    label_preset_index,
                    motion: fx.motion,
                    opacity: fx.opacity,
                    opacity_keyframes: if kind == TrackKind::Video {
                        fx.opacity_keyframes
                    } else {
                        Vec::new()
                    },
                    blend_mode: fx.blend_mode,
                    volume_db: if kind == TrackKind::Audio {
                        fx.volume_db
                    } else {
                        0.0
                    },
                    volume_keyframes: if kind == TrackKind::Audio {
                        fx.volume_keyframes
                    } else {
                        Vec::new()
                    },
                    pan: if kind == TrackKind::Audio {
                        fx.pan
                    } else {
                        0.0
                    },
                    pan_keyframes: if kind == TrackKind::Audio {
                        fx.pan_keyframes
                    } else {
                        Vec::new()
                    },
                    pitch_semitones: if kind == TrackKind::Audio {
                        fx.pitch_semitones
                    } else {
                        0.0
                    },
                    fade_in_frames: if kind == TrackKind::Audio {
                        fx.audio_fade_in_frames
                    } else {
                        fx.video_fade_in_frames
                    },
                    fade_out_frames: if kind == TrackKind::Audio {
                        fx.audio_fade_out_frames
                    } else {
                        fx.video_fade_out_frames
                    },
                    fade_in_curve: if kind == TrackKind::Audio {
                        fx.audio_fade_in_curve
                    } else {
                        None
                    },
                    fade_out_curve: if kind == TrackKind::Audio {
                        fx.audio_fade_out_curve
                    } else {
                        None
                    },
                    lumetri_effects,
                    effects: clip_effects,
                    markers: clip_markers,
                    title_data,
                });
            }
        }

        let audio_channels = if kind == TrackKind::Audio {
            match child_text(track_el, "SubType").and_then(|s| s.trim().parse::<u32>().ok()) {
                Some(1) => 1,
                Some(0) => 2,
                Some(4) => 6,
                Some(s) if s > 256 => (s - 256).min(32),
                _ => 2,
            }
        } else {
            0
        };

        tracks.push(Track {
            index: idx + 1,
            kind,
            name,
            enabled: !disabled,
            locked,
            muted: disabled,
            solo: false,
            audio_channels,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips,
            transitions,
            markers: Vec::new(),
        });
    }
    tracks
}

/// Parse Resolve 21.2 `<SubtitleTrackVec>` tracks, including individual `<Sm2TiGenerator PrettyType="Subtitle">`
/// cues and optional `<FusionCompHolderItems>` track-level Fusion `Text+` styling.
pub(super) fn parse_resolve_subtitle_tracks(root: Node<'_, '_>, start_tc_frame: i64) -> Vec<SubtitleTrack> {
    let Some(vec_el) = root.children().find(|n| n.has_tag_name("SubtitleTrackVec")) else {
        return Vec::new();
    };
    let mut tracks = Vec::new();
    for (idx, elem) in vec_el
        .children()
        .filter(|n| n.has_tag_name("Element"))
        .enumerate()
    {
        let Some(track_el) = elem.children().find(|n| n.has_tag_name("Sm2TiTrack")) else {
            continue;
        };
        let flags: u32 = child_text(track_el, "Flags")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let locked = (flags & 1) != 0;
        let disabled = (flags & 2) != 0;
        let name = child_text(track_el, "UserDefinedName")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("ST{}", idx + 1));

        // Optional track-level Fusion Text+ style inside `<FusionCompHolderItems>`
        let mut style = TextStyle::default();
        if let Some(holder) = track_el
            .children()
            .find(|n| n.has_tag_name("FusionCompHolderItems"))
            && let Some(comp_ba) = holder
                .descendants()
                .find(|n| n.has_tag_name("CompositionBA"))
                .and_then(|n| n.text())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && let Some(decoded) = decode_fusion_text_plus_composition(comp_ba)
        {
            style = decoded.style;
        }

        let mut cues = Vec::new();
        if let Some(items_el) = track_el.children().find(|n| n.has_tag_name("Items")) {
            for item_el in items_el.children().filter(|n| n.has_tag_name("Element")) {
                let Some(gnode) = item_el
                    .children()
                    .find(|n| n.has_tag_name("Sm2TiGenerator"))
                else {
                    continue;
                };
                let raw_start = child_text(gnode, "Start")
                    .and_then(|s| parse_resolve_in_frames_f64(&s))
                    .map(|v| v.round() as i64)
                    .unwrap_or(0);
                let dur = child_text(gnode, "Duration")
                    .and_then(|s| parse_resolve_in_frames_f64(&s))
                    .map(|v| v.round() as i64)
                    .unwrap_or(0);
                if dur <= 0 {
                    continue;
                }
                let start = raw_start.saturating_sub(start_tc_frame).max(0);
                let g_flags: u32 = child_text(gnode, "Flags")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                let name_text = child_text(gnode, "Name")
                    .map(|s| s.replace("\r\n", "\n").replace('\r', "\n"))
                    .unwrap_or_default();
                let text = if !name_text.trim().is_empty() {
                    name_text.trim().to_string()
                } else {
                    child_text(gnode, "FieldsBlob")
                        .as_deref()
                        .and_then(decode_subtitle_fields_text)
                        .unwrap_or_default()
                };
                if text.is_empty() {
                    continue;
                }
                cues.push(SubtitleCue {
                    id: gnode
                        .attribute("DbId")
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("sub-{}-{}", idx + 1, cues.len() + 1)),
                    start_frame: start,
                    end_frame: start.saturating_add(dur),
                    text,
                    enabled: (g_flags & 2) == 0,
                    style_override: None,
                });
            }
        }
        cues.sort_by_key(|c| c.start_frame);
        tracks.push(SubtitleTrack {
            index: idx + 1,
            name,
            language: None,
            enabled: !disabled,
            locked,
            style,
            cues,
        });
    }
    tracks
}

