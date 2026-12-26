use super::audio::extract_bundle_transition_effects;
use super::bplist::PlistValue;
use super::clips::parse_bundle_collection_or_clip;
use super::color::parse_video_props;
use super::effects::extract_bundle_effects;
use super::graph::{BundleAsset, BundleContainerDef, EventGraph, parse_fcp_range};
use super::multicam::emit_bundle_multicam_clip;
use super::retiming::extract_bundle_fades;
use super::titles::{
    extract_bundle_caption_text_and_style, extract_bundle_solid_color, extract_bundle_title_data,
};
use crate::fcpxml::audio::FcpAudioTrackPool;
use crate::fcpxml::time::FcpTime;
use nle_core::{
    AudioBus, Clip, ClipSourceKind, Marker, MarkerScope, MarkerType, MediaKind, NleResult,
    Rational, Sequence, SequenceKind, SubtitleCue, SubtitleTrack, TextStyle, Track, TrackKind,
    Transition,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

pub(super) fn read_project_sequence(
    proj_db_path: &Path,
    fallback_name: &str,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    role_map: &HashMap<String, String>,
    inline_compounds: &mut Vec<Sequence>,
) -> NleResult<Option<(Sequence, Option<String>)>> {
    let graph = EventGraph::load(proj_db_path)?;

    // Locate root project FFAnchoredCollection (`isProject == true`)
    let Some(root_col) = graph.nodes.values().find(|n| {
        n.ztype == "FFAnchoredCollection"
            && n.plist
                .as_ref()
                .and_then(|p| p.get("isProject"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
    }) else {
        return Ok(None);
    };

    let root_pl = root_col.plist.as_ref();
    let seq_name = root_pl
        .and_then(|p| p.get("displayName"))
        .and_then(PlistValue::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            graph
                .nodes
                .values()
                .find(|n| n.ztype == "FFAnchoredSequence")
                .and_then(|n| n.plist.as_ref())
                .and_then(|p| p.get("displayName"))
                .and_then(PlistValue::as_str)
        })
        .unwrap_or(fallback_name)
        .to_string();

    let seq_id = graph
        .nodes
        .values()
        .find(|n| n.ztype == "FFAnchoredSequence")
        .map(|n| {
            if !n.zident.is_empty() {
                n.zident.clone()
            } else {
                Uuid::new_v4().to_string()
            }
        })
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let (width, height, seq_fps, color_space) = root_pl
        .and_then(|p| p.get("videoProps"))
        .and_then(parse_video_props)
        .unwrap_or((1920, 1080, Rational::FPS_25, None));

    let tc_start = graph
        .nodes
        .values()
        .find(|n| n.ztype == "FFSequenceInfo")
        .and_then(|n| n.plist.as_ref())
        .and_then(|p| p.get("mediaRange"))
        .and_then(PlistValue::as_str)
        .and_then(parse_fcp_range)
        .map(|(s, _)| s)
        .or_else(|| {
            root_pl
                .and_then(|p| p.get("unclippedStart"))
                .and_then(PlistValue::as_str)
                .and_then(FcpTime::parse)
        })
        .unwrap_or(FcpTime::ZERO);

    let mut builder = BundleTrackBuilder::new(width, height, seq_fps, tc_start, role_map.clone());
    let mut markers = Vec::new();
    let mut next_id = 1usize;

    // Extract sequence-level markers attached to the root collection
    extract_bundle_markers(
        &graph,
        root_col.pk,
        tc_start,
        tc_start,
        seq_fps,
        MarkerScope::Sequence,
        &mut markers,
    );

    // Walk primary spine `containedItems` in `$order`
    walk_bundle_spine_items(
        &graph,
        root_col.pk,
        tc_start,
        0,
        assets_by_id,
        containers_by_id,
        &mut builder,
        &mut markers,
        inline_compounds,
        &mut next_id,
    );

    let mut metadata = BTreeMap::new();
    if let Some(cs) = color_space.as_ref() {
        metadata.insert("color_space".to_string(), cs.clone());
    }
    let is_interlaced = root_pl
        .and_then(|p| p.get("videoProps"))
        .and_then(|vp| vp.get("FFVideoFormat.name"))
        .and_then(PlistValue::as_str)
        .and_then(|n| n.strip_prefix("FFVideoFormat"))
        .is_some_and(|b| {
            let core = b.split('_').next().unwrap_or(b);
            core.contains('i') && !core.contains('p')
        });
    if is_interlaced {
        metadata.insert("interlaced".to_string(), "true".to_string());
    }

    let (video_tracks, audio_tracks, subtitle_tracks, audio_buses) = builder.finish();
    let mut seq = Sequence {
        id: seq_id,
        name: seq_name,
        kind: SequenceKind::Timeline,
        width,
        height,
        frame_rate: seq_fps,
        duration_frames: 0,
        start_tc_frame: tc_start.to_frames(seq_fps).max(0),
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses,
        markers,
        metadata,
    };
    seq.duration_frames = seq.computed_duration_frames();
    Ok(Some((seq, color_space)))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn walk_bundle_spine_items(
    graph: &EventGraph,
    parent_pk: i64,
    start_offset: FcpTime,
    lane: i32,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    builder: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    if builder.walk_steps >= 200_000
        || builder.active_pks.len() >= 64
        || !builder.active_pks.insert(parent_pk)
    {
        return;
    }
    builder.walk_steps += 1;
    let spine_items = graph.named_child_items(parent_pk, "containedItems");
    let mut cursor = start_offset;
    let is_secondary = lane != 0;
    let prev_last_video_slot = builder.last_video_slot;
    builder.last_video_slot = None;

    struct DeferredBundleTransition {
        video_tr: Option<Transition>,
        audio_tr: Option<Transition>,
        is_primary_spine: bool,
    }
    let mut deferred_transitions: Vec<DeferredBundleTransition> = Vec::new();
    let mut pending_head_expand_for_next: Option<FcpTime> = None;

    for (idx, &item_pk) in spine_items.iter().enumerate() {
        let Some(item) = graph.nodes.get(&item_pk) else {
            continue;
        };
        let item_dur = item
            .plist
            .as_ref()
            .and_then(|p| p.get("clippedRange"))
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
            .map(|(_, d)| d)
            .unwrap_or(FcpTime::ZERO);

        if item.ztype == "FFAnchoredTransition" {
            // Transitions sit at `cursor` and do not advance the spine cursor.
            // Determine head fade-in ("start"), tail fade-out ("end"), or cut-centered ("center").
            if item_dur.num > 0 {
                let is_media_clip = |pk: i64| {
                    graph.nodes.get(&pk).is_some_and(|n| {
                        !matches!(
                            n.ztype.as_str(),
                            "FFAnchoredGapGeneratorComponent" | "FFAnchoredTransition"
                        )
                    })
                };
                let has_prev = idx > 0 && is_media_clip(spine_items[idx - 1]);
                let has_next = idx + 1 < spine_items.len() && is_media_clip(spine_items[idx + 1]);
                let dur_frames = item_dur.to_frames(builder.seq_fps).max(1);
                let cut_frame = (cursor - builder.tc_start)
                    .to_frames(builder.seq_fps)
                    .max(0);
                let (tr_start, tr_end, alignment) = match (has_prev, has_next) {
                    (false, true) => (cut_frame, cut_frame.saturating_add(dur_frames), "start"),
                    (true, false) => (cut_frame.saturating_sub(dur_frames).max(0), cut_frame, "end"),
                    _ => {
                        let s = cut_frame
                            .saturating_sub(dur_frames.saturating_add(1) / 2)
                            .max(0);
                        (s, s.saturating_add(dur_frames), "center")
                    }
                };
                // In FCP CoreData, a head overlap transition (`has_prev == false && has_next == true`
                // with `transitionOverlapType == 1`) trims the following clip's `clippedRange` by
                // `ceil(dur_frames / 2)` frames relative to its exported FCPXML head.
                let overlap_type = item
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("transitionOverlapType"))
                    .and_then(PlistValue::as_i64)
                    .unwrap_or(0);
                if !has_prev && has_next && overlap_type == 1 {
                    let half_frames = dur_frames.saturating_add(1) / 2;
                    pending_head_expand_for_next =
                        Some(FcpTime::from_frames(half_frames, builder.seq_fps));
                }

                let fallback_name = item
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("displayName"))
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Cross Dissolve")
                    .to_string();
                let (video_fx, audio_fx) = extract_bundle_transition_effects(graph, item_pk);

                let video_tr = if let Some((v_name, v_uid)) = video_fx {
                    let name = if v_name.is_empty() {
                        fallback_name.clone()
                    } else {
                        v_name
                    };
                    let effect_id = if v_uid.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} ({v_uid})")
                    };
                    Some(Transition {
                        name,
                        effect_id,
                        start_frame: tr_start,
                        end_frame: tr_end.max(tr_start.saturating_add(1)),
                        alignment: alignment.to_string(),
                        ..Default::default()
                    })
                } else if audio_fx.is_none() {
                    Some(Transition {
                        name: fallback_name.clone(),
                        effect_id: fallback_name,
                        start_frame: tr_start,
                        end_frame: tr_end.max(tr_start.saturating_add(1)),
                        alignment: alignment.to_string(),
                        ..Default::default()
                    })
                } else {
                    None
                };

                let audio_tr = audio_fx.map(|(a_name, a_uid)| {
                    let name = if a_name.is_empty() {
                        "Audio Crossfade".to_string()
                    } else {
                        a_name
                    };
                    let effect_id = if a_uid.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} ({a_uid})")
                    };
                    Transition {
                        name,
                        effect_id,
                        start_frame: tr_start,
                        end_frame: tr_end.max(tr_start.saturating_add(1)),
                        alignment: alignment.to_string(),
                        ..Default::default()
                    }
                });

                deferred_transitions.push(DeferredBundleTransition {
                    video_tr,
                    audio_tr,
                    is_primary_spine: !is_secondary,
                });
            }
            continue;
        }

        let head_expand = pending_head_expand_for_next.take();
        let actual_expand = if let Some(exp) = head_expand {
            // Clamp head expansion to available pre-roll before `clippedRange.start`
            let avail = item
                .plist
                .as_ref()
                .and_then(|p| {
                    let (cs, _) = p
                        .get("clippedRange")
                        .and_then(PlistValue::as_str)
                        .and_then(parse_fcp_range)?;
                    let us = p
                        .get("unclippedStart")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)?;
                    let diff = cs - us;
                    (diff.as_seconds() > 1e-4).then_some(diff)
                })
                .unwrap_or(FcpTime::ZERO);
            if avail.as_seconds() > 1e-4 {
                if avail.as_seconds() < exp.as_seconds() {
                    avail
                } else {
                    exp
                }
            } else {
                FcpTime::ZERO
            }
        } else {
            FcpTime::ZERO
        };
        if actual_expand.as_seconds() > 1e-4 {
            builder.pending_head_expand = Some(actual_expand);
        }

        parse_bundle_item(
            graph,
            item_pk,
            cursor,
            lane,
            assets_by_id,
            containers_by_id,
            builder,
            markers,
            inline_compounds,
            next_id,
        );
        builder.pending_head_expand = None;
        if item_dur.num > 0 {
            cursor = cursor + item_dur + actual_expand;
        }
    }

    let spine_video_slot = builder.last_video_slot;
    builder.last_video_slot = prev_last_video_slot.or(spine_video_slot);

    for dt in deferred_transitions {
        if let Some(vtr) = dt.video_tr {
            let v_idx = if is_secondary {
                spine_video_slot.unwrap_or_else(|| lane.max(0) as usize)
            } else {
                (lane.max(0) as usize).min(256)
            };
            if !is_secondary || lane >= 0 || spine_video_slot.is_some() {
                builder.add_video_transition(v_idx, vtr);
            } else if dt.audio_tr.is_none() {
                let a_idx = (lane.unsigned_abs().saturating_sub(1)).min(256) as usize;
                builder.add_audio_transition(a_idx, vtr);
            }
        }
        if let Some(atr) = dt.audio_tr {
            // Only emit Audio Crossfade on audio-only transitions or on primary spine cuts where
            // adjacent audio clips actually meet/overlap at the cut without an explicit fade handle.
            let should_emit = if dt.is_primary_spine {
                // Verify via audio_pool clips whether audio clips actually crossfade at this cut
                builder.audio_crossfade_applies(&atr)
            } else {
                spine_video_slot.is_none()
            };
            if should_emit {
                let a_idx = if lane < 0 {
                    (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
                } else {
                    0
                };
                builder.add_audio_transition(a_idx, atr);
            }
        }
    }
    builder.active_pks.remove(&parent_pk);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_bundle_item(
    graph: &EventGraph,
    pk: i64,
    timeline_offset: FcpTime,
    lane: i32,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    tb: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    let Some(node) = graph.nodes.get(&pk) else {
        return;
    };
    let Some(pl) = &node.plist else {
        return;
    };

    let (mut clipped_start, mut clipped_dur) = pl
        .get("clippedRange")
        .and_then(PlistValue::as_str)
        .and_then(parse_fcp_range)
        .unwrap_or((FcpTime::ZERO, FcpTime::ZERO));
    if let Some(exp) = tb.pending_head_expand.take()
        && exp.as_seconds() > 1e-4
    {
        clipped_start = clipped_start - exp;
        clipped_dur = clipped_dur + exp;
    }

    match node.ztype.as_str() {
        "FFAnchoredGapGeneratorComponent" => {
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
        "FFAnchoredCaption" => {
            let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
            let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
                .to_frames(tb.seq_fps)
                .max(start_frame.saturating_add(1));
            let fallback_text = pl
                .get("displayName")
                .and_then(PlistValue::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let role_key = pl
                .get("roleUID")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("default")
                .to_string();
            let (text, style) = extract_bundle_caption_text_and_style(graph, pk, &fallback_text);
            let cid = format!("fcpb-cap-{}", *next_id);
            *next_id += 1;
            let enabled = !pl
                .get("disabled")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
            tb.add_subtitle_cue(
                &role_key,
                SubtitleCue {
                    id: cid,
                    start_frame,
                    end_frame,
                    text,
                    enabled,
                    style_override: None,
                },
                style,
            );
        }
        "FFAnchoredGeneratorComponent" => {
            let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
            let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
                .to_frames(tb.seq_fps)
                .max(start_frame.saturating_add(1));
            let dur_frames = end_frame.saturating_sub(start_frame).max(1);
            let display_name = pl
                .get("displayName")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Generator / Title")
                .to_string();
            let clip_enabled = !pl
                .get("disabled")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);

            let stacks = graph.named_child_items(pk, "effectStack");
            let mut is_adjustment_clip = false;
            let mut is_solid_color = false;
            let mut solid_motion_pk: Option<i64> = None;
            let mut title_motion_pk: Option<(i64, String)> = None;
            for &spk in &stacks {
                for cpk in graph.named_child_items(spk, "customEffect") {
                    let Some(cnode) = graph.nodes.get(&cpk) else {
                        continue;
                    };
                    let cpl = cnode.plist.as_ref();
                    let eff_id = cpl
                        .and_then(|p| p.get("effectID"))
                        .and_then(PlistValue::as_str)
                        .unwrap_or("");
                    let eff_type = cpl
                        .and_then(|p| p.get("effectType"))
                        .and_then(PlistValue::as_str)
                        .unwrap_or("");
                    if cnode.ztype == "FFAdjustmentEffect"
                        || eff_id == "FFAdjustmentEffect"
                        || eff_id.to_ascii_lowercase().contains("adjustment")
                    {
                        is_adjustment_clip = true;
                    } else if eff_id.contains("Solids.localized")
                        || eff_id.contains("Generators.localized/Solids")
                    {
                        is_solid_color = true;
                        if solid_motion_pk.is_none() {
                            solid_motion_pk = Some(cpk);
                        }
                    } else if cnode.ztype == "FFMotionEffect"
                        && (eff_type == "effect.video.title"
                            || eff_id.contains("Titles.localized"))
                    {
                        let tpl = cpl
                            .and_then(|p| p.get("displayName"))
                            .and_then(PlistValue::as_str)
                            .unwrap_or("Title")
                            .to_string();
                        title_motion_pk = Some((cpk, tpl));
                    }
                }
            }

            if is_adjustment_clip {
                let (motion, opacity, blend_mode, _vol, effects, lumetri_effects) =
                    extract_bundle_effects(
                        graph,
                        &stacks,
                        tb.seq_width,
                        tb.seq_height,
                        clipped_start.as_seconds(),
                        next_id,
                    );
                let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
                let mut clip_markers = Vec::new();
                extract_bundle_markers(
                    graph,
                    pk,
                    clipped_start,
                    tb.tc_start,
                    tb.seq_fps,
                    MarkerScope::Clip,
                    &mut clip_markers,
                );
                let cid = format!("fcpb-adj-{}", *next_id);
                *next_id += 1;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: display_name,
                        media_id: String::new(),
                        media_path: String::new(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::AdjustmentLayer,
                        start_frame,
                        end_frame,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        speed_percent: 100.0,
                        enabled: clip_enabled,
                        motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects,
                        effects,
                        markers: clip_markers,
                        ..Default::default()
                    },
                );
            } else if let Some((motion_pk, tpl_name)) = title_motion_pk {
                let title_data = extract_bundle_title_data(
                    graph,
                    motion_pk,
                    &display_name,
                    &tpl_name,
                );
                let (motion, opacity, blend_mode, _vol, effects, lumetri_effects) =
                    extract_bundle_effects(
                        graph,
                        &stacks,
                        tb.seq_width,
                        tb.seq_height,
                        clipped_start.as_seconds(),
                        next_id,
                    );
                let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
                let mut clip_markers = Vec::new();
                extract_bundle_markers(
                    graph,
                    pk,
                    clipped_start,
                    tb.tc_start,
                    tb.seq_fps,
                    MarkerScope::Clip,
                    &mut clip_markers,
                );
                let clip_name = title_data
                    .text
                    .lines()
                    .next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&display_name)
                    .to_string();
                let cid = format!("fcpb-title-{}", *next_id);
                *next_id += 1;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: clip_name,
                        media_id: String::new(),
                        media_path: String::new(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Title,
                        title_data: Some(title_data),
                        start_frame,
                        end_frame,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        speed_percent: 100.0,
                        enabled: clip_enabled,
                        motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects,
                        effects,
                        markers: clip_markers,
                        ..Default::default()
                    },
                );
            } else if is_solid_color {
                let (motion, opacity, blend_mode, _vol, effects, lumetri_effects) =
                    extract_bundle_effects(
                        graph,
                        &stacks,
                        tb.seq_width,
                        tb.seq_height,
                        clipped_start.as_seconds(),
                        next_id,
                    );
                let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
                let mut clip_markers = Vec::new();
                extract_bundle_markers(
                    graph,
                    pk,
                    clipped_start,
                    tb.tc_start,
                    tb.seq_fps,
                    MarkerScope::Clip,
                    &mut clip_markers,
                );
                let solid_color = solid_motion_pk
                    .map(|mpk| extract_bundle_solid_color(graph, mpk))
                    .unwrap_or_default();
                let cid = format!("fcpb-solid-{}", *next_id);
                *next_id += 1;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: display_name,
                        media_id: String::new(),
                        media_path: String::new(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(solid_color),
                        start_frame,
                        end_frame,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        speed_percent: 100.0,
                        enabled: clip_enabled,
                        motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects,
                        effects,
                        markers: clip_markers,
                        ..Default::default()
                    },
                );
            } else {
                markers.push(Marker {
                    frame: start_frame,
                    duration_frames: dur_frames,
                    name: format!("Generator: {display_name}"),
                    comment: format!("Final Cut Pro Generator: {display_name}"),
                    color: "Cyan".to_string(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                });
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
        }
        "FFAnchoredMulticamComponent" | "FFAnchoredAngle" => {
            emit_bundle_multicam_clip(
                graph,
                pk,
                pk,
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
        }
        "FFAnchoredCollection" | "FFAnchoredClip" => {
            parse_bundle_collection_or_clip(
                graph,
                pk,
                node,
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
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn walk_bundle_anchored_items(
    graph: &EventGraph,
    parent_pk: i64,
    parent_timeline_offset: FcpTime,
    parent_clipped_start: FcpTime,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    tb: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    if tb.walk_steps >= 200_000 || tb.active_pks.len() >= 64 || !tb.active_pks.insert(parent_pk) {
        return;
    }
    tb.walk_steps += 1;
    let saved_last_video_slot = tb.last_video_slot;
    let anchored = graph.named_child_items(parent_pk, "anchoredItems");
    for child_pk in anchored {
        let Some(child) = graph.nodes.get(&child_pk) else {
            continue;
        };
        let Some(pl) = &child.plist else {
            continue;
        };
        let raw_lane = pl
            .get("anchoredLane")
            .and_then(PlistValue::as_i64)
            .unwrap_or(1);
        if raw_lane == 999999 {
            continue;
        }
        let lane = raw_lane.clamp(-256, 256) as i32;
        let child_clipped_start = pl
            .get("clippedRange")
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
            .map(|(s, _)| s)
            .unwrap_or(FcpTime::ZERO);

        let child_tl_offset = if let Some((child_anchor, parent_anchor)) = pl
            .get("anchorPair")
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
        {
            parent_timeline_offset + (parent_anchor - parent_clipped_start)
                - (child_anchor - child_clipped_start)
        } else {
            parent_timeline_offset
        };

        parse_bundle_item(
            graph,
            child_pk,
            child_tl_offset,
            lane,
            assets_by_id,
            containers_by_id,
            tb,
            markers,
            inline_compounds,
            next_id,
        );
    }
    tb.last_video_slot = saved_last_video_slot;
    tb.active_pks.remove(&parent_pk);
}

// ── Bundle Markers & Retiming Decoders ──────────────────────────────────

pub(super) fn extract_bundle_markers(
    graph: &EventGraph,
    parent_pk: i64,
    origin: FcpTime,
    tc_offset: FcpTime,
    fps: Rational,
    scope: MarkerScope,
    out: &mut Vec<Marker>,
) {
    let mut marker_pks = graph.named_child_items(parent_pk, "markers");
    marker_pks.extend(graph.named_child_items(parent_pk, "metadata"));
    marker_pks.extend(graph.named_child_items(parent_pk, "anchoredItems"));

    for mpk in marker_pks {
        let Some(node) = graph.nodes.get(&mpk) else {
            continue;
        };
        if !matches!(
            node.ztype.as_str(),
            "FFMarker"
                | "FFChapterMarker"
                | "FFToDoMarker"
                | "FFAnchoredMarker"
                | "FFAnchoredTimeMarker"
        ) {
            continue;
        }
        let Some(pl) = &node.plist else {
            continue;
        };
        let (m_start, m_dur) = if node.ztype == "FFAnchoredTimeMarker" {
            let s = pl
                .get("anchorPair")
                .and_then(PlistValue::as_str)
                .and_then(parse_fcp_range)
                .map(|(_, parent_anchor)| parent_anchor)
                .or_else(|| {
                    pl.get("start")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                })
                .unwrap_or(origin);
            let d = pl
                .get("duration")
                .and_then(PlistValue::as_str)
                .and_then(FcpTime::parse)
                .unwrap_or(FcpTime::ZERO);
            (s, d)
        } else {
            pl.get("range")
                .or_else(|| pl.get("clippedRange"))
                .and_then(PlistValue::as_str)
                .and_then(parse_fcp_range)
                .unwrap_or_else(|| {
                    let s = pl
                        .get("start")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                        .unwrap_or(origin);
                    let d = pl
                        .get("duration")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                        .unwrap_or(FcpTime::ZERO);
                    (s, d)
                })
        };

        let rel_time = if scope == MarkerScope::Sequence {
            m_start - tc_offset
        } else {
            m_start - origin
        };
        let frame = rel_time.to_frames(fps).max(0);
        let duration_frames = m_dur.to_frames(fps).max(1);
        let name = pl
            .get("name")
            .or_else(|| pl.get("displayName"))
            .or_else(|| pl.get("value"))
            .and_then(PlistValue::as_str)
            .unwrap_or("Marker")
            .to_string();
        let comment = pl
            .get("note")
            .or_else(|| pl.get("comment"))
            .or_else(|| pl.get("metadata").and_then(|m| m.get("notes")))
            .and_then(PlistValue::as_str)
            .unwrap_or("")
            .to_string();
        let is_chapter = node.ztype == "FFChapterMarker"
            || pl
                .get("isChapter")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
        let is_todo = node.ztype == "FFToDoMarker"
            || pl
                .get("isTodo")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
        let is_completed = pl
            .get("isCompleted")
            .or_else(|| pl.get("completed"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        let color = if is_chapter {
            "Orange"
        } else if is_todo {
            if is_completed { "Green" } else { "Red" }
        } else {
            "Blue"
        }
        .to_string();

        out.push(Marker {
            frame,
            duration_frames,
            name,
            comment,
            color,
            scope,
            marker_type: if is_chapter {
                MarkerType::Chapter
            } else {
                MarkerType::Comment
            },
            ..Default::default()
        });
    }
}


pub(super) struct BundleTrackBuilder {
    pub(super) seq_width: u32,
    pub(super) seq_height: u32,
    pub(super) seq_fps: Rational,
    pub(super) tc_start: FcpTime,
    pub(super) video_tracks: Vec<Track>,
    pub(super) audio_pool: FcpAudioTrackPool,
    pub(super) subtitle_tracks: Vec<(String, SubtitleTrack)>,
    pub(super) role_map: HashMap<String, String>,
    pub(super) last_video_slot: Option<usize>,
    pub(super) pending_head_expand: Option<FcpTime>,
    pub(super) active_pks: HashSet<i64>,
    pub(super) walk_steps: usize,
}

impl BundleTrackBuilder {
    pub(super) fn new(
        seq_width: u32,
        seq_height: u32,
        seq_fps: Rational,
        tc_start: FcpTime,
        role_map: HashMap<String, String>,
    ) -> Self {
        Self {
            seq_width,
            seq_height,
            seq_fps,
            tc_start,
            video_tracks: Vec::new(),
            audio_pool: FcpAudioTrackPool::new(),
            subtitle_tracks: Vec::new(),
            role_map,
            last_video_slot: None,
            pending_head_expand: None,
            active_pks: HashSet::new(),
            walk_steps: 0,
        }
    }

    pub(super) fn resolve_role(&self, role_uid: &str) -> Option<String> {
        self.role_map.get(role_uid).cloned()
    }

    pub(super) fn audio_crossfade_applies(&self, tr: &Transition) -> bool {
        self.audio_pool.has_audio_crossfade_match(tr)
    }

    pub(super) fn add_subtitle_cue(&mut self, role_key: &str, cue: SubtitleCue, style: Option<TextStyle>) {
        if let Some((_, track)) = self
            .subtitle_tracks
            .iter_mut()
            .find(|(k, _)| k == role_key)
        {
            if let Some(st) = style
                && track.style == TextStyle::default()
            {
                track.style = st;
            }
            track.cues.push(cue);
            return;
        }
        let idx = self.subtitle_tracks.len() + 1;
        self.subtitle_tracks.push((
            role_key.to_string(),
            SubtitleTrack {
                index: idx,
                name: format!("ST{idx}"),
                language: None,
                enabled: true,
                locked: false,
                style: style.unwrap_or_default(),
                cues: vec![cue],
            },
        ));
    }

    pub(super) fn ensure_video_track(&mut self, idx: usize) -> usize {
        let clamped = idx.min(256);
        while self.video_tracks.len() <= clamped {
            let n = self.video_tracks.len() + 1;
            self.video_tracks.push(Track {
                index: n,
                kind: TrackKind::Video,
                name: format!("V{n}"),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: Vec::new(),
                transitions: Vec::new(),
                markers: Vec::new(),
            });
        }
        clamped
    }

    pub(super) fn add_video_transition(&mut self, track_idx: usize, tr: Transition) {
        let idx = self.ensure_video_track(track_idx);
        self.video_tracks[idx].transitions.push(tr);
    }

    pub(super) fn add_audio_transition(&mut self, track_idx: usize, tr: Transition) {
        self.audio_pool.add_transition(track_idx, tr);
    }

    pub(super) fn place_video_clip(&mut self, preferred_idx: usize, clip: Clip) -> usize {
        let mut idx = preferred_idx.min(256);
        loop {
            let slot = self.ensure_video_track(idx);
            let overlaps = self.video_tracks[slot]
                .clips
                .iter()
                .any(|c| c.start_frame < clip.end_frame && clip.start_frame < c.end_frame);
            if !overlaps || slot >= 256 {
                self.video_tracks[slot].clips.push(clip);
                self.last_video_slot = Some(slot);
                return slot;
            }
            idx = slot + 1;
        }
    }

    pub(super) fn place_audio_clip(
        &mut self,
        preferred_idx: usize,
        clip: Clip,
        channels: u32,
        role: Option<&str>,
    ) {
        self.audio_pool
            .place_clip(preferred_idx, clip, channels, role);
    }

    pub(super) fn finish(mut self) -> (Vec<Track>, Vec<Track>, Vec<SubtitleTrack>, Vec<AudioBus>) {
        if self.video_tracks.is_empty() {
            self.ensure_video_track(0);
        }
        for (i, t) in self.video_tracks.iter_mut().enumerate() {
            t.index = i + 1;
            t.name = format!("V{}", i + 1);
            t.clips.sort_by_key(|c| c.start_frame);
            t.transitions.sort_by_key(|tr| tr.start_frame);
        }
        let (audio_tracks, audio_buses) = self.audio_pool.finish();
        let mut subtitle_tracks: Vec<SubtitleTrack> = self
            .subtitle_tracks
            .into_iter()
            .enumerate()
            .map(|(i, (_, mut st))| {
                st.index = i + 1;
                st.cues.sort_by_key(|c| c.start_frame);
                st
            })
            .collect();
        subtitle_tracks.retain(|st| !st.cues.is_empty());
        (
            self.video_tracks,
            audio_tracks,
            subtitle_tracks,
            audio_buses,
        )
    }
}

