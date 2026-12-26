use super::effects::{
    build_audio_effects_payload, build_clip_fields_blob, format_resolve_subframe_val,
};
use super::media_pool::{
    ensure_media_pool_item, normalize_clip_source_channels, resolve_physical_audio_streams,
};
use super::tracks::{
    build_subtitle_track_xml, build_track_xml, consolidate_multicam_audio_tracks,
};
use super::transitions::build_resolve_transition_xml;
use super::video_clips::{build_video_tracks_xml, push_clip_lockable_blob};
use super::xml_patch::{
    extract_tag_inner, find_first_hex_fields_blob_after_tag, path_key, replace_attr_first,
    replace_first_child_in_tag, replace_or_insert_block, replace_root_db_id, set_child_text,
    set_tag_inner,
};
use super::{MediaIndex, ProjectDefaults, SeqResolveIds, TemplateScaffolds, WriterState};
use crate::audio::{
    FairlightBusSpec, FairlightTrackSpec, adaptive_channel_mapping, explicit_channel_mapping,
    mono_channel_mapping, mono_stream_channel_mapping, rebuild_fairlight_track_model,
    stereo_channel_mapping, surround_51_channel_mapping,
};
use crate::binary::{
    decode_keyed_fields, encode_keyed_fields, encode_utf16be, hex_decode, hex_encode,
};
use crate::state::{build_sequence_setup_blob, sequence_lockable_blob_xml};
use crate::timemap::{
    build_freeze_timemap, build_media_timemap, build_speed_ramp_timemap,
    retimed_source_in_with_ticks,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, ClipSourceKind, ConversionMessage, ConversionOptions, MediaKind,
    NleFormat, NleResult, Project, Sequence, SequenceKind, Severity, Track, xml_escape,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use uuid::Uuid;

#[allow(clippy::too_many_arguments)]
pub(super) fn build_sequence_entry(
    project: &Project,
    seq: &Sequence,
    options: &ConversionOptions,
    scaffolds: &TemplateScaffolds,
    media_index: &MediaIndex<'_>,
    defaults: &ProjectDefaults,
    members: &mut BTreeMap<String, Vec<u8>>,
    state: &mut WriterState,
) -> NleResult<()> {
    let sids = &media_index.seq_resolve_ids[seq.id.as_str()];
    let seq_fps = seq.frame_rate.as_f64();
    let tc_offset = seq.start_tc_frame.max(0);

    // DaVinci Resolve Sm2MpMulticamClip expects 1 Adaptive AudioTrackVec per camera angle
    // (e.g. Angle 1 = SubType 264 8ch Adaptive, Angle 2 = SubType 258 2ch Adaptive), whereas
    // Premiere Pro stores discrete mono audio channels across separate tracks A1..AN.
    // Consolidate multi-track multicam audio into per-angle Adaptive tracks when needed.
    let effective_audio_tracks: Cow<'_, [Track]> = if seq.kind == SequenceKind::MulticamClip
        && !seq.video_tracks.is_empty()
        && seq.audio_tracks.len() > seq.video_tracks.len()
    {
        Cow::Owned(consolidate_multicam_audio_tracks(seq))
    } else {
        Cow::Borrowed(&seq.audio_tracks)
    };

    // Pre-assign Resolve DbIds to every clip in this sequence so linked clips (Premiere <Link> groups)
    // can reference each other's DbIds inside FieldsBlob f1.f1.f1.
    let mut video_clip_db_ids: Vec<Vec<String>> = Vec::with_capacity(seq.video_tracks.len());
    let mut audio_clip_db_ids: Vec<Vec<String>> = Vec::with_capacity(effective_audio_tracks.len());
    let mut link_groups: HashMap<String, Vec<String>> = HashMap::new();
    let mut mc_audio_group_counts: HashMap<(String, String), usize> = HashMap::new();
    for track in &seq.video_tracks {
        let mut ids = Vec::with_capacity(track.clips.len());
        for clip in &track.clips {
            let db_id = Uuid::new_v4().to_string();
            if clip.source_kind != ClipSourceKind::SolidColor
                && let Some(lg) = &clip.link_group_id
            {
                link_groups
                    .entry(lg.clone())
                    .or_default()
                    .push(db_id.clone());
            }
            ids.push(db_id);
        }
        video_clip_db_ids.push(ids);
    }
    for track in effective_audio_tracks.iter() {
        let mut ids = Vec::with_capacity(track.clips.len());
        for clip in &track.clips {
            let db_id = Uuid::new_v4().to_string();
            if !clip.source_kind.is_synthetic()
                && let Some(lg) = &clip.link_group_id
            {
                link_groups
                    .entry(lg.clone())
                    .or_default()
                    .push(db_id.clone());
                if clip.source_kind == ClipSourceKind::MulticamClip && !clip.media_id.is_empty() {
                    *mc_audio_group_counts
                        .entry((lg.clone(), clip.media_id.clone()))
                        .or_insert(0) += 1;
                }
            }
            ids.push(db_id);
        }
        audio_clip_db_ids.push(ids);
    }

    let video_tracks_xml = build_video_tracks_xml(
        project,
        seq,
        options,
        scaffolds,
        media_index,
        &video_clip_db_ids,
        &link_groups,
        tc_offset,
        seq_fps,
        state,
    )?;

    let audio_tracks_xml = build_audio_tracks_xml(
        project,
        seq,
        &effective_audio_tracks,
        options,
        scaffolds,
        media_index,
        &audio_clip_db_ids,
        &link_groups,
        &mc_audio_group_counts,
        tc_offset,
        seq_fps,
        state,
    )?;

    // Build subtitle tracks XML (<SubtitleTrackVec>)
    let mut subtitle_tracks_xml = String::new();
    for sub_track in &seq.subtitle_tracks {
        let sub_xml = build_subtitle_track_xml(
            sub_track,
            &sids.seq_db_id,
            tc_offset,
            seq.width,
            seq.height,
            seq_fps,
        );
        subtitle_tracks_xml.push_str("<Element>");
        subtitle_tracks_xml.push_str(&sub_xml);
        subtitle_tracks_xml.push_str("</Element>");
    }

    // Assemble SeqContainer/<new_container_id>.xml
    let mut seq_container_xml =
        scaffolds
            .orig_seq_xml
            .replacen(&scaffolds.orig_container_id, &sids.container_id, 1);
    seq_container_xml = set_tag_inner(&seq_container_xml, "VideoTrackVec", &video_tracks_xml);
    seq_container_xml = set_tag_inner(&seq_container_xml, "AudioTrackVec", &audio_tracks_xml);
    if !subtitle_tracks_xml.is_empty() {
        seq_container_xml = replace_or_insert_block(
            &seq_container_xml,
            "SubtitleTrackVec",
            &format!("<SubtitleTrackVec>{subtitle_tracks_xml}</SubtitleTrackVec>"),
            "</Sm2SequenceContainer>",
        );
    }
    seq_container_xml = seq_container_xml.replace(&scaffolds.orig_sequence_ref, &sids.seq_db_id);
    members.insert(
        format!("SeqContainer/{}.xml", sids.container_id),
        seq_container_xml.into_bytes(),
    );

    let tl_block = build_sequence_mp_clip_xml(
        seq,
        sids,
        &effective_audio_tracks,
        scaffolds,
        defaults,
        tc_offset,
        seq_fps,
        state,
    )?;

    // Sequence markers
    if options.include_markers && !seq.markers.is_empty() {
        state
            .lockable_blobs
            .push(sequence_lockable_blob_xml(&sids.seq_db_id, &seq.markers));
        state.total_markers += seq.markers.len();
    }

    state.timeline_clip_blocks.push((
        seq.id.clone(),
        format!("   <Element>\n{tl_block}\n   </Element>"),
    ));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_audio_tracks_xml(
    project: &Project,
    seq: &Sequence,
    effective_audio_tracks: &[Track],
    options: &ConversionOptions,
    scaffolds: &TemplateScaffolds,
    media_index: &MediaIndex<'_>,
    audio_clip_db_ids: &[Vec<String>],
    link_groups: &HashMap<String, Vec<String>>,
    mc_audio_group_counts: &HashMap<(String, String), usize>,
    tc_offset: i64,
    seq_fps: f64,
    state: &mut WriterState,
) -> NleResult<String> {
    let mp_audio_tpls = scaffolds.audio_pool_templates();
    let mut audio_tracks_xml = String::new();

    for (t_idx, track) in effective_audio_tracks.iter().enumerate() {
        let mut timed_items: Vec<(i64, u8, String)> = Vec::new();
        for (c_idx, clip) in track.clips.iter().enumerate() {
            if clip.source_kind.is_synthetic() {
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
                is_video_backed,
                src_fps,
                asset_dur,
                media_start_sec,
            ) = if let Some(target) = container_target {
                (
                    target.mp_clip_id.clone(),
                    String::new(),
                    true,
                    target.fps,
                    target
                        .duration_frames
                        .max(clip.source_out_frame)
                        .max(clip.duration_frames())
                        .max(2),
                    0.0_f64,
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
                let video_backed = media_index.video_clip_paths.contains(&pkey)
                    || matched_asset.is_some_and(|a| a.media_kind == MediaKind::Video);
                let mref = ensure_media_pool_item(
                    &pkey,
                    clip,
                    matched_asset,
                    video_backed,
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
                (
                    mref,
                    effective_path,
                    video_backed,
                    clip.source_fps.as_f64(),
                    dur,
                    mstart,
                )
            };

            let chosen_tpl = if is_video_backed {
                &scaffolds.ti_audio_tpl
            } else {
                &scaffolds.ti_audio_wav_tpl
            };
            let clip_db_id = audio_clip_db_ids[t_idx][c_idx].clone();
            let mut node = replace_root_db_id(chosen_tpl, &clip_db_id);
            let abs_start = tc_offset + clip.start_frame.max(0);
            let has_subframe_ticks =
                clip.start_ticks.is_some_and(|t| t >= 0) || clip.end_ticks.is_some_and(|t| t > 0);
            let (start_str, dur_str) = if has_subframe_ticks {
                let eff_start_ticks = clip.start_ticks.filter(|&t| t >= 0).unwrap_or_else(|| {
                    seq.frame_rate
                        .frames_to_adobe_ticks(clip.start_frame.max(0))
                });
                let eff_end_ticks = clip
                    .end_ticks
                    .filter(|&t| t > eff_start_ticks)
                    .unwrap_or_else(|| {
                        seq.frame_rate
                            .frames_to_adobe_ticks(
                                clip.end_frame.max(clip.start_frame.max(0).saturating_add(1)),
                            )
                            .max(eff_start_ticks.saturating_add(1))
                    });
                let exact_start = tc_offset as f64
                    + (eff_start_ticks as f64 * seq_fps) / ADOBE_TICKS_PER_SECOND as f64;
                let exact_dur = ((eff_end_ticks - eff_start_ticks) as f64 * seq_fps)
                    / ADOBE_TICKS_PER_SECOND as f64;
                (
                    format_resolve_subframe_val(exact_start),
                    format_resolve_subframe_val(exact_dur.max(1e-4)),
                )
            } else {
                (
                    abs_start.to_string(),
                    clip.duration_frames().max(1).to_string(),
                )
            };
            node = set_child_text(&node, "Name", &xml_escape(&clip.name));
            node = set_child_text(&node, "Start", &start_str);
            node = set_child_text(&node, "Duration", &dur_str);

            let is_multicam_inner = seq.kind == SequenceKind::MulticamClip;
            let is_multicam_ref = container_target.is_some_and(|t| t.is_multicam);
            let mc_has_split_channels = is_multicam_ref
                && clip.link_group_id.as_ref().is_some_and(|lg| {
                    mc_audio_group_counts
                        .get(&(lg.clone(), clip.media_id.clone()))
                        .copied()
                        .unwrap_or(0)
                        > 1
                });
            let pkey_audio = path_key(&clip.media_path, &clip.name);
            let matched_audio_asset = media_index
                .asset_by_id
                .get(clip.media_id.as_str())
                .copied()
                .or_else(|| media_index.asset_by_path.get(&pkey_audio).copied());
            let audio_full_path = matched_audio_asset
                .map(|a| a.path.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(clip.media_path.as_str());
            let audio_full_path_norm = audio_full_path.replace('\\', "/");
            let audio_file_name = Path::new(&audio_full_path_norm)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&clip.name);
            let probed_audio = nle_core::probe_local_audio_layout(audio_full_path);
            let physical_streams = resolve_physical_audio_streams(
                audio_file_name,
                matched_audio_asset.map(|a| a.audio_channels).unwrap_or(2),
                matched_audio_asset
                    .map(|a| a.audio_stream_channels.as_slice())
                    .unwrap_or(&[]),
                probed_audio
                    .as_ref()
                    .map(|p| p.stream_channels.as_slice())
                    .unwrap_or(&[]),
            );
            let is_51_track = !is_multicam_inner && track.audio_channels == 6;
            let is_stereo_track = !is_multicam_inner && matches!(track.audio_channels, 0 | 2);
            let is_adaptive_track =
                !is_multicam_inner && track.audio_channels > 2 && !is_51_track;
            let is_discrete_multi_mono =
                physical_streams.len() > 1 && physical_streams.iter().all(|&c| c == 1);
            let vat_hex = if is_multicam_inner {
                let ch = track.audio_channels.max(1);
                adaptive_channel_mapping(ch, is_discrete_multi_mono)
            } else if is_multicam_ref
                && (track.audio_channels == 1 || clip.audio_channel > 1 || mc_has_split_channels)
            {
                mono_channel_mapping(clip.audio_channel.max(1))
            } else if !is_multicam_ref && !clip.audio_source_channels.is_empty() {
                let norm_ch =
                    normalize_clip_source_channels(&clip.audio_source_channels, &physical_streams);
                explicit_channel_mapping(&norm_ch)
            } else if is_51_track {
                let stream_1based = matched_audio_asset
                    .and_then(|a| {
                        a.audio_track_mappings
                            .iter()
                            .find(|m| m.enabled && m.channels == 6)
                            .and_then(|m| m.source_channels.first().map(|&(st, _)| st))
                    })
                    .unwrap_or(1);
                surround_51_channel_mapping(stream_1based)
            } else if is_adaptive_track {
                adaptive_channel_mapping(track.audio_channels.min(32), is_discrete_multi_mono)
            } else if is_stereo_track {
                let total_src_ch: u32 = physical_streams.iter().sum();
                if total_src_ch == 1 {
                    // A mono source asset placed on a Stereo track must use Mono VirtualAudioTrackBA
                    // so Resolve plays it centered in both L+R instead of Left-only.
                    mono_channel_mapping(1)
                } else if physical_streams.len() > 1 {
                    let ch_l = clip.audio_channel.max(1);
                    let norm_ch = normalize_clip_source_channels(
                        &[(1, ch_l), (1, ch_l + 1)],
                        &physical_streams,
                    );
                    explicit_channel_mapping(&norm_ch)
                } else {
                    stereo_channel_mapping(clip.audio_channel.max(1))
                }
            } else if is_discrete_multi_mono {
                mono_stream_channel_mapping(clip.audio_channel.max(1))
            } else if physical_streams.len() > 1 {
                let norm_ch = normalize_clip_source_channels(
                    &[(1, clip.audio_channel.max(1))],
                    &physical_streams,
                );
                explicit_channel_mapping(&norm_ch)
            } else {
                mono_channel_mapping(clip.audio_channel.max(1))
            };
            node = set_child_text(&node, "VirtualAudioTrackBA", &vat_hex);

            let signed_speed = if clip.reversed && clip.speed_percent > 0.0 {
                -clip.speed_percent
            } else {
                clip.speed_percent
            };
            let is_freeze = signed_speed.is_finite() && signed_speed.abs() < 1e-6;
            let ramp_timemap = if clip.speed_keyframes.len() > 2 {
                build_speed_ramp_timemap(&clip.speed_keyframes)
            } else {
                None
            };
            let is_reversed = clip.reversed || (signed_speed.is_finite() && signed_speed < 0.0);
            let source_in = if is_freeze || ramp_timemap.is_some() {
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
            if container_target.is_some() {
                node = set_child_text(&node, "IsForceConformed", "true");
            }
            let mut fps_bytes = Vec::with_capacity(16);
            fps_bytes.extend_from_slice(&src_fps.to_le_bytes());
            fps_bytes.extend_from_slice(&[0u8; 8]);
            node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));

            let timemap = if let Some(ramp) = ramp_timemap {
                ramp
            } else if is_freeze {
                let hold_sec = clip
                    .source_in_ticks
                    .filter(|&t| t >= 0)
                    .map(|t| t as f64 / ADOBE_TICKS_PER_SECOND as f64)
                    .unwrap_or_else(|| clip.source_in_frame.max(0) as f64 / src_fps.max(1.0));
                build_freeze_timemap(hold_sec)
            } else {
                build_media_timemap(asset_dur, src_fps, signed_speed, true)
            };
            node = set_child_text(&node, "MediaTimemapBA", &timemap);
            let resolve_in_frame = source_in
                .split('|')
                .next()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(clip.source_in_frame.max(0));
            let audio_fx_hex = build_audio_effects_payload(clip, resolve_in_frame, seq_fps);
            node = set_child_text(
                &node,
                "EffectFiltersBA",
                audio_fx_hex.as_deref().unwrap_or(""),
            );

            let sibling_ids: Vec<String> = clip
                .link_group_id
                .as_deref()
                .and_then(|lg| link_groups.get(lg))
                .map(|g| g.iter().filter(|id| **id != clip_db_id).cloned().collect())
                .unwrap_or_default();
            let effective_audio_angle = clip.active_angle.as_deref().or_else(|| {
                container_target
                    .filter(|t| t.is_multicam)
                    .and_then(|t| t.default_audio_angle.as_deref())
            });
            if let Some(fb_hex) = build_clip_fields_blob(&sibling_ids, effective_audio_angle) {
                node = set_child_text(&node, "FieldsBlob", &fb_hex);
            } else {
                node = set_child_text(&node, "FieldsBlob", "");
            }
            if !sibling_ids.is_empty() {
                node = set_child_text(&node, "LinkedItemSync", "744");
            } else {
                node = set_child_text(&node, "LinkedItemSync", "");
            }

            if !clip.enabled {
                let base_flags: u32 = extract_tag_inner(&node, "Flags")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
            }

            push_clip_lockable_blob(clip, &clip_db_id, options, state);

            timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
            state.total_audio_clips += 1;
        }

        for tr in &track.transitions {
            if let Some((tr_xml, approximated)) =
                build_resolve_transition_xml(tr, &track.clips, tc_offset, true)
            {
                if approximated {
                    state.messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "TRANSITION_APPROX".into(),
                        sequence: Some(seq.name.clone()),
                        clip: None,
                        message: format!(
                            "Audio transition '{}' has no direct Resolve match; approximated as Cross Fade +3DB.",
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
            &scaffolds.atrack_tpl,
            track,
            &items_xml,
            true,
            is_multicam_seq,
        );
        audio_tracks_xml.push_str("<Element>");
        audio_tracks_xml.push_str(&track_xml);
        audio_tracks_xml.push_str("</Element>");
    }

    Ok(audio_tracks_xml)
}

/// Assemble MediaPool container:
/// - `SequenceKind::CompoundClip` -> `<Sm2MpCompoundClip>` (SequenceType=1)
/// - `SequenceKind::MulticamClip` -> `<Sm2MpMulticamClip>` (SequenceType=2)
/// - `SequenceKind::Timeline`     -> `<Sm2MpTimelineClip>` (added to TimelineHandles)
#[allow(clippy::too_many_arguments)]
fn build_sequence_mp_clip_xml(
    seq: &Sequence,
    sids: &SeqResolveIds,
    effective_audio_tracks: &[Track],
    scaffolds: &TemplateScaffolds,
    defaults: &ProjectDefaults,
    tc_offset: i64,
    seq_fps: f64,
    state: &mut WriterState,
) -> NleResult<String> {
    let supports_df = seq.frame_rate.is_ntsc() && matches!(seq.frame_rate.timebase(), 30 | 60);
    let mut fr_hex_bytes = Vec::with_capacity(16);
    fr_hex_bytes.extend_from_slice(&seq_fps.to_le_bytes());
    let df_u64: u64 = if supports_df && seq.drop_frame().unwrap_or(true) {
        1
    } else {
        0
    };
    fr_hex_bytes.extend_from_slice(&df_u64.to_be_bytes());
    let fr_hex = hex_encode(&fr_hex_bytes);

    let mut res_bytes = Vec::with_capacity(16);
    res_bytes.extend_from_slice(&(seq.width as u64).to_be_bytes());
    res_bytes.extend_from_slice(&(seq.height as u64).to_be_bytes());
    let res_hex = hex_encode(&res_bytes);

    let start_sec = tc_offset as f64 / seq_fps.max(1.0);
    let dur_sec = seq.computed_duration_frames().max(0) as f64 / seq_fps.max(1.0);
    let mut ext_bytes = Vec::with_capacity(16);
    ext_bytes.extend_from_slice(&start_sec.to_le_bytes());
    ext_bytes.extend_from_slice(&dur_sec.to_le_bytes());
    let ext_hex = hex_encode(&ext_bytes);

    if matches!(
        seq.kind,
        SequenceKind::CompoundClip | SequenceKind::MulticamClip
    ) {
        let tag = if seq.kind == SequenceKind::CompoundClip {
            "Sm2MpCompoundClip"
        } else {
            "Sm2MpMulticamClip"
        };
        let seq_type_code: i32 = if seq.kind == SequenceKind::CompoundClip {
            1
        } else {
            2
        };
        let escaped_seq_name = xml_escape(&seq.name);
        let seq_blob_entries = vec![
            (
                "SequenceType".into(),
                2u32,
                seq_type_code.to_be_bytes().to_vec(),
            ),
            ("SeqRef".into(), 10u32, encode_utf16be(&sids.container_id)),
            ("IsRenderCacheBAVersioned".into(), 1u32, vec![1u8]),
        ];
        let seq_blob_hex = hex_encode(&encode_keyed_fields(&seq_blob_entries));

        let vm_entries = vec![
            (
                "UniqueId".into(),
                10u32,
                encode_utf16be(&Uuid::new_v4().to_string()),
            ),
            ("DbType".into(), 10u32, encode_utf16be("BtVideoMetadata")),
        ];
        let vm_hex = hex_encode(&encode_keyed_fields(&vm_entries));
        let ptzr_id = Uuid::new_v4().to_string();
        let num_audio_ch = if seq.kind == SequenceKind::MulticamClip {
            effective_audio_tracks
                .iter()
                .map(|t| t.audio_channels)
                .max()
                .unwrap_or(2)
                .clamp(2, 16)
        } else {
            (effective_audio_tracks.len().max(2) as u32).min(16)
        };

        return Ok(format!(
            "<{tag} DbId=\"{mp_clip_id}\">\
             <FieldsBlob/>\
             <Name>{escaped_seq_name}</Name>\
             <MpFolder>{master_folder_id}</MpFolder>\
             <UniqueMediaPoolItemId>{unique_mp_id}</UniqueMediaPoolItemId>\
             <MarkIn/><MarkInVideo/><MarkInAudio/><MarkOut/><MarkOutVideo/><MarkOutAudio/>\
             <CurPlayheadPosition/><PinsBA/><VirtualAudioTracksBA/><MatteVec/>\
             <AudioSource>AUDIO_SOURCE_EMBEDDED</AudioSource>\
             <PTZRPreset><SmPTZRPreset DbId=\"{ptzr_id}\"><FieldsBlob/><Name/><ID>100</ID><IsCustom>true</IsCustom><Producer>Producer@Resolve</Producer><Presets>7b7d</Presets></SmPTZRPreset></PTZRPreset>\
             <PTZRPresetType>0</PTZRPresetType>\
             <SlateTC>-68719476737</SlateTC>\
             <Sequence>\
              <Sm2Sequence DbId=\"{seq_db_id}\">\
               <FieldsBlob>{seq_blob_hex}</FieldsBlob>\
               <UniqueSequenceId>{unique_seq_id}</UniqueSequenceId>\
               <MediaExtents>{ext_hex}</MediaExtents>\
               <FrameRate>{fr_hex}</FrameRate>\
               <Resolution>{res_hex}</Resolution>\
               <VideoTrackVec/><AudioTrackVec/>\
               <Parent>{mp_clip_id}</Parent>\
               <LastChangedTime>0</LastChangedTime>\
               <RenderCacheBA>00000024789c6366606420040000b20005</RenderCacheBA>\
               <AuxRenderCacheBA>00000024789c6366606420040000b20005</AuxRenderCacheBA>\
               <UIElementsState/>\
               <NumOutputAudioChannels>{num_audio_ch}</NumOutputAudioChannels>\
               <OutputAudioGain>0</OutputAudioGain>\
               <PinsBA/><ImportExportMetadataBA/><LockSysId/><DbSavedTime>0</DbSavedTime>\
              </Sm2Sequence>\
             </Sequence>\
             <VideoMetadata>{vm_hex}</VideoMetadata>\
             <MediaMetadata/>\
            </{tag}>",
            mp_clip_id = sids.mp_clip_id,
            master_folder_id = scaffolds.template_master_folder_id,
            unique_mp_id = sids.unique_mp_id,
            seq_db_id = sids.seq_db_id,
            unique_seq_id = sids.unique_seq_id,
        ));
    }

    let mut tl_block = scaffolds.mp_timeline_template.clone();
    tl_block = replace_attr_first(&tl_block, "Sm2MpTimelineClip", "DbId", &sids.mp_clip_id);
    tl_block = set_child_text(&tl_block, "UniqueMediaPoolItemId", &sids.unique_mp_id);
    tl_block = replace_attr_first(&tl_block, "Sm2Timeline", "DbId", &sids.timeline_id);
    tl_block = set_child_text(&tl_block, "MpTimelineClip", &sids.mp_clip_id);
    tl_block = replace_attr_first(&tl_block, "Sm2Sequence", "DbId", &sids.seq_db_id);
    tl_block = set_child_text(&tl_block, "UniqueSequenceId", &sids.unique_seq_id);
    tl_block = set_child_text(&tl_block, "Parent", &sids.timeline_id);

    // Update sequence names
    let escaped_seq_name = xml_escape(&seq.name);
    tl_block = replace_first_child_in_tag(&tl_block, "Sm2Timeline", "Name", &escaped_seq_name);
    tl_block =
        replace_first_child_in_tag(&tl_block, "Sm2MpTimelineClip", "Name", &escaped_seq_name);

    // Update UTF-16BE hex container UUID inside Sm2Sequence FieldsBlob / SequenceContainer ref
    let old_hex = hex_encode(&encode_utf16be(&scaffolds.orig_container_id));
    let new_hex = hex_encode(&encode_utf16be(&sids.container_id));
    tl_block = tl_block.replace(&old_hex, &new_hex);
    // Update UTF-16BE hex MediaRef UUID inside Sm2MpTimelineClip FieldsBlob
    if !scaffolds.orig_mp_tl_clip_id.is_empty() {
        let old_mp_hex = hex_encode(&encode_utf16be(&scaffolds.orig_mp_tl_clip_id));
        let new_mp_hex = hex_encode(&encode_utf16be(&sids.mp_clip_id));
        tl_block = tl_block.replace(&old_mp_hex, &new_mp_hex);
    }
    // Start playhead cleanly at the timeline start timecode instead of template's stale frame
    tl_block = set_child_text(&tl_block, "CurPlayheadPosition", &tc_offset.to_string());

    // Update FrameRate, Resolution, MediaExtents, Marks
    tl_block = set_child_text(&tl_block, "FrameRate", &fr_hex);
    tl_block = set_child_text(&tl_block, "Resolution", &res_hex);
    tl_block = set_child_text(&tl_block, "MediaExtents", &ext_hex);

    let mark_in_str = seq
        .mark_in
        .map(|v| (tc_offset + v.max(0)).to_string())
        .unwrap_or_default();
    let mark_out_str = seq
        .mark_out
        .map(|v| (tc_offset + v - 1).max(0).to_string())
        .unwrap_or_default();
    for kind in ["Audio", "Video"] {
        tl_block = set_child_text(&tl_block, &format!("MarkIn{kind}"), &mark_in_str);
        tl_block = set_child_text(&tl_block, &format!("MarkOut{kind}"), &mark_out_str);
    }

    // Rebuild Fairlight audio model and inject custom SequenceSetup
    let seq_interlaced = seq.is_interlaced();
    let seq_df = seq.drop_frame();
    let needs_custom_setup = seq.width != defaults.width
        || seq.height != defaults.height
        || seq.frame_rate != defaults.fps
        || seq_df != defaults.drop_frame
        || seq_interlaced != defaults.interlaced
        || seq_interlaced
        || (supports_df && seq_df.is_some());
    if (!seq.audio_tracks.is_empty() || !seq.audio_buses.is_empty() || needs_custom_setup)
        && let Some((blob_start, blob_end)) =
            find_first_hex_fields_blob_after_tag(&tl_block, "Sm2Sequence")
    {
        let mut blob_bytes = hex_decode(&tl_block[blob_start..blob_end])?;
        if !seq.audio_tracks.is_empty() || !seq.audio_buses.is_empty() {
            // Order buses so main/root bus is index 0, followed by submixes
            let mut ordered_buses: Vec<&nle_core::AudioBus> = Vec::new();
            for b in &seq.audio_buses {
                if b.is_main || b.parent_bus_id.is_none() {
                    ordered_buses.push(b);
                }
            }
            for b in &seq.audio_buses {
                if !(b.is_main || b.parent_bus_id.is_none()) {
                    ordered_buses.push(b);
                }
            }
            let mut bus_idx_by_id: HashMap<&str, usize> = HashMap::new();
            for (i, b) in ordered_buses.iter().enumerate() {
                bus_idx_by_id.insert(b.id.as_str(), i);
            }
            let bus_specs: Vec<FairlightBusSpec> = ordered_buses
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let parent_idx = b
                        .parent_bus_id
                        .as_deref()
                        .and_then(|pid| bus_idx_by_id.get(pid).copied())
                        .filter(|&p| p != i)
                        .or(if i > 0 && !b.is_main { Some(0) } else { None });
                    FairlightBusSpec {
                        name: b.name.clone(),
                        channels: if b.channels == 0 { 2 } else { b.channels },
                        is_main: b.is_main || parent_idx.is_none(),
                        parent_bus_index: parent_idx,
                    }
                })
                .collect();

            let specs: Vec<FairlightTrackSpec> = seq
                .audio_tracks
                .iter()
                .map(|t| {
                    let bus_index = t
                        .output_bus_id
                        .as_deref()
                        .and_then(|bid| bus_idx_by_id.get(bid).copied())
                        .unwrap_or(0);
                    let extra_bus_indices: Vec<usize> = t
                        .extra_output_bus_ids
                        .iter()
                        .filter_map(|bid| bus_idx_by_id.get(bid.as_str()).copied())
                        .collect();
                    let send_bus_indices: Vec<usize> = t
                        .send_bus_ids
                        .iter()
                        .filter_map(|bid| bus_idx_by_id.get(bid.as_str()).copied())
                        .collect();
                    FairlightTrackSpec {
                        channels: if t.audio_channels == 0 {
                            2
                        } else {
                            t.audio_channels
                        },
                        name: t.name.clone(),
                        enabled: t.enabled && !t.muted,
                        locked: t.locked,
                        bus_index,
                        extra_bus_indices,
                        send_bus_indices,
                    }
                })
                .collect();
            match rebuild_fairlight_track_model(&blob_bytes, &specs, &bus_specs) {
                Ok(rebuilt) => blob_bytes = rebuilt,
                Err(err) => {
                    state.messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "FAIRLIGHT_MODEL".into(),
                        sequence: Some(seq.name.clone()),
                        clip: None,
                        message: format!("Could not rebuild Fairlight strip model: {err}"),
                    });
                }
            }
        }
        if needs_custom_setup && let Ok(mut kfields) = decode_keyed_fields(&blob_bytes) {
            kfields.retain(|(k, _, _)| k != "SequenceSetup");
            let setup_blob = build_sequence_setup_blob(
                seq.width,
                seq.height,
                seq.frame_rate,
                seq_df,
                seq_interlaced,
            );
            let insert_pos = usize::from(!kfields.is_empty());
            kfields.insert(insert_pos, ("SequenceSetup".into(), 12, setup_blob));
            blob_bytes = encode_keyed_fields(&kfields);
        }
        let encoded = hex_encode(&blob_bytes);
        let mut updated =
            String::with_capacity(tl_block.len() - (blob_end - blob_start) + encoded.len());
        updated.push_str(&tl_block[..blob_start]);
        updated.push_str(&encoded);
        updated.push_str(&tl_block[blob_end..]);
        tl_block = updated;
    }

    state.timeline_handles.push(sids.timeline_id.clone());
    state.timeline_handle_seq_ids.push(seq.id.clone());
    Ok(tl_block)
}
