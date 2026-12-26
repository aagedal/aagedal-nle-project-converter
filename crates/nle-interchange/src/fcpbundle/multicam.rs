use super::audio::extract_bundle_clip_audio_level;
use super::bplist::PlistValue;
use super::effects::extract_bundle_effects;
use super::graph::{BundleAsset, BundleContainerDef, EventGraph};
use super::retiming::{
    apply_bundle_spatial_conform, extract_bundle_fades, extract_bundle_retiming,
    extract_bundle_spatial_conform_mode, offset_bundle_speed_keyframes,
    resolve_bundle_source_frames,
};
use super::timeline::{BundleTrackBuilder, extract_bundle_markers, walk_bundle_anchored_items};
use crate::fcpxml::time::FcpTime;
use nle_core::{
    BlendMode, Clip, ClipSourceKind, Marker, MarkerScope, MediaKind, MotionTransform, Sequence,
};
use std::collections::HashMap;

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_bundle_multicam_clip(
    graph: &EventGraph,
    owner_pk: i64,
    mc_comp_pk: i64,
    owner_pl: &PlistValue,
    timeline_offset: FcpTime,
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
    lane: i32,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    tb: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    let mc_pl = graph
        .nodes
        .get(&mc_comp_pk)
        .and_then(|n| n.plist.as_ref())
        .unwrap_or(owner_pl);

    let clip_name = owner_pl
        .get("displayName")
        .or_else(|| mc_pl.get("displayName"))
        .and_then(PlistValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Multicam Clip")
        .to_string();

    let mut mc_ref_id: Option<String> = None;
    for &ref_pk in &graph.named_child_items(mc_comp_pk, "media") {
        if let Some(ref_node) = graph.nodes.get(&ref_pk)
            && let Some(mid) = ref_node
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                .and_then(PlistValue::as_str)
        {
            mc_ref_id = Some(mid.to_string());
            break;
        }
    }
    if mc_ref_id.is_none() {
        mc_ref_id = mc_pl
            .get("multicamMediaID")
            .or_else(|| mc_pl.get("mediaIdentifier"))
            .or_else(|| owner_pl.get("multicamMediaID"))
            .or_else(|| owner_pl.get("mediaIdentifier"))
            .and_then(PlistValue::as_str)
            .map(|s| s.to_string());
    }

    let raw_angle = extract_active_angle_hint(graph, mc_comp_pk, mc_pl)
        .or_else(|| extract_active_angle_hint(graph, owner_pk, owner_pl));
    let raw_audio_angles = extract_active_audio_angles(mc_pl)
        .or_else(|| extract_active_audio_angles(owner_pl));
    let def = mc_ref_id.as_deref().and_then(|id| containers_by_id.get(id));
    let (target_seq_id, active_angle, resolved_audio_angles, mc_w, mc_h, mc_fps, mc_tc_base, has_audio) =
        if let Some(d) = def {
            let seq = d.sequence();
            let v_angle = d.resolve_angle_name(raw_angle.as_deref());
            let a_angles: Vec<Option<String>> = match &raw_audio_angles {
                Some(list) => list
                    .iter()
                    .map(|aid| d.resolve_angle_name(Some(aid.as_str())))
                    .collect(),
                None => vec![v_angle.clone()],
            };
            (
                seq.id.clone(),
                v_angle,
                a_angles,
                seq.width,
                seq.height,
                seq.frame_rate,
                FcpTime::from_frames(seq.start_tc_frame, seq.frame_rate),
                seq.audio_tracks.iter().any(|t| !t.clips.is_empty()),
            )
        } else {
            let v_angle = raw_angle.clone().or_else(|| Some("Camera 1".to_string()));
            let a_angles: Vec<Option<String>> = match &raw_audio_angles {
                Some(list) => list.iter().cloned().map(Some).collect(),
                None => vec![v_angle.clone()],
            };
            (
                mc_ref_id.unwrap_or_default(),
                v_angle,
                a_angles,
                tb.seq_width,
                tb.seq_height,
                tb.seq_fps,
                FcpTime::ZERO,
                true,
            )
        };

    let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
    let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
        .to_frames(tb.seq_fps)
        .max(start_frame.saturating_add(1));

    let mut stacks = graph.named_child_items(owner_pk, "videoEffects");
    stacks.extend(collect_angle_video_effect_stacks(
        graph,
        owner_pk,
        raw_angle.as_deref(),
    ));
    if mc_comp_pk != owner_pk {
        stacks.extend(collect_angle_video_effect_stacks(
            graph,
            mc_comp_pk,
            raw_angle.as_deref(),
        ));
    }
    stacks.extend(graph.named_child_items(owner_pk, "audioEffects"));
    stacks.extend(graph.named_child_items(mc_comp_pk, "effectStack"));
    let (mut motion, opacity, blend_mode, volume_db, effects, lumetri_effects) =
        extract_bundle_effects(
            graph,
            &stacks,
            tb.seq_width,
            tb.seq_height,
            clipped_start.as_seconds(),
            next_id,
        );
    let (fade_in_frames, fade_out_frames) = extract_bundle_fades(owner_pl, tb.seq_fps);

    let clip_enabled = !owner_pl
        .get("disabled")
        .and_then(PlistValue::as_bool)
        .unwrap_or(false);
    let retiming = extract_bundle_retiming(graph, owner_pk, owner_pl, clipped_start, clipped_dur);
    let (src_in_frame, src_out_frame) =
        resolve_bundle_source_frames(clipped_start, clipped_dur, mc_tc_base, mc_fps, &retiming);
    let rel_speed_kfs = offset_bundle_speed_keyframes(&retiming.speed_keyframes, mc_tc_base);
    let conform_mode = extract_bundle_spatial_conform_mode(owner_pl);
    apply_bundle_spatial_conform(
        &mut motion,
        conform_mode,
        mc_w,
        mc_h,
        tb.seq_width,
        tb.seq_height,
    );
    let mut clip_markers = Vec::new();
    extract_bundle_markers(
        graph,
        owner_pk,
        clipped_start,
        FcpTime::ZERO,
        mc_fps,
        MarkerScope::Clip,
        &mut clip_markers,
    );

    let src_enable = mc_pl
        .get("srcEnable")
        .or_else(|| owner_pl.get("srcEnable"))
        .and_then(PlistValue::as_str)
        .unwrap_or("all");
    let emit_video = src_enable != "audio";
    let emit_audio = src_enable != "video" && has_audio && !resolved_audio_angles.is_empty();

    let link_group_id = if emit_video && emit_audio {
        let lg = format!("fcpb-link-{}", *next_id);
        *next_id += 1;
        Some(lg)
    } else {
        None
    };

    if emit_video {
        let cid = format!("fcpb-clip-{}", *next_id);
        *next_id += 1;
        tb.place_video_clip(
            lane.max(0) as usize,
            Clip {
                id: cid,
                name: clip_name.clone(),
                media_id: target_seq_id.clone(),
                media_path: String::new(),
                media_kind: MediaKind::Video,
                source_kind: ClipSourceKind::MulticamClip,
                active_angle: active_angle.clone(),
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: mc_fps,
                source_width: mc_w,
                source_height: mc_h,
                speed_percent: retiming.speed_percent,
                reversed: retiming.reversed,
                speed_keyframes: rel_speed_kfs.clone(),
                retime_interpolation: retiming.retime_interpolation,
                maintain_audio_pitch: retiming.maintain_audio_pitch,
                enabled: clip_enabled,
                audio_channel: 0,
                audio_source_channels: Vec::new(),
                link_group_id: link_group_id.clone(),
                label_name: None,
                label_preset_index: None,
                motion,
                opacity,
                blend_mode,
                fade_in_frames,
                fade_out_frames,
                lumetri_effects,
                effects: effects.clone(),
                markers: clip_markers.clone(),
                ..Default::default()
            },
        );
    }

    if emit_audio {
        let (a_vol_db, a_vol_kfs, a_fi, a_fo) = extract_bundle_clip_audio_level(
            graph,
            owner_pk,
            clipped_start.as_seconds(),
            tb.seq_fps,
            volume_db,
            fade_in_frames,
            fade_out_frames,
        );
        let pref_a = if lane < 0 {
            (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
        } else {
            0
        };
        let mut a_fx_opt = if emit_video { None } else { Some(effects) };
        let mut a_markers_opt = if emit_video { None } else { Some(clip_markers) };
        for (a_idx, a_angle) in resolved_audio_angles.into_iter().enumerate() {
            let cid = format!("fcpb-clip-{}", *next_id);
            *next_id += 1;
            tb.place_audio_clip(
                pref_a + a_idx,
                Clip {
                    id: cid,
                    name: clip_name.clone(),
                    media_id: target_seq_id.clone(),
                    media_path: String::new(),
                    media_kind: MediaKind::Audio,
                    source_kind: ClipSourceKind::MulticamClip,
                    active_angle: a_angle,
                    start_frame,
                    end_frame,
                    source_in_frame: src_in_frame,
                    source_out_frame: src_out_frame,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: mc_fps,
                    source_width: mc_w,
                    source_height: mc_h,
                    speed_percent: retiming.speed_percent,
                    reversed: retiming.reversed,
                    speed_keyframes: rel_speed_kfs.clone(),
                    retime_interpolation: retiming.retime_interpolation,
                    maintain_audio_pitch: retiming.maintain_audio_pitch,
                    enabled: clip_enabled,
                    audio_channel: 1,
                    audio_source_channels: Vec::new(),
                    link_group_id: link_group_id.clone(),
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    volume_db: a_vol_db,
                    volume_keyframes: a_vol_kfs.clone(),
                    fade_in_frames: a_fi,
                    fade_out_frames: a_fo,
                    fade_in_curve: None,
                    fade_out_curve: None,
                    lumetri_effects: Vec::new(),
                    effects: a_fx_opt.take().unwrap_or_default(),
                    markers: a_markers_opt.take().unwrap_or_default(),
                    ..Default::default()
                },
                2,
                None,
            );
        }
    }

    walk_bundle_anchored_items(
        graph,
        owner_pk,
        timeline_offset,
        clipped_start,
        assets_by_id,
        containers_by_id,
        tb,
        markers,
        inline_compounds,
        next_id,
    );
}

/// Traverse real FCP 11 `FFAnchoredAngle`'s `videoEffectsDict -> FFObjectDict -> value ->
/// FFObjectDictKeyValue { key = angleID } -> value -> FFEffectStack` and return the
/// `FFEffectStack` PKs matching `active_video_angle_id` (falling back to all stacks if None).
pub(super) fn collect_angle_video_effect_stacks(
    graph: &EventGraph,
    pk: i64,
    active_video_angle_id: Option<&str>,
) -> Vec<i64> {
    let mut matched = Vec::new();
    let mut fallback = Vec::new();
    for dict_pk in graph.named_child_items(pk, "videoEffectsDict") {
        for kv_pk in graph.named_child_items(dict_pk, "value") {
            let Some(kv_node) = graph.nodes.get(&kv_pk) else {
                continue;
            };
            let key = kv_node
                .plist
                .as_ref()
                .and_then(|p| p.get("key"))
                .and_then(PlistValue::as_str)
                .unwrap_or("");
            let stacks = graph.named_child_items(kv_pk, "value");
            if let Some(wanted) = active_video_angle_id {
                if key == wanted {
                    matched.extend(stacks);
                } else if fallback.is_empty() {
                    fallback.extend(stacks);
                }
            } else {
                matched.extend(stacks);
            }
        }
    }
    if !matched.is_empty() {
        matched
    } else {
        fallback
    }
}

pub(super) fn extract_active_audio_angles(pl: &PlistValue) -> Option<Vec<String>> {
    let arr = pl.get("audioAngles")?.as_array()?;
    let angles: Vec<String> = arr
        .iter()
        .filter_map(PlistValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    Some(angles)
}

pub(super) fn extract_active_angle_hint(graph: &EventGraph, pk: i64, pl: &PlistValue) -> Option<String> {
    for key in [
        "videoAngle",
        "activeVideoAngle",
        "videoAngleID",
        "activeAngleID",
        "angleID",
        "activeAngleName",
        "activeAudioAngle",
    ] {
        if let Some(s) = pl
            .get(key)
            .and_then(PlistValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
        if let Some(i) = pl.get(key).and_then(PlistValue::as_i64) {
            return Some(i.to_string());
        }
    }
    for rel in ["angleSwitches", "activeVideoAngle", "mcSources"] {
        for cpk in graph.named_child_items(pk, rel) {
            if let Some(cpl) = graph.nodes.get(&cpk).and_then(|n| n.plist.as_ref()) {
                for key in ["angleID", "videoAngleID", "activeAngleID", "angleName"] {
                    if let Some(s) = cpl
                        .get(key)
                        .and_then(PlistValue::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(s.to_string());
                    }
                }
            }
        }
    }
    None
}
