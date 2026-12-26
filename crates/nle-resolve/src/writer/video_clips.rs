use super::effects::{build_clip_fields_blob, build_video_effects_payload};
use super::media_pool::ensure_media_pool_item;
use super::tracks::build_track_xml;
use super::transitions::build_resolve_transition_xml;
use super::xml_patch::{
    extract_tag_inner, path_key, remove_tag_block, replace_or_insert_block, replace_root_db_id,
    set_child_text,
};
use super::{MediaIndex, TemplateScaffolds, WriterState};
use crate::binary::{
    ProtoField, decode_protobuf, decode_wrapper_hex, encode_protobuf, encode_wrapper_hex,
    hex_encode,
};
use crate::grade::{build_grade_and_effects_body, build_version_table_xml};
use crate::state::{clip_item_lockable_blob_xml, premiere_label_to_resolve_color};
use crate::timemap::{
    STILL_SOURCE_IN, build_freeze_timemap, build_media_timemap, build_speed_ramp_timemap,
    build_still_timemap, retimed_source_in_with_ticks,
};
use crate::titles::{
    encode_adjustment_clip_fields_blob, encode_fusion_text_plus_composition,
    encode_fusion_title_fields_blob, encode_rich_title_filter_bytes,
    encode_solid_color_filter_bytes,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, Clip, ClipSourceKind, ConversionMessage, ConversionOptions, MediaKind,
    NleFormat, NleResult, Project, Sequence, SequenceKind, Severity, TitleData, TitleKind,
    xml_escape,
};
use std::collections::HashMap;
use uuid::Uuid;

#[allow(clippy::too_many_arguments)]
pub(super) fn build_video_tracks_xml(
    project: &Project,
    seq: &Sequence,
    options: &ConversionOptions,
    scaffolds: &TemplateScaffolds,
    media_index: &MediaIndex<'_>,
    video_clip_db_ids: &[Vec<String>],
    link_groups: &HashMap<String, Vec<String>>,
    tc_offset: i64,
    seq_fps: f64,
    state: &mut WriterState,
) -> NleResult<String> {
    let mp_audio_tpls = scaffolds.audio_pool_templates();
    let mut video_tracks_xml = String::new();

    for (t_idx, track) in seq.video_tracks.iter().enumerate() {
        let mut timed_items: Vec<(i64, u8, String)> = Vec::new();
        for (c_idx, clip) in track.clips.iter().enumerate() {
            let clip_db_id = video_clip_db_ids[t_idx][c_idx].clone();
            let abs_start = tc_offset + clip.start_frame.max(0);
            let dur_frames = clip.duration_frames().max(1);

            if clip.source_kind == ClipSourceKind::SolidColor {
                let node = build_solid_color_clip_xml(
                    clip,
                    &clip_db_id,
                    abs_start,
                    dur_frames,
                    seq,
                    seq_fps,
                    options,
                    state,
                );
                timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                state.total_video_clips += 1;
                continue;
            }

            if clip.source_kind == ClipSourceKind::AdjustmentLayer {
                let node = build_adjustment_layer_clip_xml(
                    clip,
                    &clip_db_id,
                    abs_start,
                    dur_frames,
                    tc_offset,
                    seq,
                    seq_fps,
                    &scaffolds.ti_video_tpl,
                    options,
                    state,
                );
                timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                state.total_video_clips += 1;
                continue;
            }

            if clip.source_kind == ClipSourceKind::Title {
                let node = build_title_clip_xml(
                    clip,
                    &clip_db_id,
                    abs_start,
                    dur_frames,
                    seq,
                    seq_fps,
                    &scaffolds.ti_video_tpl,
                    options,
                    state,
                );
                timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                state.total_video_clips += 1;
                continue;
            }

            let container_target = if clip.source_kind.is_nested_container() {
                media_index.seq_resolve_ids.get(clip.media_id.as_str())
            } else {
                None
            };

            let (
                media_ref_id,
                effective_media_path,
                src_fps,
                asset_dur,
                media_start_sec,
                source_par,
                eff_src_w,
                eff_src_h,
            ) = if let Some(target) = container_target {
                let sw = if clip.source_width > 0 {
                    clip.source_width
                } else {
                    target.width
                };
                let sh = if clip.source_height > 0 {
                    clip.source_height
                } else {
                    target.height
                };
                (
                    target.mp_clip_id.clone(),
                    String::new(),
                    target.fps,
                    target
                        .duration_frames
                        .max(clip.source_out_frame)
                        .max(clip.duration_frames())
                        .max(2),
                    0.0_f64,
                    1.0_f64,
                    sw,
                    sh,
                )
            } else {
                let matched_asset = media_index
                    .asset_by_id
                    .get(clip.media_id.as_str())
                    .copied()
                    .or_else(|| {
                        media_index
                            .asset_by_path
                            .get(&path_key(&clip.media_path, &clip.name))
                            .copied()
                    });
                let effective_path = if !clip.media_path.is_empty() {
                    clip.media_path.clone()
                } else {
                    matched_asset.map(|a| a.path.clone()).unwrap_or_default()
                };
                let pkey = path_key(&effective_path, &clip.name);
                let mref = ensure_media_pool_item(
                    &pkey,
                    clip,
                    matched_asset,
                    true,
                    options.include_markers,
                    options.include_clip_colors,
                    project.source_format == NleFormat::PremierePro,
                    &scaffolds.mp_video_tpl,
                    &scaffolds.mp_still_tpl,
                    &mp_audio_tpls,
                    &mut state.media_pool_ids,
                    &mut state.media_pool_entries,
                    &mut state.lockable_blobs,
                )?;
                let dur = matched_asset
                    .map(|a| a.duration_frames)
                    .unwrap_or(0)
                    .max(clip.source_out_frame)
                    .max(clip.duration_frames())
                    .max(2);
                let afps = matched_asset
                    .map(|a| a.frame_rate.as_f64())
                    .filter(|&f| f > 0.0)
                    .unwrap_or_else(|| clip.source_fps.as_f64().max(1.0));
                let mstart = matched_asset
                    .filter(|a| a.source_tc_frame > 0)
                    .map(|a| a.source_tc_frame as f64 / afps)
                    .unwrap_or(0.0);
                let par = matched_asset
                    .and_then(|a| a.pixel_aspect_ratio)
                    .filter(|p| p.is_finite() && *p > 0.0)
                    .unwrap_or(1.0);
                let sw = if clip.source_width > 0 {
                    clip.source_width
                } else {
                    matched_asset.map(|a| a.width).unwrap_or(0)
                };
                let sh = if clip.source_height > 0 {
                    clip.source_height
                } else {
                    matched_asset.map(|a| a.height).unwrap_or(0)
                };
                (
                    mref,
                    effective_path,
                    clip.source_fps.as_f64(),
                    dur,
                    mstart,
                    par,
                    sw,
                    sh,
                )
            };

            let chosen_tpl = if clip.media_kind == MediaKind::Image && container_target.is_none() {
                &scaffolds.ti_still_tpl
            } else {
                &scaffolds.ti_video_tpl
            };
            let mut node = replace_root_db_id(chosen_tpl, &clip_db_id);
            node = set_child_text(&node, "Name", &xml_escape(&clip.name));
            node = set_child_text(&node, "Start", &abs_start.to_string());
            node = set_child_text(&node, "Duration", &dur_frames.to_string());

            let signed_speed = if clip.reversed && clip.speed_percent > 0.0 {
                -clip.speed_percent
            } else {
                clip.speed_percent
            };
            let is_still = clip.media_kind == MediaKind::Image && container_target.is_none();
            let is_freeze = !is_still && signed_speed.is_finite() && signed_speed.abs() < 1e-6;
            let ramp_timemap = if !is_still && clip.speed_keyframes.len() > 2 {
                build_speed_ramp_timemap(&clip.speed_keyframes)
            } else {
                None
            };
            let is_reversed = clip.reversed || (signed_speed.is_finite() && signed_speed < 0.0);
            let source_in = if is_still {
                STILL_SOURCE_IN.to_string()
            } else if is_freeze || ramp_timemap.is_some() {
                // Freeze hold offset and speed-ramp source_sec are already encoded inside
                // MediaTimemapBA starting at x = 0.0, so <In> must be 0 to avoid double-offset.
                "0".to_string()
            } else {
                retimed_source_in_with_ticks(
                    clip.source_in_frame,
                    clip.source_out_frame,
                    clip.source_in_ticks,
                    clip.source_out_ticks,
                    asset_dur,
                    src_fps,
                    seq_fps,
                    signed_speed,
                    is_reversed,
                )
            };
            node = set_child_text(&node, "In", &source_in);
            node = set_child_text(&node, "MediaRef", &media_ref_id);
            node = set_child_text(&node, "MediaFilePath", &xml_escape(&effective_media_path));
            if media_start_sec > 0.0 {
                node = set_child_text(
                    &node,
                    "MediaStartTime",
                    format!("{:.6}", media_start_sec)
                        .trim_end_matches('0')
                        .trim_end_matches('.'),
                );
            } else {
                node = set_child_text(&node, "MediaStartTime", "0");
            }
            node = set_child_text(&node, "CurrentSelectorIdx", "0");
            if container_target.is_some() {
                node = set_child_text(&node, "IsForceConformed", "true");
            }
            let mut fps_bytes = Vec::with_capacity(16);
            fps_bytes.extend_from_slice(&src_fps.to_le_bytes());
            fps_bytes.extend_from_slice(&[0u8; 8]);
            node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));

            let timemap = if is_still {
                build_still_timemap()
            } else if let Some(ramp) = ramp_timemap {
                ramp
            } else if is_freeze {
                let hold_sec = clip
                    .source_in_ticks
                    .filter(|&t| t >= 0)
                    .map(|t| t as f64 / ADOBE_TICKS_PER_SECOND as f64)
                    .unwrap_or_else(|| clip.source_in_frame.max(0) as f64 / src_fps.max(1.0));
                build_freeze_timemap(hold_sec)
            } else {
                build_media_timemap(asset_dur, src_fps, signed_speed, false)
            };
            node = set_child_text(&node, "MediaTimemapBA", &timemap);

            // Clip FieldsBlob: linked sibling UUIDs (Premiere <Link>) + active multicam angle
            let sibling_ids: Vec<String> = clip
                .link_group_id
                .as_deref()
                .and_then(|lg| link_groups.get(lg))
                .map(|g| g.iter().filter(|id| **id != clip_db_id).cloned().collect())
                .unwrap_or_default();
            if let Some(fb_hex) = build_clip_fields_blob(&sibling_ids, clip.active_angle.as_deref())
            {
                node = set_child_text(&node, "FieldsBlob", &fb_hex);
            } else {
                node = set_child_text(&node, "FieldsBlob", "");
            }
            if !sibling_ids.is_empty() {
                node = set_child_text(&node, "LinkedItemSync", "744");
            } else {
                node = set_child_text(&node, "LinkedItemSync", "");
            }

            // Motion transform (static + f10 keyframes), Crop, Opacity (static + f10 keyframes),
            // Blend Mode, native Video Fade Handles (Filter 72), & Retime Interpolation
            let resolve_in_frame = source_in
                .split('|')
                .next()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(clip.source_in_frame.max(0));
            let motion_hex = build_video_effects_payload(
                clip,
                resolve_in_frame,
                seq_fps,
                (eff_src_w, eff_src_h),
                source_par,
                (seq.width, seq.height),
            );
            let has_explicit_motion_kfs = clip.motion.position_keyframes.len() > 1
                || clip.motion.scale_keyframes.len() > 1
                || clip.motion.scale_y_keyframes.len() > 1
                || clip.motion.rotation_keyframes.len() > 1
                || clip.motion.anchor_keyframes.len() > 1
                || clip.motion.crop_left_keyframes.len() > 1
                || clip.motion.crop_right_keyframes.len() > 1
                || clip.motion.crop_top_keyframes.len() > 1
                || clip.motion.crop_bottom_keyframes.len() > 1;
            if clip.motion.has_keyframes && !has_explicit_motion_kfs {
                state.messages.push(ConversionMessage {
                    severity: Severity::Warning,
                    code: "MOTION_KF".into(),
                    sequence: Some(seq.name.clone()),
                    clip: Some(clip.name.clone()),
                    message: "Animated Motion/Crop keyframes without explicit curve data converted using initial values; review animation in Resolve.".into(),
                });
            }
            node = set_child_text(
                &node,
                "EffectFiltersBA",
                motion_hex.as_deref().unwrap_or(""),
            );

            // Lumetri Color -> native DRX grade attachment, and/or activated Inspector Stabilization
            let lumetri_slice: &[nle_core::LumetriData] = if options.include_lumetri_grades {
                &clip.lumetri_effects
            } else {
                &[]
            };
            let enable_stabilization = clip.effects.iter().any(|e| {
                e.enabled
                    && (e.category == nle_core::EffectCategory::Stabilization
                        || e.match_name
                            .to_ascii_lowercase()
                            .contains("subspacestabilizer")
                        || e.match_name.to_ascii_lowercase().contains("stabiliz"))
            });
            let drx_in_frame = if is_still {
                resolve_in_frame
            } else {
                clip.source_in_frame.max(0)
            };
            if let Some(body) = build_grade_and_effects_body(
                lumetri_slice,
                &clip.effects,
                enable_stabilization,
                drx_in_frame,
                src_fps,
                seq.width,
                seq.height,
            ) {
                let ver_table = build_version_table_xml(&body);
                node = replace_or_insert_block(
                    &node,
                    "pLmVerTable",
                    &ver_table,
                    "</Sm2TiVideoClip>",
                );
                if !lumetri_slice.is_empty() {
                    state.total_grades += 1;
                }
            }

            // Clip disabled flag (bit 1 = 2)
            if !clip.enabled {
                let base_flags: u32 = extract_tag_inner(&node, "Flags")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
            }

            // Clip color label + per-clip markers (Sm2TiItemLockableBlob)
            push_clip_lockable_blob(clip, &clip_db_id, options, state);

            timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
            state.total_video_clips += 1;
        }

        for tr in &track.transitions {
            if let Some((tr_xml, approximated)) =
                build_resolve_transition_xml(tr, &track.clips, tc_offset, false)
            {
                if approximated {
                    state.messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "TRANSITION_APPROX".into(),
                        sequence: Some(seq.name.clone()),
                        clip: None,
                        message: format!(
                            "Video transition '{}' has no direct Resolve match; approximated as Cross Dissolve.",
                            tr.name
                        ),
                    });
                }
                let abs_start = tc_offset + tr.start_frame.max(0);
                timed_items.push((abs_start, 1, format!("<Element>{tr_xml}</Element>")));
            }
        }
        timed_items.sort_by_key(|(s, ord, _)| (*s, *ord));
        let items_xml: String = timed_items.into_iter().map(|(_, _, x)| x).collect();

        let is_multicam_seq = seq.kind == SequenceKind::MulticamClip;
        let track_xml = build_track_xml(
            &scaffolds.vtrack_tpl,
            track,
            &items_xml,
            false,
            is_multicam_seq,
        );
        video_tracks_xml.push_str("<Element>");
        video_tracks_xml.push_str(&track_xml);
        video_tracks_xml.push_str("</Element>");
    }

    Ok(video_tracks_xml)
}

pub(super) fn push_clip_lockable_blob(
    clip: &Clip,
    clip_db_id: &str,
    options: &ConversionOptions,
    state: &mut WriterState,
) {
    let resolve_color = if options.include_clip_colors {
        clip.label_preset_index
            .and_then(premiere_label_to_resolve_color)
    } else {
        None
    };
    let clip_markers: &[nle_core::Marker] = if options.include_markers {
        &clip.markers
    } else {
        &[]
    };
    if let Some(blob) = clip_item_lockable_blob_xml(clip_db_id, clip_markers, resolve_color) {
        state.lockable_blobs.push(blob);
        state.total_markers += clip_markers.len();
    }
}

/// Emit native DaVinci Resolve 21.2 `<Sm2TiGenerator PrettyType="Solid Color">`
/// with Filter 10 Param 6 Qt QColor payload (+ any Transform/Crop/Opacity/Fade filters).
#[allow(clippy::too_many_arguments)]
fn build_solid_color_clip_xml(
    clip: &Clip,
    clip_db_id: &str,
    abs_start: i64,
    dur_frames: i64,
    seq: &Sequence,
    seq_fps: f64,
    options: &ConversionOptions,
    state: &mut WriterState,
) -> String {
    let solid = clip.solid_color.unwrap_or_default();
    let solid_filter = encode_solid_color_filter_bytes(solid);
    let mut outer_fields = vec![ProtoField::bytes(1, solid_filter)];
    if let Some(extra_hex) = build_video_effects_payload(
        clip,
        0,
        seq_fps,
        (seq.width, seq.height),
        1.0,
        (seq.width, seq.height),
    ) && let Ok(raw) = decode_wrapper_hex(&extra_hex)
        && let Ok(extra_pf) = decode_protobuf(&raw)
    {
        outer_fields.extend(extra_pf);
    }
    let ef_hex = encode_wrapper_hex(&encode_protobuf(&outer_fields));
    let flags = if clip.enabled { 0 } else { 2 };
    let gen_name = xml_escape(if clip.name.is_empty() {
        "Solid Color"
    } else {
        &clip.name
    });
    let node = format!(
        "<Sm2TiGenerator DbId=\"{clip_db_id}\">\
         <FieldsBlob>000000020000000d800a0a1a08080410a0bec0e404</FieldsBlob>\
         <PrettyType>Solid Color</PrettyType>\
         <Name>{gen_name}</Name>\
         <Start>{abs_start}</Start>\
         <Duration>{dur_frames}</Duration>\
         <LinkedItemSync/>\
         <WasDisbanded>false</WasDisbanded>\
         <MarkersBA/>\
         <UiMemento>0</UiMemento>\
         <Flags>{flags}</Flags>\
         <PriorityIndex>0</PriorityIndex>\
         <EffectFiltersBA>{ef_hex}</EffectFiltersBA>\
         <ImportExportMetadataBA/>\
         <RenderTextEnabled>true</RenderTextEnabled>\
         <RenderTextGanged>true</RenderTextGanged>\
         <RenderTextPrefixed>true</RenderTextPrefixed>\
         <In/>\
        </Sm2TiGenerator>"
    );
    push_clip_lockable_blob(clip, clip_db_id, options, state);
    node
}

#[allow(clippy::too_many_arguments)]
fn build_adjustment_layer_clip_xml(
    clip: &Clip,
    clip_db_id: &str,
    abs_start: i64,
    dur_frames: i64,
    tc_offset: i64,
    seq: &Sequence,
    seq_fps: f64,
    ti_video_tpl: &str,
    options: &ConversionOptions,
    state: &mut WriterState,
) -> String {
    let mut node = replace_root_db_id(ti_video_tpl, clip_db_id);
    node = set_child_text(&node, "PrettyType", "Adjustment Clip");
    node = set_child_text(
        &node,
        "Name",
        &xml_escape(if clip.name.is_empty() {
            "Adjustment Clip"
        } else {
            &clip.name
        }),
    );
    node = set_child_text(&node, "Start", &abs_start.to_string());
    node = set_child_text(&node, "Duration", &dur_frames.to_string());
    node = set_child_text(&node, "In", &tc_offset.to_string());
    node = remove_tag_block(&node, "MediaRef");
    node = set_child_text(&node, "MediaFilePath", "");
    node = set_child_text(&node, "MediaStartTime", "0");
    node = set_child_text(&node, "CurrentSelectorIdx", "0");
    node = set_child_text(&node, "IsForceConformed", "true");
    let mut fps_bytes = Vec::with_capacity(16);
    fps_bytes.extend_from_slice(&seq_fps.to_le_bytes());
    fps_bytes.extend_from_slice(&[0u8; 8]);
    node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));
    node = set_child_text(
        &node,
        "MediaTimemapBA",
        &build_media_timemap(dur_frames, seq_fps, 100.0, false),
    );
    node = set_child_text(&node, "FieldsBlob", &encode_adjustment_clip_fields_blob());
    let motion_hex = build_video_effects_payload(
        clip,
        tc_offset,
        seq_fps,
        (seq.width, seq.height),
        1.0,
        (seq.width, seq.height),
    );
    node = set_child_text(
        &node,
        "EffectFiltersBA",
        motion_hex.as_deref().unwrap_or(""),
    );
    let lumetri_slice: &[nle_core::LumetriData] = if options.include_lumetri_grades {
        &clip.lumetri_effects
    } else {
        &[]
    };
    if let Some(body) = build_grade_and_effects_body(
        lumetri_slice,
        &clip.effects,
        false,
        tc_offset,
        seq_fps,
        seq.width,
        seq.height,
    ) {
        let ver_table = build_version_table_xml(&body);
        node = replace_or_insert_block(&node, "pLmVerTable", &ver_table, "</Sm2TiVideoClip>");
        if !lumetri_slice.is_empty() {
            state.total_grades += 1;
        }
    }
    if !clip.enabled {
        let base_flags: u32 = extract_tag_inner(&node, "Flags")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
    }
    push_clip_lockable_blob(clip, clip_db_id, options, state);
    node
}

#[allow(clippy::too_many_arguments)]
fn build_title_clip_xml(
    clip: &Clip,
    clip_db_id: &str,
    abs_start: i64,
    dur_frames: i64,
    seq: &Sequence,
    seq_fps: f64,
    ti_video_tpl: &str,
    options: &ConversionOptions,
    state: &mut WriterState,
) -> String {
    let title = clip.title_data.clone().unwrap_or_else(|| TitleData {
        text: clip.name.clone(),
        kind: TitleKind::Basic,
        style: Default::default(),
    });
    let lumetri_slice: &[nle_core::LumetriData] = if options.include_lumetri_grades {
        &clip.lumetri_effects
    } else {
        &[]
    };
    let enable_stabilization = clip.effects.iter().any(|e| {
        e.enabled
            && (e.category == nle_core::EffectCategory::Stabilization
                || e.match_name
                    .to_ascii_lowercase()
                    .contains("subspacestabilizer")
                || e.match_name.to_ascii_lowercase().contains("stabiliz"))
    });
    let grade_and_fx_body = build_grade_and_effects_body(
        lumetri_slice,
        &clip.effects,
        enable_stabilization,
        0,
        seq_fps,
        seq.width,
        seq.height,
    );
    let use_basic_rich = grade_and_fx_body.is_none()
        && title.kind == TitleKind::Basic
        && title.style.alignment == nle_core::TextAlignment::Center
        && title.style.position_x.is_none()
        && title.style.position_y.is_none()
        && !title.style.shadow_enabled
        && !title.style.background_enabled
        && !title.style.vertical_text;

    let node = if use_basic_rich {
        let rich_filter = encode_rich_title_filter_bytes(&title);
        let mut outer_fields = vec![ProtoField::bytes(1, rich_filter)];
        if let Some(extra_hex) = build_video_effects_payload(
            clip,
            0,
            seq_fps,
            (seq.width, seq.height),
            1.0,
            (seq.width, seq.height),
        ) && let Ok(raw) = decode_wrapper_hex(&extra_hex)
            && let Ok(extra_pf) = decode_protobuf(&raw)
        {
            outer_fields.extend(extra_pf);
        }
        let ef_hex = encode_wrapper_hex(&encode_protobuf(&outer_fields));
        let flags = if clip.enabled { 0 } else { 2 };
        format!(
            "<Sm2TiGenerator DbId=\"{clip_db_id}\">\
             <FieldsBlob/>\
             <PrettyType>Rich</PrettyType>\
             <Name>Rich</Name>\
             <Start>{abs_start}</Start>\
             <Duration>{dur_frames}</Duration>\
             <LinkedItemSync/>\
             <WasDisbanded>false</WasDisbanded>\
             <MarkersBA/>\
             <UiMemento>0</UiMemento>\
             <Flags>{flags}</Flags>\
             <PriorityIndex>0</PriorityIndex>\
             <EffectFiltersBA>{ef_hex}</EffectFiltersBA>\
             <ImportExportMetadataBA/>\
             <RenderTextEnabled>true</RenderTextEnabled>\
             <RenderTextGanged>true</RenderTextGanged>\
             <RenderTextPrefixed>true</RenderTextPrefixed>\
             <In/>\
            </Sm2TiGenerator>"
        )
    } else {
        let mut node = replace_root_db_id(ti_video_tpl, clip_db_id);
        node = set_child_text(&node, "PrettyType", "Fusion Title");
        node = set_child_text(&node, "Name", "Fusion Title");
        node = set_child_text(&node, "Start", &abs_start.to_string());
        node = set_child_text(&node, "Duration", &dur_frames.to_string());
        node = set_child_text(&node, "In", "");
        node = remove_tag_block(&node, "MediaRef");
        node = set_child_text(&node, "MediaFilePath", "");
        node = set_child_text(&node, "MediaStartTime", "0");
        node = set_child_text(&node, "CurrentSelectorIdx", "0");
        node = set_child_text(&node, "IsForceConformed", "true");
        let mut fps_bytes = Vec::with_capacity(16);
        fps_bytes.extend_from_slice(&seq_fps.to_le_bytes());
        fps_bytes.extend_from_slice(&[0u8; 8]);
        node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));
        node = set_child_text(
            &node,
            "MediaTimemapBA",
            &build_media_timemap(dur_frames, seq_fps, 100.0, false),
        );
        let tpl_id = title
            .style
            .template_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Text+");
        node = set_child_text(
            &node,
            "FieldsBlob",
            &encode_fusion_title_fields_blob("Text+", tpl_id),
        );
        let comp_ba = encode_fusion_text_plus_composition(
            &title.text,
            &title.style,
            dur_frames,
            seq.width,
            seq.height,
            seq_fps,
            tpl_id,
        );
        let comp_tbl_id = Uuid::new_v4();
        let comp_xml = format!(
            "<CompositionTable><Sm2TiCompositionTable DbId=\"{comp_tbl_id}\"><FieldsBlob/><DbSavedTime>0</DbSavedTime><CompositionBA>{comp_ba}</CompositionBA><ActiveCompositionIdx>0</ActiveCompositionIdx></Sm2TiCompositionTable></CompositionTable>"
        );
        node = replace_or_insert_block(&node, "CompositionTable", &comp_xml, "</Sm2TiVideoClip>");
        let motion_hex = build_video_effects_payload(
            clip,
            0,
            seq_fps,
            (seq.width, seq.height),
            1.0,
            (seq.width, seq.height),
        );
        node = set_child_text(
            &node,
            "EffectFiltersBA",
            motion_hex.as_deref().unwrap_or(""),
        );
        if let Some(body) = grade_and_fx_body {
            let ver_table = build_version_table_xml(&body);
            node = replace_or_insert_block(&node, "pLmVerTable", &ver_table, "</Sm2TiVideoClip>");
            if !lumetri_slice.is_empty() {
                state.total_grades += 1;
            }
        }
        if !clip.enabled {
            let base_flags: u32 = extract_tag_inner(&node, "Flags")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
        }
        node
    };

    push_clip_lockable_blob(clip, clip_db_id, options, state);
    node
}
