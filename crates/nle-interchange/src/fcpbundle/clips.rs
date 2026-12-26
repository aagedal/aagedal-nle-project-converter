use super::audio::{extract_bundle_audio_components, extract_bundle_clip_audio_level};
use super::bplist::PlistValue;
use super::color::parse_video_props;
use super::effects::extract_bundle_effects;
use super::graph::{
    BundleAsset, BundleContainerDef, EventGraph, GraphNode, parse_fcp_range,
};
use super::multicam::{emit_bundle_multicam_clip, extract_active_angle_hint};
use super::retiming::{
    apply_bundle_spatial_conform, extract_bundle_fades, extract_bundle_retiming,
    extract_bundle_spatial_conform_mode, offset_bundle_speed_keyframes,
    resolve_bundle_source_frames,
};
use super::timeline::{
    BundleTrackBuilder, extract_bundle_markers, walk_bundle_anchored_items,
    walk_bundle_spine_items,
};
use crate::fcpxml::audio::{compose_fcp_volume_curves, map_fcp_src_channels, slice_db_curve};
use crate::fcpxml::time::FcpTime;
use nle_core::{
    BlendMode, Clip, ClipSourceKind, Marker, MarkerScope, MediaKind, MotionTransform, Sequence,
    SequenceKind, TrackKind, eval_speed_curve,
};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_bundle_collection_or_clip(
    graph: &EventGraph,
    pk: i64,
    node: &GraphNode,
    pl: &PlistValue,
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
    let clip_name = pl
        .get("displayName")
        .and_then(PlistValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Clip")
        .to_string();

    let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
    let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
        .to_frames(tb.seq_fps)
        .max(start_frame.saturating_add(1));

    let clip_vp = pl
        .get("videoProps")
        .and_then(parse_video_props)
        .map(|(w, h, f, _)| (w, h, f));
    let (mut vp_w, mut vp_h, mut vp_fps) =
        clip_vp.unwrap_or((tb.seq_width, tb.seq_height, tb.seq_fps));

    let contained = graph.named_child_items(pk, "containedItems");

    // Case A: Collection wrapping an FFAnchoredMulticamComponent
    if let Some(&mc_pk) = contained.iter().find(|&&cpk| {
        graph
            .nodes
            .get(&cpk)
            .is_some_and(|n| n.ztype == "FFAnchoredMulticamComponent")
    }) {
        emit_bundle_multicam_clip(
            graph,
            pk,
            mc_pk,
            pl,
            timeline_offset,
            clipped_start,
            clipped_dur,
            lane,
            assets_by_id,
            containers_by_id,
            tb,
            markers,
            inline_compounds,
            next_id,
        );
        return;
    }

    // Find contained FFAnchoredMediaComponent(s) and their FFAssetRef(s), or direct
    // `media -> FFClipRef` / `FFAssetRef` on `FFAnchoredClip` (real FCP 11 compound clip ref).
    let mut primary_asset_id: Option<String> = None;
    let mut has_video_comp = false;
    let mut has_audio_comp = false;
    let mut extra_effect_stacks: Vec<i64> = Vec::new();
    let mut has_nested_timeline_items = false;

    for &ref_pk in &graph.named_child_items(pk, "media") {
        if let Some(ref_node) = graph.nodes.get(&ref_pk)
            && let Some(mid) = ref_node
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
        {
            primary_asset_id = Some(mid.to_string());
            break;
        }
    }

    for &comp_pk in &contained {
        let Some(comp) = graph.nodes.get(&comp_pk) else {
            continue;
        };
        if matches!(
            comp.ztype.as_str(),
            "FFAnchoredCollection"
                | "FFAnchoredAngle"
                | "FFAnchoredClip"
                | "FFAnchoredGapGeneratorComponent"
                | "FFAnchoredTransition"
                | "FFAnchoredGeneratorComponent"
        ) {
            has_nested_timeline_items = true;
            continue;
        }
        if comp.ztype != "FFAnchoredMediaComponent" {
            continue;
        }
        let src_key = comp
            .plist
            .as_ref()
            .and_then(|p| p.get("providerSourceKey"))
            .and_then(PlistValue::as_str)
            .unwrap_or("");
        if src_key.starts_with('v') {
            has_video_comp = true;
        } else if src_key.starts_with('a') {
            has_audio_comp = true;
        }
        for &ref_pk in &graph.named_child_items(comp_pk, "media") {
            if let Some(ref_node) = graph.nodes.get(&ref_pk)
                && let Some(mid) = ref_node
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                    .and_then(PlistValue::as_str)
                && primary_asset_id.is_none()
            {
                primary_asset_id = Some(mid.to_string());
            }
        }
        if primary_asset_id.is_none()
            && let Some(mid) = comp
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier"))
                        .and_then(PlistValue::as_str)
                {
                    primary_asset_id = Some(mid.to_string());
                }
                // Component-level effectStack (e.g., FFStabilizationEffect lives on v1 component!)
                extra_effect_stacks.extend(graph.named_child_items(comp_pk, "effectStack"));

        // Embedded audio components anchored inside v1
        for &anc_pk in &graph.named_child_items(comp_pk, "anchoredItems") {
            if let Some(anc) = graph.nodes.get(&anc_pk)
                && anc.ztype == "FFAnchoredMediaComponent"
            {
                let ak = anc
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("providerSourceKey"))
                    .and_then(PlistValue::as_str)
                    .unwrap_or("");
                if ak.starts_with('a') {
                    has_audio_comp = true;
                }
            }
        }
    }

    if primary_asset_id.is_none()
        && let Some(mid) = pl
            .get("mediaIdentifier")
                    .or_else(|| pl.get("sequenceIdentifier"))
            .and_then(PlistValue::as_str)
    {
        primary_asset_id = Some(mid.to_string());
    }

    // Case B: Inline Compound Clip or Connected Secondary Storyline
    // (FFAnchoredCollection containing child clips/gaps/transitions directly without an FFAnchoredMediaComponent)
    if !has_video_comp && !has_audio_comp && has_nested_timeline_items {
        let is_inline_compound = pl
            .get("isCompoundClip")
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        if is_inline_compound {
            let comp_seq_id = if !node.zident.is_empty() {
                node.zident.clone()
            } else {
                Uuid::new_v4().to_string()
            };
            let mut inner_tb = BundleTrackBuilder::new(
                vp_w,
                vp_h,
                vp_fps,
                FcpTime::ZERO,
                tb.role_map.clone(),
            );
            let mut inner_markers = Vec::new();
            walk_bundle_spine_items(
                graph,
                pk,
                FcpTime::ZERO,
                0,
                assets_by_id,
                containers_by_id,
                &mut inner_tb,
                &mut inner_markers,
                inline_compounds,
                next_id,
            );
            let (v_tracks, a_tracks, inner_subtitles, inner_buses) = inner_tb.finish();
            let has_inner_audio = a_tracks.iter().any(|t| !t.clips.is_empty());

            let mut stacks = graph.named_child_items(pk, "videoEffects");
            stacks.extend(graph.named_child_items(pk, "audioEffects"));
            let (motion, opacity, blend_mode, volume_db, effects, lumetri_effects) =
                extract_bundle_effects(
                    graph,
                    &stacks,
                    tb.seq_width,
                    tb.seq_height,
                    clipped_start.as_seconds(),
                    next_id,
                );
            let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
            let clip_enabled = !pl
                .get("disabled")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
            let retiming =
                extract_bundle_retiming(graph, pk, pl, clipped_start, clipped_dur);

            // FCP's "Add Freeze Frame" wraps a single media clip in an inline compound clip
            // with `isFreezeFrame = true` and a 0%-speed FFRetimingVideoEffect holding at
            // `freeze_hold_sec` into the inner clip. Unwrap single-clip freeze frames directly
            // into a clean 0%-speed Media clip at the exact composed source frame.
            let is_freeze_wrapper = pl
                .get("isFreezeFrame")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
            let single_inner_video = if is_freeze_wrapper
                && v_tracks.len() == 1
                && v_tracks[0].clips.len() == 1
                && v_tracks[0].clips[0].source_kind == ClipSourceKind::Media
            {
                Some(&v_tracks[0].clips[0])
            } else {
                None
            };
            if let (Some(inner_clip), Some(hold_in_inner_sec)) =
                (single_inner_video, retiming.freeze_hold_sec)
            {
                let inner_src_fps = inner_clip.source_fps;
                let inner_fps_f = inner_src_fps.as_f64().max(1.0);
                let frozen_src_sec = if !inner_clip.speed_keyframes.is_empty() {
                    eval_speed_curve(&inner_clip.speed_keyframes, hold_in_inner_sec)
                } else {
                    let spd = if inner_clip.speed_percent.is_finite() {
                        inner_clip.speed_percent.abs() / 100.0
                    } else {
                        1.0
                    };
                    if inner_clip.reversed {
                        let inner_out_sec = (inner_clip
                            .source_out_frame
                            .max(inner_clip.source_in_frame)
                            .max(0) as f64)
                            / inner_fps_f;
                        (inner_out_sec - hold_in_inner_sec * spd).max(0.0)
                    } else {
                        let inner_start_sec =
                            (inner_clip.source_in_frame.max(0) as f64) / inner_fps_f;
                        (inner_start_sec + hold_in_inner_sec * spd).max(0.0)
                    }
                };
                let hold_frame = (frozen_src_sec * inner_fps_f).round().max(0.0) as i64;
                let cid = format!("fcpb-clip-{}", *next_id);
                *next_id += 1;
                let mut merged_effects = inner_clip.effects.clone();
                merged_effects.extend(effects);
                let mut merged_lumetri = inner_clip.lumetri_effects.clone();
                merged_lumetri.extend(lumetri_effects);
                let mut freeze_motion = if motion.is_identity() {
                    let mut m = inner_clip.motion.clone();
                    if vp_w != tb.seq_width || vp_h != tb.seq_height {
                        apply_bundle_spatial_conform(
                            &mut m,
                            extract_bundle_spatial_conform_mode(pl),
                            vp_w,
                            vp_h,
                            tb.seq_width,
                            tb.seq_height,
                        );
                    }
                    m
                } else {
                    let mut m = motion;
                    apply_bundle_spatial_conform(
                        &mut m,
                        extract_bundle_spatial_conform_mode(pl),
                        inner_clip.source_width,
                        inner_clip.source_height,
                        tb.seq_width,
                        tb.seq_height,
                    );
                    m
                };
                let _ = &mut freeze_motion;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: clip_name,
                        media_id: inner_clip.media_id.clone(),
                        media_path: inner_clip.media_path.clone(),
                        media_kind: inner_clip.media_kind,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame,
                        end_frame,
                        source_in_frame: hold_frame,
                        source_out_frame: hold_frame + 1,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: inner_src_fps,
                        source_width: inner_clip.source_width,
                        source_height: inner_clip.source_height,
                        speed_percent: 0.0,
                        reversed: false,
                        speed_keyframes: Vec::new(),
                        retime_interpolation: retiming.retime_interpolation,
                        maintain_audio_pitch: None,
                        enabled: clip_enabled,
                        audio_channel: 0,
                        audio_source_channels: Vec::new(),
                        link_group_id: None,
                        label_name: None,
                        label_preset_index: None,
                        motion: freeze_motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects: merged_lumetri,
                        effects: merged_effects,
                        markers: Vec::new(),
                        ..Default::default()
                    },
                );
                walk_bundle_anchored_items(
                    graph,
                    pk,
                    timeline_offset,
                    clipped_start,
                    assets_by_id,
                    containers_by_id,
                    tb,
                    markers,
                    inline_compounds,
                    next_id,
                );
                return;
            }

            let mut comp_seq = Sequence {
                id: comp_seq_id.clone(),
                name: clip_name.clone(),
                kind: SequenceKind::CompoundClip,
                width: vp_w,
                height: vp_h,
                frame_rate: vp_fps,
                duration_frames: 0,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: v_tracks,
                audio_tracks: a_tracks,
                subtitle_tracks: inner_subtitles,
                audio_buses: inner_buses,
                markers: inner_markers,
                metadata: BTreeMap::new(),
            };
            comp_seq.duration_frames = comp_seq.computed_duration_frames();
            inline_compounds.push(comp_seq);

            let (src_in_frame, src_out_frame) = resolve_bundle_source_frames(
                clipped_start,
                clipped_dur,
                FcpTime::ZERO,
                vp_fps,
                &retiming,
            );
            let link_group_id = if has_inner_audio {
                let lg = format!("fcpb-link-{}", *next_id);
                *next_id += 1;
                Some(lg)
            } else {
                None
            };
            let cid = format!("fcpb-clip-{}", *next_id);
            *next_id += 1;
            tb.place_video_clip(
                lane.max(0) as usize,
                Clip {
                    id: cid,
                    name: clip_name.clone(),
                    media_id: comp_seq_id.clone(),
                    media_path: String::new(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::CompoundClip,
                    active_angle: None,
                    start_frame,
                    end_frame,
                    source_in_frame: src_in_frame,
                    source_out_frame: src_out_frame,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: vp_fps,
                    source_width: vp_w,
                    source_height: vp_h,
                    speed_percent: retiming.speed_percent,
                    reversed: retiming.reversed,
                    speed_keyframes: retiming.speed_keyframes.clone(),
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
                    effects,
                    markers: Vec::new(),
                    ..Default::default()
                },
            );
            if has_inner_audio {
                let acid = format!("fcpb-clip-{}", *next_id);
                *next_id += 1;
                let pref_a = if lane < 0 {
                    (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
                } else {
                    0
                };
                tb.place_audio_clip(
                    pref_a,
                    Clip {
                        id: acid,
                        name: clip_name,
                        media_id: comp_seq_id,
                        media_path: String::new(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::CompoundClip,
                        active_angle: None,
                        start_frame,
                        end_frame,
                        source_in_frame: src_in_frame,
                        source_out_frame: src_out_frame,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: vp_fps,
                        source_width: vp_w,
                        source_height: vp_h,
                        speed_percent: retiming.speed_percent,
                        reversed: retiming.reversed,
                        speed_keyframes: retiming.speed_keyframes,
                        retime_interpolation: retiming.retime_interpolation,
                        maintain_audio_pitch: retiming.maintain_audio_pitch,
                        enabled: clip_enabled,
                        audio_channel: 1,
                        audio_source_channels: Vec::new(),
                        link_group_id,
                        label_name: None,
                        label_preset_index: None,
                        motion: MotionTransform::default(),
                        opacity: 100.0,
                        blend_mode: BlendMode::Normal,
                        volume_db,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects: Vec::new(),
                        effects: Vec::new(),
                        markers: Vec::new(),
                        ..Default::default()
                    },
                    2,
                    None,
                );
            }
            walk_bundle_anchored_items(
                graph,
                pk,
                timeline_offset,
                clipped_start,
                assets_by_id,
                containers_by_id,
                tb,
                markers,
                inline_compounds,
                next_id,
            );
            return;
        }

        // Secondary storyline: walk child spine items directly onto this lane!
        walk_bundle_spine_items(
            graph,
            pk,
            timeline_offset,
            lane,
            assets_by_id,
            containers_by_id,
            tb,
            markers,
            inline_compounds,
            next_id,
        );
        return;
    }

    // Collect clip-level videoEffects & audioEffects + component effectStacks
    let mut stacks = graph.named_child_items(pk, "videoEffects");
    stacks.extend(graph.named_child_items(pk, "audioEffects"));
    stacks.extend(extra_effect_stacks);

    let (mut motion, opacity, blend_mode, volume_db, effects, lumetri_effects) =
        extract_bundle_effects(
            graph,
            &stacks,
            tb.seq_width,
            tb.seq_height,
            clipped_start.as_seconds(),
            next_id,
        );
    let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);

    let clip_enabled = !pl
        .get("disabled")
        .and_then(PlistValue::as_bool)
        .unwrap_or(false);

    let retiming = extract_bundle_retiming(graph, pk, pl, clipped_start, clipped_dur);

    let mut clip_markers = Vec::new();
    extract_bundle_markers(
        graph,
        pk,
        clipped_start,
        FcpTime::ZERO,
        vp_fps,
        MarkerScope::Clip,
        &mut clip_markers,
    );

    // Case C: Reference to a registered Event-level CompoundClip or MulticamClip
    if let Some(container_def) = primary_asset_id
        .as_deref()
        .and_then(|id| containers_by_id.get(id))
    {
        let target_seq = container_def.sequence();
        let (source_kind, active_angle) = match container_def {
            BundleContainerDef::Compound(_) => (ClipSourceKind::CompoundClip, None),
            BundleContainerDef::Multicam { .. } => {
                let raw_angle = extract_active_angle_hint(graph, pk, pl);
                (
                    ClipSourceKind::MulticamClip,
                    container_def.resolve_angle_name(raw_angle.as_deref()),
                )
            }
        };
        let container_fps = target_seq.frame_rate;
        let tc_base = FcpTime::from_frames(target_seq.start_tc_frame, container_fps);
        let (src_in_frame, src_out_frame) = resolve_bundle_source_frames(
            clipped_start,
            clipped_dur,
            tc_base,
            container_fps,
            &retiming,
        );
        let rel_speed_kfs =
            offset_bundle_speed_keyframes(&retiming.speed_keyframes, tc_base);
        let conform_mode = extract_bundle_spatial_conform_mode(pl);
        apply_bundle_spatial_conform(
            &mut motion,
            conform_mode,
            target_seq.width,
            target_seq.height,
            tb.seq_width,
            tb.seq_height,
        );
        let emit_video = has_video_comp || !target_seq.video_tracks.is_empty();
        let emit_audio =
            has_audio_comp || target_seq.audio_tracks.iter().any(|t| !t.clips.is_empty());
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
                    media_id: target_seq.id.clone(),
                    media_path: String::new(),
                    media_kind: MediaKind::Video,
                    source_kind,
                    active_angle: active_angle.clone(),
                    start_frame,
                    end_frame,
                    source_in_frame: src_in_frame,
                    source_out_frame: src_out_frame,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: container_fps,
                    source_width: target_seq.width,
                    source_height: target_seq.height,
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
                pk,
                clipped_start.as_seconds(),
                tb.seq_fps,
                volume_db,
                fade_in_frames,
                fade_out_frames,
            );
            let cid = format!("fcpb-clip-{}", *next_id);
            *next_id += 1;
            let pref_a = if lane < 0 {
                    (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
                } else {
                    0
                };
            tb.place_audio_clip(
                pref_a,
                Clip {
                    id: cid,
                    name: clip_name,
                    media_id: target_seq.id.clone(),
                    media_path: String::new(),
                    media_kind: MediaKind::Audio,
                    source_kind,
                    active_angle,
                    start_frame,
                    end_frame,
                    source_in_frame: src_in_frame,
                    source_out_frame: src_out_frame,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: container_fps,
                    source_width: target_seq.width,
                    source_height: target_seq.height,
                    speed_percent: retiming.speed_percent,
                    reversed: retiming.reversed,
                    speed_keyframes: rel_speed_kfs,
                    retime_interpolation: retiming.retime_interpolation,
                    maintain_audio_pitch: retiming.maintain_audio_pitch,
                    enabled: clip_enabled,
                    audio_channel: 1,
                    audio_source_channels: Vec::new(),
                    link_group_id,
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    volume_db: a_vol_db,
                    volume_keyframes: a_vol_kfs,
                    fade_in_frames: a_fi,
                    fade_out_frames: a_fo,
                    fade_in_curve: None,
                    fade_out_curve: None,
                    lumetri_effects: Vec::new(),
                    effects: if emit_video { Vec::new() } else { effects },
                    markers: if emit_video { Vec::new() } else { clip_markers },
                    ..Default::default()
                },
                2,
                None,
            );
        }
        walk_bundle_anchored_items(
            graph,
            pk,
            timeline_offset,
            clipped_start,
            assets_by_id,
            containers_by_id,
            tb,
            markers,
            inline_compounds,
            next_id,
        );
        return;
    }

    let asset = primary_asset_id
        .as_deref()
        .and_then(|id| assets_by_id.get(id));

    let (media_id, media_path, media_kind, asset_start, audio_ch) = if let Some(a) = asset {
        if clip_vp.is_none() && a.width > 0 && a.height > 0 {
            vp_w = a.width;
            vp_h = a.height;
            if a.fps.num > 0 && a.fps.den > 0 {
                vp_fps = a.fps;
            }
        } else if clip_vp.is_none() && a.fps.num > 0 && a.fps.den > 0 {
            vp_fps = a.fps;
        }
        (
            a.id.clone(),
            a.path.clone(),
            a.media_kind,
            a.start,
            a.audio_channels.max(1),
        )
    } else {
        (
            primary_asset_id.unwrap_or_default(),
            String::new(),
            if has_video_comp {
                MediaKind::Video
            } else {
                MediaKind::Audio
            },
            FcpTime::ZERO,
            2,
        )
    };

    let has_rate_conform_audio =
        graph
            .named_child_items(pk, "audioEffects")
            .into_iter()
            .any(|st_pk| {
                graph
                    .named_child_items(st_pk, "intrinsicEffects")
                    .into_iter()
                    .any(|fx_pk| {
                        graph
                            .nodes
                            .get(&fx_pk)
                            .is_some_and(|n| n.ztype == "FFRateConformAudioEffect")
                    })
            });
    let conform_scale = if has_rate_conform_audio
        && vp_fps.as_f64() > 0.0
        && tb.seq_fps.as_f64() > 0.0
        && ((vp_fps.as_f64() / tb.seq_fps.as_f64()) - 1.0).abs() > 1e-4
    {
        vp_fps.as_f64() / tb.seq_fps.as_f64()
    } else {
        1.0
    };
    let unconf_clipped_start = if (conform_scale - 1.0).abs() > 1e-4 {
        FcpTime::new(
            ((clipped_start.as_seconds() / conform_scale) * 720_000.0).round() as i128,
            720_000,
        )
    } else {
        clipped_start
    };
    let unconf_clipped_dur = if (conform_scale - 1.0).abs() > 1e-4 {
        FcpTime::new(
            ((clipped_dur.as_seconds() / conform_scale) * 720_000.0).round() as i128,
            720_000,
        )
    } else {
        clipped_dur
    };
    let eff_speed_percent = if (conform_scale - 1.0).abs() > 1e-4
        && retiming.speed_keyframes.is_empty()
        && retiming.source_range_sec.is_none()
        && retiming.freeze_hold_sec.is_none()
    {
        retiming.speed_percent / conform_scale
    } else {
        retiming.speed_percent
    };

    let (src_in_frame, src_out_frame) = resolve_bundle_source_frames(
        unconf_clipped_start,
        unconf_clipped_dur,
        asset_start,
        vp_fps,
        &retiming,
    );
    let rel_speed_kfs =
        offset_bundle_speed_keyframes(&retiming.speed_keyframes, asset_start);
    let conform_mode = extract_bundle_spatial_conform_mode(pl);
    apply_bundle_spatial_conform(
        &mut motion,
        conform_mode,
        vp_w,
        vp_h,
        tb.seq_width,
        tb.seq_height,
    );

    let emit_video = has_video_comp || (!has_audio_comp && media_kind != MediaKind::Audio);
    let emit_audio = has_audio_comp || asset.map(|a| a.has_audio).unwrap_or(false);

    let link_group_id = if emit_video && emit_audio {
        let lg = format!("fcpb-link-{}", *next_id);
        *next_id += 1;
        Some(lg)
    } else {
        None
    };

    let (v_fx, a_fx) = if emit_video && emit_audio {
        let mut vf = Vec::new();
        let mut af = Vec::new();
        for fx in effects {
            if fx.media_kind == TrackKind::Audio {
                af.push(fx);
            } else {
                vf.push(fx);
            }
        }
        (vf, af)
    } else if emit_video {
        (effects, Vec::new())
    } else {
        (Vec::new(), effects)
    };

    if emit_video {
        let cid = format!("fcpb-clip-{}", *next_id);
        *next_id += 1;
        tb.place_video_clip(
            lane.max(0) as usize,
            Clip {
                id: cid,
                name: clip_name.clone(),
                media_id: media_id.clone(),
                media_path: media_path.clone(),
                media_kind,
                source_kind: ClipSourceKind::Media,
                active_angle: None,
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: vp_fps,
                source_width: vp_w,
                source_height: vp_h,
                speed_percent: eff_speed_percent,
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
                effects: v_fx,
                markers: clip_markers.clone(),
                ..Default::default()
            },
        );
    }

    if emit_audio {
        let pref_a = if lane < 0 {
                    (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
                } else {
                    0
                };
        let (env_start, env_dur) = pl
            .get("clippedRangeAudio")
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
            .unwrap_or((clipped_start, clipped_dur));
        let (parent_vol_db, parent_vol_kfs, parent_fi, parent_fo) =
            extract_bundle_clip_audio_level(
                graph,
                pk,
                env_start.as_seconds(),
                tb.seq_fps,
                volume_db,
                fade_in_frames,
                fade_out_frames,
            );
        let clip_base_role = pl
            .get("mixdownRoleGroupUID")
            .or_else(|| pl.get("roleUID"))
            .and_then(PlistValue::as_str)
            .and_then(|uid| tb.resolve_role(uid))
            .unwrap_or_else(|| "dialogue".to_string());
        let stream_channels: &[u32] = asset
            .map(|a| a.audio_stream_channels.as_slice())
            .unwrap_or(&[]);

        let audio_components = extract_bundle_audio_components(
            graph,
            pk,
            pl,
            clipped_start,
            clipped_dur,
            tb.seq_fps,
            tb.seq_width,
            tb.seq_height,
            next_id,
        );
        if !audio_components.is_empty() {
            let comp_count = audio_components.len();
            let mut clip_markers_opt = if emit_video { None } else { Some(clip_markers) };
            for (idx, comp) in audio_components.into_iter().enumerate() {
                let comp_dur = comp.end - comp.start;
                let comp_tl_offset_sec = timeline_offset.as_seconds()
                    + (comp.start.as_seconds() - clipped_start.as_seconds());
                let comp_tl_dur_sec = comp_dur.as_seconds().max(0.0);
                let comp_start_frame = ((comp_tl_offset_sec - tb.tc_start.as_seconds())
                    * tb.seq_fps.as_f64())
                .round()
                .max(0.0) as i64;
                let comp_end_frame = ((comp_tl_offset_sec + comp_tl_dur_sec
                    - tb.tc_start.as_seconds())
                    * tb.seq_fps.as_f64())
                .round()
                .max((comp_start_frame + 1) as f64)
                    as i64;
                let comp_unconf_start = if (conform_scale - 1.0).abs() > 1e-4 {
                    FcpTime::new(
                        ((comp.start.as_seconds() / conform_scale) * 720_000.0).round()
                            as i128,
                        720_000,
                    )
                } else {
                    comp.start
                };
                let comp_unconf_dur = if (conform_scale - 1.0).abs() > 1e-4 {
                    FcpTime::new(
                        ((comp_dur.as_seconds() / conform_scale) * 720_000.0).round()
                            as i128,
                        720_000,
                    )
                } else {
                    comp_dur
                };
                let (comp_src_in, comp_src_out) = resolve_bundle_source_frames(
                    comp_unconf_start,
                    comp_unconf_dur,
                    asset_start,
                    vp_fps,
                    &retiming,
                );
                let (vol_db, vol_kfs, fi, fo) = compose_fcp_volume_curves(
                    parent_vol_db,
                    &parent_vol_kfs,
                    parent_fi,
                    parent_fo,
                    env_start.as_seconds(),
                    env_dur.as_seconds(),
                    comp.volume_db,
                    &comp.volume_keyframes,
                    comp.fade_in_frames,
                    comp.fade_out_frames,
                    comp.start.as_seconds(),
                    comp_tl_dur_sec,
                    tb.seq_fps,
                );
                let comp_role = comp
                    .role_uid
                    .as_deref()
                    .and_then(|uid| tb.resolve_role(uid))
                    .unwrap_or_else(|| {
                        if comp_count > 1 {
                            format!("{clip_base_role}.{clip_base_role}-{}", idx + 1)
                        } else {
                            clip_base_role.clone()
                        }
                    });
                let src_ch_pairs = map_fcp_src_channels(
                    if comp.channel_indices.is_empty() {
                        std::slice::from_ref(&comp.first_channel)
                    } else {
                        &comp.channel_indices
                    },
                    stream_channels,
                );
                let cid = format!("fcpb-clip-{}", *next_id);
                *next_id += 1;
                let mut comp_effects = comp.effects;
                if comp.enabled {
                    for pf in &a_fx {
                        if !comp_effects.iter().any(|e| e.match_name == pf.match_name) {
                            comp_effects.push(pf.clone());
                        }
                    }
                }
                let comp_markers = clip_markers_opt.take().unwrap_or_default();
                tb.place_audio_clip(
                    pref_a + idx,
                    Clip {
                        id: cid,
                        name: clip_name.clone(),
                        media_id: media_id.clone(),
                        media_path: media_path.clone(),
                        media_kind: if emit_video {
                            media_kind
                        } else {
                            MediaKind::Audio
                        },
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: comp_start_frame,
                        end_frame: comp_end_frame,
                        source_in_frame: comp_src_in,
                        source_out_frame: comp_src_out,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: vp_fps,
                        source_width: vp_w,
                        source_height: vp_h,
                        speed_percent: eff_speed_percent,
                        reversed: retiming.reversed,
                        speed_keyframes: rel_speed_kfs.clone(),
                        retime_interpolation: retiming.retime_interpolation,
                        maintain_audio_pitch: retiming.maintain_audio_pitch,
                        enabled: clip_enabled && comp.enabled,
                        audio_channel: comp.first_channel,
                        audio_source_channels: src_ch_pairs,
                        link_group_id: link_group_id.clone(),
                        label_name: None,
                        label_preset_index: None,
                        motion: MotionTransform::default(),
                        opacity: 100.0,
                        blend_mode: BlendMode::Normal,
                        volume_db: vol_db,
                        volume_keyframes: vol_kfs,
                        fade_in_frames: fi,
                        fade_out_frames: fo,
                        fade_in_curve: None,
                        fade_out_curve: None,
                        lumetri_effects: Vec::new(),
                        effects: comp_effects,
                        markers: comp_markers,
                        ..Default::default()
                    },
                    comp.channel_width,
                    Some(comp_role.as_str()),
                );
            }
        } else {
            let a_tl_offset_sec = timeline_offset.as_seconds()
                + (env_start.as_seconds() - clipped_start.as_seconds());
            let a_tl_dur_sec = env_dur.as_seconds().max(0.0);
            let a_start_frame = ((a_tl_offset_sec - tb.tc_start.as_seconds())
                * tb.seq_fps.as_f64())
            .round()
            .max(0.0) as i64;
            let a_end_frame = ((a_tl_offset_sec + a_tl_dur_sec - tb.tc_start.as_seconds())
                * tb.seq_fps.as_f64())
            .round()
            .max((a_start_frame + 1) as f64) as i64;
            let a_unconf_start = if (conform_scale - 1.0).abs() > 1e-4 {
                FcpTime::new(
                    ((env_start.as_seconds() / conform_scale) * 720_000.0).round() as i128,
                    720_000,
                )
            } else {
                env_start
            };
            let a_unconf_dur = if (conform_scale - 1.0).abs() > 1e-4 {
                FcpTime::new(
                    ((env_dur.as_seconds() / conform_scale) * 720_000.0).round() as i128,
                    720_000,
                )
            } else {
                env_dur
            };
            let (a_src_in, a_src_out) = resolve_bundle_source_frames(
                a_unconf_start,
                a_unconf_dur,
                asset_start,
                vp_fps,
                &retiming,
            );
            let (a_vol_db, a_vol_kfs) =
                slice_db_curve(parent_vol_db, &parent_vol_kfs, a_tl_dur_sec);
            let clamped_audio_ch = audio_ch.clamp(1, 64);
            let src_ch_pairs = map_fcp_src_channels(
                &(1..=clamped_audio_ch).collect::<Vec<_>>(),
                stream_channels,
            );
            let cid = format!("fcpb-clip-{}", *next_id);
            *next_id += 1;
            tb.place_audio_clip(
                pref_a,
                Clip {
                    id: cid,
                    name: clip_name,
                    media_id,
                    media_path,
                    media_kind: if emit_video {
                        media_kind
                    } else {
                        MediaKind::Audio
                    },
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: a_start_frame,
                    end_frame: a_end_frame,
                    source_in_frame: a_src_in,
                    source_out_frame: a_src_out,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: vp_fps,
                    source_width: vp_w,
                    source_height: vp_h,
                    speed_percent: eff_speed_percent,
                    reversed: retiming.reversed,
                    speed_keyframes: rel_speed_kfs,
                    retime_interpolation: retiming.retime_interpolation,
                    maintain_audio_pitch: retiming.maintain_audio_pitch,
                    enabled: clip_enabled,
                    audio_channel: 1,
                    audio_source_channels: src_ch_pairs,
                    link_group_id,
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    volume_db: a_vol_db,
                    volume_keyframes: a_vol_kfs,
                    fade_in_frames: parent_fi,
                    fade_out_frames: parent_fo,
                    fade_in_curve: None,
                    fade_out_curve: None,
                    lumetri_effects: Vec::new(),
                    effects: a_fx,
                    markers: if emit_video { Vec::new() } else { clip_markers },
                    ..Default::default()
                },
                clamped_audio_ch,
                Some(clip_base_role.as_str()),
            );
        }
    }

    // Walk connected clips/titles anchored to this clip
    walk_bundle_anchored_items(
        graph,
        pk,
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
