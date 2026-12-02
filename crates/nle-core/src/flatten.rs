use crate::model::{Clip, ClipSourceKind, Project, Sequence, SequenceKind, Track, TrackKind};
use crate::report::{ConversionMessage, Severity};
use crate::time::Rational;
use std::collections::{HashMap, HashSet};

const MAX_FLATTEN_DEPTH: usize = 8;

#[derive(Debug, Clone, Default)]
pub struct FlattenSummary {
    pub clips_flattened: usize,
    pub multicam_clips_flattened: usize,
    pub compound_clips_flattened: usize,
    pub nested_clips_flattened: usize,
    pub helper_sequences_removed: usize,
    pub messages: Vec<ConversionMessage>,
}

/// Flatten nested sequences, compound clips, and multicam cuts across all sequences in `project`
/// into their underlying source media clips.
///
/// - **Multicam clips**: selects the active camera/angle track matching `clip.active_angle`
///   (by track name or 1-based `"Camera N"` index, falling back to track 0) and slices inner
///   clips covering `[clip.source_in_frame, clip.source_out_frame)`.
/// - **Compound clips & nested sequences**: expands all inner tracks of the matching `TrackKind`.
///   Inner track 0 replaces the clip on the parent track; higher layers (`V2+` / `A2+`) are placed
///   onto non-overlapping parent tracks (creating additional tracks as needed).
/// - Nested containers inside containers are expanded recursively up to `MAX_FLATTEN_DEPTH`.
/// - Helper `CompoundClip` / `MulticamClip` sequences that are no longer referenced after
///   flattening are removed (unless the project contains only helper sequences).
pub fn flatten_nested_and_multicam_clips(project: &mut Project) -> FlattenSummary {
    let mut summary = FlattenSummary::default();
    if project.sequences.is_empty() {
        return summary;
    }

    // Fast path: avoid deep-cloning all sequences when no clip references a nested container.
    let has_nested_clips = project.sequences.iter().any(|seq| {
        seq.video_tracks
            .iter()
            .chain(seq.audio_tracks.iter())
            .flat_map(|t| t.clips.iter())
            .any(|c| c.source_kind.is_nested_container())
    });
    if !has_nested_clips {
        return summary;
    }

    // Snapshot original sequences for immutable lookup while mutating target sequences.
    let seq_snapshot: HashMap<String, Sequence> = project
        .sequences
        .iter()
        .map(|s| (s.id.clone(), s.clone()))
        .collect();

    let mut flattened_target_ids: HashSet<String> = HashSet::new();
    let mut next_id_counter = 1usize;

    for seq in &mut project.sequences {
        // Only flatten regular timelines (or helper sequences if no regular timelines exist).
        let seq_name = seq.name.clone();
        let seq_fps = seq.frame_rate;

        flatten_track_set(
            &mut seq.video_tracks,
            TrackKind::Video,
            &seq.id,
            &seq_name,
            seq_fps,
            &seq_snapshot,
            &mut flattened_target_ids,
            &mut next_id_counter,
            &mut summary,
        );
        flatten_track_set(
            &mut seq.audio_tracks,
            TrackKind::Audio,
            &seq.id,
            &seq_name,
            seq_fps,
            &seq_snapshot,
            &mut flattened_target_ids,
            &mut next_id_counter,
            &mut summary,
        );
        seq.duration_frames = seq.computed_duration_frames();
    }

    // Drop helper CompoundClip / MulticamClip sequences that were flattened away,
    // provided at least one regular Timeline remains.
    let has_timeline = project
        .sequences
        .iter()
        .any(|s| s.kind == SequenceKind::Timeline);
    if has_timeline && !flattened_target_ids.is_empty() {
        // Check if anything still references a helper sequence.
        let mut still_referenced: HashSet<String> = HashSet::new();
        for seq in &project.sequences {
            if seq.kind == SequenceKind::Timeline {
                for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                    for clip in &tr.clips {
                        if clip.source_kind.is_nested_container() && !clip.media_id.is_empty() {
                            still_referenced.insert(clip.media_id.clone());
                        }
                    }
                }
            }
        }
        let before = project.sequences.len();
        project.sequences.retain(|s| {
            !(matches!(
                s.kind,
                SequenceKind::CompoundClip | SequenceKind::MulticamClip
            ) && flattened_target_ids.contains(&s.id)
                && !still_referenced.contains(&s.id))
        });
        summary.helper_sequences_removed = before.saturating_sub(project.sequences.len());
    }

    if summary.clips_flattened > 0 {
        summary.messages.push(ConversionMessage {
            severity: Severity::Info,
            code: "FLATTENED_NESTED".into(),
            sequence: None,
            clip: None,
            message: format!(
                "Flattened {} nested/compound/multicam clip(s) ({} multicam, {} compound, {} nested) to source media.",
                summary.clips_flattened,
                summary.multicam_clips_flattened,
                summary.compound_clips_flattened,
                summary.nested_clips_flattened
            ),
        });
    }

    summary
}

#[allow(clippy::too_many_arguments)]
fn flatten_track_set(
    tracks: &mut Vec<Track>,
    kind: TrackKind,
    parent_seq_id: &str,
    parent_seq_name: &str,
    parent_fps: Rational,
    seq_snapshot: &HashMap<String, Sequence>,
    flattened_target_ids: &mut HashSet<String>,
    next_id_counter: &mut usize,
    summary: &mut FlattenSummary,
) {
    // Collect overflow clips destined for upper tracks: (preferred_track_idx, clip, preferred_channels)
    let mut overflow: Vec<(usize, Clip, u32)> = Vec::new();

    for (t_idx, track) in tracks.iter_mut().enumerate() {
        let orig_clips = std::mem::take(&mut track.clips);
        let mut new_clips = Vec::with_capacity(orig_clips.len());

        for clip in orig_clips {
            if !clip.source_kind.is_nested_container() {
                new_clips.push(clip);
                continue;
            }

            let mut visited = HashSet::new();
            visited.insert(parent_seq_id.to_string());

            match expand_container_clip(
                &clip,
                kind,
                parent_fps,
                seq_snapshot,
                &mut visited,
                0,
                next_id_counter,
            ) {
                Ok(layers) => {
                    flattened_target_ids.insert(clip.media_id.clone());
                    summary.clips_flattened += 1;
                    match clip.source_kind {
                        ClipSourceKind::MulticamClip => summary.multicam_clips_flattened += 1,
                        ClipSourceKind::CompoundClip => summary.compound_clips_flattened += 1,
                        ClipSourceKind::NestedSequence => summary.nested_clips_flattened += 1,
                        ClipSourceKind::Media
                        | ClipSourceKind::Title
                        | ClipSourceKind::AdjustmentLayer => {}
                    }
                    for (layer_offset, expanded_clip, ch) in layers {
                        if layer_offset == 0 {
                            new_clips.push(expanded_clip);
                        } else {
                            overflow.push((t_idx + layer_offset, expanded_clip, ch));
                        }
                    }
                }
                Err(reason) => {
                    summary.messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "FLATTEN_UNRESOLVED".into(),
                        sequence: Some(parent_seq_name.to_string()),
                        clip: Some(clip.name.clone()),
                        message: format!(
                            "Could not flatten {} '{}': {reason}",
                            source_kind_label(clip.source_kind),
                            clip.name
                        ),
                    });
                    new_clips.push(clip);
                }
            }
        }

        new_clips.sort_by_key(|c| c.start_frame);
        track.clips = new_clips;
    }

    // Place overflow clips onto non-overlapping tracks, adding tracks if needed.
    for (pref_idx, clip, pref_ch) in overflow {
        let mut idx = pref_idx;
        loop {
            while tracks.len() <= idx {
                let n = tracks.len() + 1;
                tracks.push(Track {
                    index: n,
                    kind,
                    name: if kind == TrackKind::Video {
                        format!("V{n}")
                    } else {
                        format!("A{n}")
                    },
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: if kind == TrackKind::Audio {
                        pref_ch.max(1)
                    } else {
                        0
                    },
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    clips: Vec::new(),
                    transitions: Vec::new(),
                    markers: Vec::new(),
                });
            }
            let overlaps = tracks[idx]
                .clips
                .iter()
                .any(|c| c.start_frame < clip.end_frame && clip.start_frame < c.end_frame);
            if !overlaps {
                tracks[idx].clips.push(clip);
                tracks[idx].clips.sort_by_key(|c| c.start_frame);
                break;
            }
            idx += 1;
        }
    }
}

/// Expand a single nested/compound/multicam clip into `(layer_offset, flat_clip, track_channels)`.
fn expand_container_clip(
    outer: &Clip,
    kind: TrackKind,
    parent_fps: Rational,
    seq_snapshot: &HashMap<String, Sequence>,
    visited: &mut HashSet<String>,
    depth: usize,
    next_id: &mut usize,
) -> Result<Vec<(usize, Clip, u32)>, String> {
    if depth >= MAX_FLATTEN_DEPTH {
        return Err(format!(
            "exceeded maximum nesting depth ({MAX_FLATTEN_DEPTH})"
        ));
    }
    if outer.end_frame <= outer.start_frame {
        return Ok(Vec::new());
    }
    if outer.media_id.is_empty() {
        return Err("missing target sequence reference".into());
    }
    let Some(target_seq) = seq_snapshot.get(&outer.media_id) else {
        return Err(format!(
            "referenced sequence '{}' not found",
            outer.media_id
        ));
    };
    if !visited.insert(target_seq.id.clone()) {
        return Err(format!("cyclic sequence reference '{}'", target_seq.name));
    }

    let inner_tracks: &[Track] = if kind == TrackKind::Video {
        &target_seq.video_tracks
    } else {
        &target_seq.audio_tracks
    };

    if inner_tracks.is_empty() {
        visited.remove(&target_seq.id);
        return Ok(Vec::new());
    }

    // Select which inner tracks to expand:
    // - Multicam video: only the active angle track.
    // - Multicam audio:
    //   * When `outer.active_angle` is set (Resolve/FCP audio-follows-video), pick that angle track.
    //   * When `outer.active_angle` is None (Premiere adaptive multi-channel multicam audio where
    //     each timeline audio clip selects a 1-based channel/track via `outer.audio_channel`),
    //     pick the matching 1-based inner audio track instead of collapsing all tracks to track 0.
    // - Compound / Nested: all inner tracks of this kind.
    let is_multicam = outer.source_kind == ClipSourceKind::MulticamClip
        || target_seq.kind == SequenceKind::MulticamClip;
    let selected_tracks: Vec<(usize, &Track)> = if is_multicam {
        let track_idx = if kind == TrackKind::Audio && outer.active_angle.is_none() {
            let ch_idx = outer.audio_channel.saturating_sub(1) as usize;
            if ch_idx < inner_tracks.len() {
                ch_idx
            } else {
                0
            }
        } else {
            resolve_multicam_angle_index(outer.active_angle.as_deref(), inner_tracks)
        };
        vec![(0, &inner_tracks[track_idx])]
    } else {
        inner_tracks.iter().enumerate().collect()
    };

    let parent_fps_f = parent_fps.as_f64().max(1.0);
    let inner_fps_f = target_seq.frame_rate.as_f64().max(1.0);
    let fps_ratio = inner_fps_f / parent_fps_f;
    let outer_src_fps_f = if outer.source_fps.num > 0 && outer.source_fps.den > 0 {
        outer.source_fps.as_f64().max(1.0)
    } else {
        parent_fps_f
    };
    let outer_src_to_inner = inner_fps_f / outer_src_fps_f;

    let outer_dur_parent = outer.duration_frames().max(1);
    let outer_abs_speed = if outer.speed_percent.is_finite() && outer.speed_percent.abs() > 1e-4 {
        outer.speed_percent.abs() / 100.0
    } else {
        1.0
    };
    let is_freeze = outer.speed_percent.is_finite()
        && outer.speed_percent.abs() < 1e-4
        && outer.speed_keyframes.len() <= 2;

    // Visible window inside `target_seq` in target_seq's frame coordinates (0-based relative to target_seq start).
    // `outer.source_in_frame` / `source_out_frame` are stored in `outer.source_fps` units.
    let win_start_inner = (outer.source_in_frame.max(0) as f64) * outer_src_to_inner;
    let win_span_inner = if is_freeze {
        1.0
    } else if outer.source_out_frame > outer.source_in_frame {
        ((outer.source_out_frame - outer.source_in_frame) as f64) * outer_src_to_inner
    } else {
        (outer_dur_parent as f64) * outer_abs_speed * fps_ratio
    };
    let win_end_inner = win_start_inner + win_span_inner.max(1.0);

    let mut out_layers: Vec<(usize, Clip, u32)> = Vec::new();

    for (layer_idx, inner_track) in selected_tracks {
        if !inner_track.enabled || inner_track.muted {
            continue;
        }
        let ch = inner_track.audio_channels;

        for inner in &inner_track.clips {
            if !inner.enabled {
                continue;
            }
            let ic_start = inner.start_frame as f64;
            let ic_end = inner.end_frame as f64;
            if ic_end <= win_start_inner || ic_start >= win_end_inner {
                continue;
            }

            let overlap_start = ic_start.max(win_start_inner);
            let overlap_end = ic_end.min(win_end_inner);
            if overlap_end - overlap_start < 0.5 {
                continue;
            }

            // Map overlap back to parent timeline frame coordinates.
            let (parent_clip_start, parent_clip_end) = if is_freeze {
                (outer.start_frame, outer.end_frame)
            } else if outer.reversed {
                let rel_from_end_start =
                    (win_end_inner - overlap_end) / (outer_abs_speed * fps_ratio);
                let rel_from_end_end =
                    (win_end_inner - overlap_start) / (outer_abs_speed * fps_ratio);
                (
                    outer.start_frame.saturating_add(rel_from_end_start.round() as i64),
                    outer.start_frame.saturating_add(rel_from_end_end.round() as i64),
                )
            } else {
                let rel_start = (overlap_start - win_start_inner) / (outer_abs_speed * fps_ratio);
                let rel_end = (overlap_end - win_start_inner) / (outer_abs_speed * fps_ratio);
                (
                    outer.start_frame.saturating_add(rel_start.round() as i64),
                    outer.start_frame.saturating_add(rel_end.round() as i64),
                )
            };

            let clipped_start = parent_clip_start.clamp(outer.start_frame, outer.end_frame);
            let clipped_end = parent_clip_end.clamp(clipped_start, outer.end_frame);
            if clipped_end <= clipped_start {
                continue;
            }

            // Trim inner clip's source_in / source_out for the sliced portion.
            let trim_head_inner = (overlap_start - ic_start).max(0.0);
            let trim_tail_inner = (ic_end - overlap_end).max(0.0);
            let inner_is_freeze = inner.speed_percent.is_finite()
                && inner.speed_percent.abs() < 1e-4
                && inner.speed_keyframes.len() <= 2;
            let inner_speed_abs = if inner_is_freeze {
                0.0
            } else if inner.speed_percent.is_finite() && inner.speed_percent.abs() > 1e-4 {
                inner.speed_percent.abs() / 100.0
            } else {
                1.0
            };
            let src_fps_ratio = inner.source_fps.as_f64().max(1.0) / inner_fps_f;

            let (new_src_in, new_src_out) = if inner_is_freeze {
                let s_in = inner.source_in_frame.max(0);
                (s_in, s_in + 1)
            } else if inner.reversed {
                let trim_src_from_out =
                    (trim_head_inner * inner_speed_abs * src_fps_ratio).round() as i64;
                let trim_src_from_in =
                    (trim_tail_inner * inner_speed_abs * src_fps_ratio).round() as i64;
                let s_in = (inner.source_in_frame + trim_src_from_in).max(0);
                let s_out = (inner.source_out_frame - trim_src_from_out).max(s_in + 1);
                (s_in, s_out)
            } else {
                let trim_src_head =
                    (trim_head_inner * inner_speed_abs * src_fps_ratio).round() as i64;
                let span_src = ((overlap_end - overlap_start) * inner_speed_abs * src_fps_ratio)
                    .round()
                    .max(1.0) as i64;
                let s_in = (inner.source_in_frame + trim_src_head).max(0);
                (s_in, s_in + span_src)
            };

            let composed_reversed = inner.reversed ^ outer.reversed;
            let composed_speed_mag = if is_freeze || inner_is_freeze {
                0.0
            } else {
                (inner.speed_percent.abs() * outer_abs_speed).clamp(0.1, 10_000.0)
            };
            let composed_speed = if composed_reversed && composed_speed_mag > 0.0 {
                -composed_speed_mag
            } else {
                composed_speed_mag
            };

            let composed_opacity =
                ((inner.opacity / 100.0) * (outer.opacity / 100.0) * 100.0).clamp(0.0, 100.0);

            let inner_t_start = trim_head_inner / inner_fps_f;
            let inner_t_end = ((overlap_end - ic_start).max(1.0)) / inner_fps_f;
            let needs_inner_remap = trim_head_inner > 0.5
                || trim_tail_inner > 0.5
                || (outer_abs_speed - 1.0).abs() > 1e-4
                || outer.reversed;
            let outer_t_start = ((clipped_start - outer.start_frame).max(0) as f64) / parent_fps_f;
            let flat_dur_sec = ((clipped_end - clipped_start).max(1) as f64) / parent_fps_f;
            let outer_t_end = outer_t_start + flat_dur_sec;
            let needs_outer_remap = clipped_start > outer.start_frame || clipped_end < outer.end_frame;

            let mut inner_motion = inner.motion.clone();
            if needs_inner_remap {
                remap_motion_keyframes(
                    &mut inner_motion,
                    inner_t_start,
                    inner_t_end,
                    outer_abs_speed,
                    outer.reversed,
                );
            }
            let mut outer_motion = outer.motion.clone();
            if needs_outer_remap {
                remap_motion_keyframes(&mut outer_motion, outer_t_start, outer_t_end, 1.0, false);
            }

            // Compose inner & outer Motion transforms multiplicatively in pixel-native scale space.
            let composed_motion = if inner_motion.is_identity() {
                outer_motion
            } else if outer_motion.is_identity() {
                inner_motion
            } else {
                let mut m = inner_motion;
                let sx_mul = outer_motion.scale / 100.0;
                let sy_mul = outer_motion.scale_y.unwrap_or(outer_motion.scale) / 100.0;
                m.scale *= sx_mul;
                if let Some(sy) = m.scale_y.as_mut() {
                    *sy *= sy_mul;
                } else if (sx_mul - sy_mul).abs() > 1e-4 {
                    m.scale_y = Some(inner.motion.scale * sy_mul);
                }
                for kf in &mut m.scale_keyframes {
                    kf.value *= sx_mul;
                }
                for kf in &mut m.scale_y_keyframes {
                    kf.value *= sy_mul;
                }
                for kf in &mut m.position_keyframes {
                    kf.x += outer_motion.position_x;
                    kf.y += outer_motion.position_y;
                }
                for kf in &mut m.rotation_keyframes {
                    kf.value += outer_motion.rotation;
                }
                m.position_x += outer_motion.position_x;
                m.position_y += outer_motion.position_y;
                m.rotation += outer_motion.rotation;
                m.flip_h ^= outer_motion.flip_h;
                m.flip_v ^= outer_motion.flip_v;
                m
            };

            let mut composed_effects = inner.effects.clone();
            if needs_inner_remap {
                for fx in &mut composed_effects {
                    for mask in &mut fx.masks {
                        remap_mask_keyframes(
                            &mut mask.keyframes,
                            inner_t_start,
                            inner_t_end,
                            outer_abs_speed,
                            outer.reversed,
                        );
                    }
                }
            }
            for fx in &outer.effects {
                let mut f = fx.clone();
                if needs_outer_remap {
                    for mask in &mut f.masks {
                        remap_mask_keyframes(
                            &mut mask.keyframes,
                            outer_t_start,
                            outer_t_end,
                            1.0,
                            false,
                        );
                    }
                }
                composed_effects.push(f);
            }

            let mut composed_lumetri = inner.lumetri_effects.clone();
            if needs_inner_remap {
                for lum in &mut composed_lumetri {
                    for mask in &mut lum.masks {
                        remap_mask_keyframes(
                            &mut mask.keyframes,
                            inner_t_start,
                            inner_t_end,
                            outer_abs_speed,
                            outer.reversed,
                        );
                    }
                }
            }
            let base_order = composed_lumetri.len();
            for (i, lum) in outer.lumetri_effects.iter().enumerate() {
                let mut l = lum.clone();
                l.order = base_order + i;
                if needs_outer_remap {
                    for mask in &mut l.masks {
                        remap_mask_keyframes(
                            &mut mask.keyframes,
                            outer_t_start,
                            outer_t_end,
                            1.0,
                            false,
                        );
                    }
                }
                composed_lumetri.push(l);
            }

            let mut composed_markers = inner.markers.clone();
            composed_markers.extend(outer.markers.iter().cloned());

            let cid = format!("flat-{}-{}", inner.id, *next_id);
            *next_id += 1;

            let mut flat = inner.clone();
            flat.id = cid;
            flat.start_frame = clipped_start;
            flat.end_frame = clipped_end;
            flat.source_in_frame = new_src_in;
            flat.source_out_frame = new_src_out;
            flat.source_in_ticks = None;
            flat.source_out_ticks = None;
            flat.speed_percent = composed_speed;
            flat.reversed = composed_reversed;
            if is_freeze {
                flat.speed_keyframes.clear();
            } else if inner.speed_keyframes.len() >= 2 && needs_inner_remap {
                let slice_dur_inner = (overlap_end - overlap_start).max(1.0) / inner_fps_f;
                if let Some(sliced) =
                    crate::slice_speed_curve(&inner.speed_keyframes, inner_t_start, slice_dur_inner)
                {
                    let inner_src_fps_f = inner.source_fps.as_f64().max(1.0);
                    if let Some(hold_sec) = sliced.freeze_hold_sec {
                        let h = (hold_sec.max(0.0) * inner_src_fps_f).round() as i64;
                        flat.source_in_frame = h;
                        flat.source_out_frame = h.saturating_add(1);
                        flat.speed_percent = 0.0;
                        flat.reversed = false;
                        flat.speed_keyframes.clear();
                    } else {
                        let s_in = (sliced.source_min_sec.max(0.0) * inner_src_fps_f).round() as i64;
                        let s_out = ((sliced
                            .source_max_sec
                            .max(sliced.source_min_sec)
                            * inner_src_fps_f)
                            .round() as i64)
                            .max(s_in.saturating_add(1));
                        flat.source_in_frame = s_in;
                        flat.source_out_frame = s_out;
                        let sliced_rev = sliced.reversed ^ outer.reversed;
                        let sliced_mag =
                            (sliced.speed_percent.abs() * outer_abs_speed).clamp(0.1, 10_000.0);
                        flat.reversed = sliced_rev;
                        flat.speed_percent = if sliced_rev { -sliced_mag } else { sliced_mag };

                        let mut remapped_kfs = sliced.speed_keyframes;
                        if (outer_abs_speed - 1.0).abs() > 1e-4 {
                            for kf in &mut remapped_kfs {
                                kf.timeline_sec /= outer_abs_speed;
                                kf.ease_in_sec /= outer_abs_speed;
                                kf.ease_out_sec /= outer_abs_speed;
                            }
                        }
                        if outer.reversed && !remapped_kfs.is_empty() {
                            let total_t = slice_dur_inner / outer_abs_speed;
                            for kf in &mut remapped_kfs {
                                kf.timeline_sec = (total_t - kf.timeline_sec).max(0.0);
                                std::mem::swap(&mut kf.ease_in_sec, &mut kf.ease_out_sec);
                            }
                            remapped_kfs.reverse();
                        }
                        flat.speed_keyframes = remapped_kfs;
                    }
                }
            }
            flat.enabled = outer.enabled && inner.enabled;
            flat.opacity = composed_opacity;
            flat.volume_db =
                (inner.volume_db + outer.volume_db).clamp(crate::AUDIO_SILENCE_DB, 24.0);
            flat.pan = (inner.pan + outer.pan).clamp(-100.0, 100.0);
            flat.pitch_semitones =
                (inner.pitch_semitones + outer.pitch_semitones).clamp(-24.0, 24.0);
            if needs_inner_remap {
                remap_scalar_keyframes(
                    &mut flat.opacity_keyframes,
                    inner_t_start,
                    inner_t_end,
                    outer_abs_speed,
                    outer.reversed,
                );
                if flat.opacity_keyframes.len() == 1 {
                    flat.opacity = (flat.opacity_keyframes[0].value * (outer.opacity / 100.0))
                        .clamp(0.0, 100.0);
                    flat.opacity_keyframes.clear();
                }
                remap_scalar_keyframes(
                    &mut flat.volume_keyframes,
                    inner_t_start,
                    inner_t_end,
                    outer_abs_speed,
                    outer.reversed,
                );
                if flat.volume_keyframes.len() == 1 {
                    flat.volume_db = (flat.volume_keyframes[0].value + outer.volume_db)
                        .clamp(crate::AUDIO_SILENCE_DB, 24.0);
                    flat.volume_keyframes.clear();
                }
                remap_scalar_keyframes(
                    &mut flat.pan_keyframes,
                    inner_t_start,
                    inner_t_end,
                    outer_abs_speed,
                    outer.reversed,
                );
                if flat.pan_keyframes.len() == 1 {
                    flat.pan = (flat.pan_keyframes[0].value + outer.pan).clamp(-100.0, 100.0);
                    flat.pan_keyframes.clear();
                }
            }
            // Fold static outer opacity / volume / pan onto remaining inner keyframe curves
            if !flat.opacity_keyframes.is_empty() && (outer.opacity - 100.0).abs() > 1e-4 {
                let factor = outer.opacity / 100.0;
                for kf in &mut flat.opacity_keyframes {
                    kf.value = (kf.value * factor).clamp(0.0, 100.0);
                }
            }
            if !flat.volume_keyframes.is_empty() && outer.volume_db.abs() > 1e-4 {
                for kf in &mut flat.volume_keyframes {
                    kf.value = (kf.value + outer.volume_db).clamp(crate::AUDIO_SILENCE_DB, 24.0);
                }
            }
            if !flat.pan_keyframes.is_empty() && outer.pan.abs() > 1e-4 {
                for kf in &mut flat.pan_keyframes {
                    kf.value = (kf.value + outer.pan).clamp(-100.0, 100.0);
                }
            }
            let fade_scale = (outer_abs_speed * fps_ratio).max(1e-4);
            let mut fade_in = if trim_head_inner > 0.5 {
                (flat.fade_in_frames - trim_head_inner.round() as i64).max(0)
            } else {
                flat.fade_in_frames
            };
            let mut fade_out = if trim_tail_inner > 0.5 {
                (flat.fade_out_frames - trim_tail_inner.round() as i64).max(0)
            } else {
                flat.fade_out_frames
            };
            fade_in = ((fade_in as f64) / fade_scale).round().max(0.0) as i64;
            fade_out = ((fade_out as f64) / fade_scale).round().max(0.0) as i64;
            if outer.reversed {
                std::mem::swap(&mut fade_in, &mut fade_out);
            }
            flat.fade_in_frames = fade_in;
            flat.fade_out_frames = fade_out;
            if flat.blend_mode.is_normal() && !outer.blend_mode.is_normal() {
                flat.blend_mode = outer.blend_mode;
            }
            if kind == TrackKind::Audio
                && is_multicam
                && outer.active_angle.is_some()
                && outer.audio_channel > 1
                && flat.audio_channel <= 1
            {
                flat.audio_channel = outer.audio_channel;
            }
            flat.motion = composed_motion;
            flat.effects = composed_effects;
            flat.lumetri_effects = composed_lumetri;
            flat.markers = composed_markers;
            if outer.label_preset_index.is_some() && flat.label_preset_index.is_none() {
                flat.label_preset_index = outer.label_preset_index;
                flat.label_name = outer.label_name.clone();
            }
            // Carry outer link group for single-layer expansions (e.g. multicam V+A pairs).
            if layer_idx == 0 && outer.link_group_id.is_some() {
                flat.link_group_id = outer.link_group_id.clone();
            }

            // Recursively expand if the inner clip is itself nested/compound/multicam.
            if flat.source_kind.is_nested_container() {
                match expand_container_clip(
                    &flat,
                    kind,
                    parent_fps,
                    seq_snapshot,
                    visited,
                    depth + 1,
                    next_id,
                ) {
                    Ok(nested_layers) => {
                        for (sub_layer, sub_clip, sub_ch) in nested_layers {
                            out_layers.push((layer_idx + sub_layer, sub_clip, sub_ch));
                        }
                    }
                    Err(_) => {
                        out_layers.push((layer_idx, flat, ch));
                    }
                }
            } else {
                out_layers.push((layer_idx, flat, ch));
            }
        }
    }

    visited.remove(&target_seq.id);

    // Rebase layer offsets when leading inner tracks were empty (e.g. a nested sequence whose
    // sole clip sits on V2 with V1 empty) so the flattened clip replaces the nested clip on
    // the parent track rather than leaving a gap and spilling onto an extra upper track.
    if let Some(min_layer) = out_layers.iter().map(|(l, _, _)| *l).min()
        && min_layer > 0
    {
        for (l, clip, _) in &mut out_layers {
            *l -= min_layer;
            if *l == 0 && outer.link_group_id.is_some() {
                clip.link_group_id = outer.link_group_id.clone();
            }
        }
    }

    Ok(out_layers)
}

fn resolve_multicam_angle_index(active_angle: Option<&str>, tracks: &[Track]) -> usize {
    let Some(angle) = active_angle.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    let lower = angle.to_ascii_lowercase();

    // 1. Exact track name match (case-insensitive)
    if let Some(pos) = tracks
        .iter()
        .position(|t| t.name.trim().to_ascii_lowercase() == lower)
    {
        return pos;
    }

    // 2. Numeric suffix ("Camera 2", "Cam 3", "Angle 2", "V2", "2")
    let digits: String = angle
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if let Ok(num) = digits.parse::<usize>()
        && num >= 1
        && num <= tracks.len()
    {
        return num - 1;
    }

    0
}

fn remap_motion_keyframes(
    motion: &mut crate::MotionTransform,
    t_start: f64,
    t_end: f64,
    speed: f64,
    reversed: bool,
) {
    remap_point_keyframes(&mut motion.position_keyframes, t_start, t_end, speed, reversed);
    if motion.position_keyframes.len() == 1 {
        motion.position_x = motion.position_keyframes[0].x;
        motion.position_y = motion.position_keyframes[0].y;
        motion.position_keyframes.clear();
    }
    remap_scalar_keyframes(&mut motion.scale_keyframes, t_start, t_end, speed, reversed);
    if motion.scale_keyframes.len() == 1 {
        motion.scale = motion.scale_keyframes[0].value;
        motion.scale_keyframes.clear();
    }
    remap_scalar_keyframes(&mut motion.scale_y_keyframes, t_start, t_end, speed, reversed);
    if motion.scale_y_keyframes.len() == 1 {
        motion.scale_y = Some(motion.scale_y_keyframes[0].value);
        motion.scale_y_keyframes.clear();
    }
    remap_scalar_keyframes(&mut motion.rotation_keyframes, t_start, t_end, speed, reversed);
    if motion.rotation_keyframes.len() == 1 {
        motion.rotation = motion.rotation_keyframes[0].value;
        motion.rotation_keyframes.clear();
    }
    remap_point_keyframes(&mut motion.anchor_keyframes, t_start, t_end, speed, reversed);
    if motion.anchor_keyframes.len() == 1 {
        motion.anchor_x = motion.anchor_keyframes[0].x;
        motion.anchor_y = motion.anchor_keyframes[0].y;
        motion.anchor_keyframes.clear();
    }
    remap_scalar_keyframes(&mut motion.crop_left_keyframes, t_start, t_end, speed, reversed);
    if motion.crop_left_keyframes.len() == 1 {
        motion.crop_left = motion.crop_left_keyframes[0].value;
        motion.crop_left_keyframes.clear();
    }
    remap_scalar_keyframes(&mut motion.crop_right_keyframes, t_start, t_end, speed, reversed);
    if motion.crop_right_keyframes.len() == 1 {
        motion.crop_right = motion.crop_right_keyframes[0].value;
        motion.crop_right_keyframes.clear();
    }
    remap_scalar_keyframes(&mut motion.crop_top_keyframes, t_start, t_end, speed, reversed);
    if motion.crop_top_keyframes.len() == 1 {
        motion.crop_top = motion.crop_top_keyframes[0].value;
        motion.crop_top_keyframes.clear();
    }
    remap_scalar_keyframes(&mut motion.crop_bottom_keyframes, t_start, t_end, speed, reversed);
    if motion.crop_bottom_keyframes.len() == 1 {
        motion.crop_bottom = motion.crop_bottom_keyframes[0].value;
        motion.crop_bottom_keyframes.clear();
    }
}

fn eval_scalar_at(sorted: &[crate::ScalarKeyframe], t: f64) -> f64 {
    let (Some(first), Some(last)) = (sorted.first(), sorted.last()) else {
        return 0.0;
    };
    if t <= first.time_sec {
        return first.value;
    }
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
}

fn remap_scalar_keyframes(
    kfs: &mut Vec<crate::ScalarKeyframe>,
    t_start: f64,
    t_end: f64,
    speed: f64,
    reversed: bool,
) {
    if kfs.is_empty() || t_end <= t_start {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let spd = speed.max(1e-4);
    let mut sliced: Vec<crate::ScalarKeyframe> = Vec::with_capacity(kfs.len() + 2);
    let has_before = kfs.first().is_some_and(|k| k.time_sec < t_start - 1e-4);
    let has_after = kfs.last().is_some_and(|k| k.time_sec > t_end + 1e-4);
    if has_before {
        sliced.push(crate::ScalarKeyframe {
            time_sec: t_start,
            value: eval_scalar_at(kfs, t_start),
        });
    }
    for kf in kfs.iter() {
        if kf.time_sec >= t_start - 1e-4 && kf.time_sec <= t_end + 1e-4 {
            let mut k = *kf;
            k.time_sec = k.time_sec.clamp(t_start, t_end);
            sliced.push(k);
        }
    }
    if has_after {
        sliced.push(crate::ScalarKeyframe {
            time_sec: t_end,
            value: eval_scalar_at(kfs, t_end),
        });
    }
    if sliced.is_empty() {
        sliced.push(crate::ScalarKeyframe {
            time_sec: t_start,
            value: eval_scalar_at(kfs, t_start),
        });
    }
    for kf in &mut sliced {
        kf.time_sec = if reversed {
            ((t_end - kf.time_sec) / spd).max(0.0)
        } else {
            ((kf.time_sec - t_start) / spd).max(0.0)
        };
    }
    sliced.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    sliced.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-4);
    *kfs = sliced;
}

fn eval_point_at(sorted: &[crate::PointKeyframe], t: f64) -> (f64, f64) {
    if t <= sorted[0].time_sec {
        return (sorted[0].x, sorted[0].y);
    }
    let last = sorted.last().unwrap();
    if t >= last.time_sec {
        return (last.x, last.y);
    }
    for w in sorted.windows(2) {
        if t <= w[1].time_sec {
            let dt = w[1].time_sec - w[0].time_sec;
            if dt.abs() < 1e-9 {
                return (w[1].x, w[1].y);
            }
            let frac = ((t - w[0].time_sec) / dt).clamp(0.0, 1.0);
            return (
                w[0].x + (w[1].x - w[0].x) * frac,
                w[0].y + (w[1].y - w[0].y) * frac,
            );
        }
    }
    (last.x, last.y)
}

fn remap_point_keyframes(
    kfs: &mut Vec<crate::PointKeyframe>,
    t_start: f64,
    t_end: f64,
    speed: f64,
    reversed: bool,
) {
    if kfs.is_empty() || t_end <= t_start {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let spd = speed.max(1e-4);
    let mut sliced: Vec<crate::PointKeyframe> = Vec::with_capacity(kfs.len() + 2);
    let has_before = kfs.first().is_some_and(|k| k.time_sec < t_start - 1e-4);
    let has_after = kfs.last().is_some_and(|k| k.time_sec > t_end + 1e-4);
    if has_before {
        let (x, y) = eval_point_at(kfs, t_start);
        sliced.push(crate::PointKeyframe {
            time_sec: t_start,
            x,
            y,
        });
    }
    for kf in kfs.iter() {
        if kf.time_sec >= t_start - 1e-4 && kf.time_sec <= t_end + 1e-4 {
            let mut k = *kf;
            k.time_sec = k.time_sec.clamp(t_start, t_end);
            sliced.push(k);
        }
    }
    if has_after {
        let (x, y) = eval_point_at(kfs, t_end);
        sliced.push(crate::PointKeyframe {
            time_sec: t_end,
            x,
            y,
        });
    }
    if sliced.is_empty() {
        let (x, y) = eval_point_at(kfs, t_start);
        sliced.push(crate::PointKeyframe {
            time_sec: t_start,
            x,
            y,
        });
    }
    for kf in &mut sliced {
        kf.time_sec = if reversed {
            ((t_end - kf.time_sec) / spd).max(0.0)
        } else {
            ((kf.time_sec - t_start) / spd).max(0.0)
        };
    }
    sliced.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    sliced.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-4);
    *kfs = sliced;
}

fn sample_mask_at(sorted: &[crate::MaskKeyframe], t: f64) -> crate::MaskKeyframe {
    if t <= sorted[0].time_sec {
        let mut out = sorted[0].clone();
        out.time_sec = t;
        return out;
    }
    let last = sorted.last().unwrap();
    if t >= last.time_sec {
        let mut out = last.clone();
        out.time_sec = t;
        return out;
    }
    for w in sorted.windows(2) {
        if t <= w[1].time_sec {
            let dt = w[1].time_sec - w[0].time_sec;
            let frac = if dt.abs() < 1e-9 {
                1.0
            } else {
                ((t - w[0].time_sec) / dt).clamp(0.0, 1.0)
            };
            let nearest = if frac < 0.5 { &w[0] } else { &w[1] };
            let feather = match (w[0].feather, w[1].feather) {
                (Some(f0), Some(f1)) => Some(f0 + (f1 - f0) * frac),
                _ => nearest.feather,
            };
            return crate::MaskKeyframe {
                time_sec: t,
                center_x: w[0].center_x + (w[1].center_x - w[0].center_x) * frac,
                center_y: w[0].center_y + (w[1].center_y - w[0].center_y) * frac,
                radius_x: w[0].radius_x + (w[1].radius_x - w[0].radius_x) * frac,
                radius_y: w[0].radius_y + (w[1].radius_y - w[0].radius_y) * frac,
                rotation_deg: w[0].rotation_deg + (w[1].rotation_deg - w[0].rotation_deg) * frac,
                feather,
                homography: nearest.homography,
            };
        }
    }
    let mut out = last.clone();
    out.time_sec = t;
    out
}

fn remap_mask_keyframes(
    kfs: &mut Vec<crate::MaskKeyframe>,
    t_start: f64,
    t_end: f64,
    speed: f64,
    reversed: bool,
) {
    if kfs.is_empty() || t_end <= t_start {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let spd = speed.max(1e-4);
    let mut sliced: Vec<crate::MaskKeyframe> = Vec::with_capacity(kfs.len() + 2);
    let has_before = kfs.first().is_some_and(|k| k.time_sec < t_start - 1e-4);
    let has_after = kfs.last().is_some_and(|k| k.time_sec > t_end + 1e-4);
    if has_before {
        sliced.push(sample_mask_at(kfs, t_start));
    }
    for kf in kfs.iter() {
        if kf.time_sec >= t_start - 1e-4 && kf.time_sec <= t_end + 1e-4 {
            let mut k = kf.clone();
            k.time_sec = k.time_sec.clamp(t_start, t_end);
            sliced.push(k);
        }
    }
    if has_after {
        sliced.push(sample_mask_at(kfs, t_end));
    }
    if sliced.is_empty() {
        sliced.push(sample_mask_at(kfs, t_start));
    }
    for kf in &mut sliced {
        kf.time_sec = if reversed {
            ((t_end - kf.time_sec) / spd).max(0.0)
        } else {
            ((kf.time_sec - t_start) / spd).max(0.0)
        };
    }
    sliced.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    sliced.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-4);
    *kfs = sliced;
}

fn source_kind_label(kind: ClipSourceKind) -> &'static str {
    match kind {
        ClipSourceKind::Media => "media clip",
        ClipSourceKind::NestedSequence => "nested sequence",
        ClipSourceKind::CompoundClip => "compound clip",
        ClipSourceKind::MulticamClip => "multicam clip",
        ClipSourceKind::Title => "title clip",
        ClipSourceKind::AdjustmentLayer => "adjustment layer",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BlendMode, MediaKind, MotionTransform, RetimeInterpolation};
    use std::collections::BTreeMap;

    fn make_media_clip(
        id: &str,
        name: &str,
        path: &str,
        start: i64,
        end: i64,
        src_in: i64,
        src_out: i64,
    ) -> Clip {
        Clip {
            id: id.into(),
            name: name.into(),
            media_id: id.into(),
            media_path: path.into(),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::Media,
            active_angle: None,
            start_frame: start,
            end_frame: end,
            source_in_frame: src_in,
            source_out_frame: src_out,
            source_in_ticks: None,
            source_out_ticks: None,
            source_fps: Rational::FPS_25,
            source_width: 1920,
            source_height: 1080,
            speed_percent: 100.0,
            reversed: false,
            speed_keyframes: Vec::new(),
            retime_interpolation: RetimeInterpolation::Default,
            enabled: true,
            audio_channel: 0,
            link_group_id: None,
            label_name: None,
            label_preset_index: None,
            motion: MotionTransform::default(),
            opacity: 100.0,
            blend_mode: BlendMode::Normal,
            lumetri_effects: Vec::new(),
            effects: Vec::new(),
            markers: Vec::new(),
            ..Default::default()
        }
    }

    fn make_track(index: usize, name: &str, kind: TrackKind, clips: Vec<Clip>) -> Track {
        Track {
            index,
            kind,
            name: name.into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: if kind == TrackKind::Audio { 2 } else { 0 },
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            clips,
            transitions: Vec::new(),
            markers: Vec::new(),
        }
    }

    #[test]
    fn flattens_multicam_angle_cuts_and_removes_helper_sequence() {
        let mc_seq = Sequence {
            id: "mc-1".into(),
            name: "Multicam_3Cam".into(),
            kind: SequenceKind::MulticamClip,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                make_track(
                    1,
                    "Camera 1",
                    TrackKind::Video,
                    vec![make_media_clip(
                        "cam1",
                        "CamA.mov",
                        "/media/CamA.mov",
                        0,
                        200,
                        10,
                        210,
                    )],
                ),
                make_track(
                    2,
                    "Camera 2",
                    TrackKind::Video,
                    vec![make_media_clip(
                        "cam2",
                        "CamB.mov",
                        "/media/CamB.mov",
                        0,
                        200,
                        50,
                        250,
                    )],
                ),
            ],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut cut1 = make_media_clip("cut1", "MC Cut 1", "", 0, 75, 0, 75);
        cut1.source_kind = ClipSourceKind::MulticamClip;
        cut1.media_id = "mc-1".into();
        cut1.active_angle = Some("Camera 1".into());

        let mut cut2 = make_media_clip("cut2", "MC Cut 2", "", 75, 150, 75, 150);
        cut2.source_kind = ClipSourceKind::MulticamClip;
        cut2.media_id = "mc-1".into();
        cut2.active_angle = Some("Camera 2".into());

        let main_seq = Sequence {
            id: "main".into(),
            name: "Main Edit".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 150,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![cut1, cut2])],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut project = Project {
            sequences: vec![mc_seq, main_seq],
            ..Default::default()
        };

        let summary = flatten_nested_and_multicam_clips(&mut project);
        assert_eq!(summary.clips_flattened, 2);
        assert_eq!(summary.multicam_clips_flattened, 2);
        assert_eq!(summary.helper_sequences_removed, 1);
        assert_eq!(project.sequences.len(), 1);

        let clips = &project.sequences[0].video_tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].source_kind, ClipSourceKind::Media);
        assert_eq!(clips[0].media_path, "/media/CamA.mov");
        assert_eq!((clips[0].start_frame, clips[0].end_frame), (0, 75));
        assert_eq!(
            (clips[0].source_in_frame, clips[0].source_out_frame),
            (10, 85)
        );

        assert_eq!(clips[1].source_kind, ClipSourceKind::Media);
        assert_eq!(clips[1].media_path, "/media/CamB.mov");
        assert_eq!((clips[1].start_frame, clips[1].end_frame), (75, 150));
        assert_eq!(
            (clips[1].source_in_frame, clips[1].source_out_frame),
            (125, 200)
        );
    }

    #[test]
    fn flattens_multilayer_compound_clip_into_multiple_tracks() {
        let comp_seq = Sequence {
            id: "comp-1".into(),
            name: "Logo_Compound".into(),
            kind: SequenceKind::CompoundClip,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                make_track(
                    1,
                    "V1",
                    TrackKind::Video,
                    vec![make_media_clip(
                        "bg",
                        "BG.mov",
                        "/media/BG.mov",
                        0,
                        100,
                        0,
                        100,
                    )],
                ),
                make_track(
                    2,
                    "V2",
                    TrackKind::Video,
                    vec![make_media_clip(
                        "fg",
                        "Logo.png",
                        "/media/Logo.png",
                        20,
                        80,
                        0,
                        60,
                    )],
                ),
            ],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut comp_clip = make_media_clip("c1", "Logo_Compound", "", 50, 120, 10, 80);
        comp_clip.source_kind = ClipSourceKind::CompoundClip;
        comp_clip.media_id = "comp-1".into();
        comp_clip.opacity = 50.0;

        let main_seq = Sequence {
            id: "main".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 120,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![comp_clip])],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut project = Project {
            sequences: vec![comp_seq, main_seq],
            ..Default::default()
        };

        let summary = flatten_nested_and_multicam_clips(&mut project);
        assert_eq!(summary.compound_clips_flattened, 1);
        assert_eq!(project.sequences.len(), 1);
        assert_eq!(project.sequences[0].video_tracks.len(), 2);

        let v1 = &project.sequences[0].video_tracks[0].clips[0];
        assert_eq!(v1.media_path, "/media/BG.mov");
        assert_eq!((v1.start_frame, v1.end_frame), (50, 120));
        assert_eq!((v1.source_in_frame, v1.source_out_frame), (10, 80));
        assert!((v1.opacity - 50.0).abs() < 1e-6);

        let v2 = &project.sequences[0].video_tracks[1].clips[0];
        assert_eq!(v2.media_path, "/media/Logo.png");
        // inner 20..80 sliced against window 10..80 -> offset +10..+70 -> parent 60..120
        assert_eq!((v2.start_frame, v2.end_frame), (60, 120));
        assert!((v2.opacity - 50.0).abs() < 1e-6);
    }

    #[test]
    fn handles_missing_nested_sequence_gracefully() {
        let mut missing = make_media_clip("m1", "MissingNest", "", 0, 50, 0, 50);
        missing.source_kind = ClipSourceKind::NestedSequence;
        missing.media_id = "non-existent".into();

        let main_seq = Sequence {
            id: "main".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![missing])],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut project = Project {
            sequences: vec![main_seq],
            ..Default::default()
        };

        let summary = flatten_nested_and_multicam_clips(&mut project);
        assert_eq!(summary.clips_flattened, 0);
        assert_eq!(summary.messages.len(), 1);
        assert_eq!(summary.messages[0].code, "FLATTEN_UNRESOLVED");
        assert_eq!(project.sequences[0].video_tracks[0].clips.len(), 1);
    }

    #[test]
    fn flattens_premiere_multicam_audio_channels_empty_leading_nest_track_and_nested_scale() {
        let mut a_ch1 = make_media_clip("a1", "FX6.MXF", "/media/FX6.MXF", 0, 200, 0, 200);
        a_ch1.media_kind = MediaKind::Audio;
        a_ch1.audio_channel = 1;
        let mut a_ch5 = make_media_clip("a5", "FX6.MXF", "/media/FX6.MXF", 0, 200, 0, 200);
        a_ch5.media_kind = MediaKind::Audio;
        a_ch5.audio_channel = 5;

        let mc_seq = Sequence {
            id: "mc-1".into(),
            name: "FX6_Multicam".into(),
            kind: SequenceKind::MulticamClip,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_50,
            duration_frames: 200,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(
                1,
                "V1",
                TrackKind::Video,
                vec![make_media_clip("v1", "FX6.MXF", "/media/FX6.MXF", 0, 200, 0, 200)],
            )],
            audio_tracks: vec![
                make_track(1, "A1", TrackKind::Audio, vec![a_ch1]),
                make_track(2, "A2", TrackKind::Audio, Vec::new()),
                make_track(3, "A3", TrackKind::Audio, Vec::new()),
                make_track(4, "A4", TrackKind::Audio, Vec::new()),
                make_track(5, "A5", TrackKind::Audio, vec![a_ch5]),
            ],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        // Nested sequence with empty V1 and scaled clip on V2
        let mut inner_v2 = make_media_clip("nv2", "Face.MOV", "/media/Face.MOV", 0, 100, 0, 100);
        inner_v2.motion.scale = 50.0;
        let nest_seq = Sequence {
            id: "nest-1".into(),
            name: "Nested Sequence 01".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                make_track(1, "V1", TrackKind::Video, Vec::new()),
                make_track(2, "V2", TrackKind::Video, vec![inner_v2]),
            ],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut outer_a1 = make_media_clip("oa1", "FX6_Multicam", "", 0, 100, 0, 100);
        outer_a1.media_kind = MediaKind::Audio;
        outer_a1.source_kind = ClipSourceKind::MulticamClip;
        outer_a1.media_id = "mc-1".into();
        outer_a1.audio_channel = 1;

        let mut outer_a5 = make_media_clip("oa5", "FX6_Multicam", "", 0, 100, 0, 100);
        outer_a5.media_kind = MediaKind::Audio;
        outer_a5.source_kind = ClipSourceKind::MulticamClip;
        outer_a5.media_id = "mc-1".into();
        outer_a5.audio_channel = 5;

        let mut outer_nest = make_media_clip("onest", "Nested Sequence 01", "", 100, 200, 0, 100);
        outer_nest.source_kind = ClipSourceKind::NestedSequence;
        outer_nest.media_id = "nest-1".into();
        outer_nest.motion.scale = 80.0;

        let main_seq = Sequence {
            id: "main".into(),
            name: "Multicam".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 200,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                make_track(1, "V1", TrackKind::Video, Vec::new()),
                make_track(2, "V2", TrackKind::Video, vec![outer_nest]),
            ],
            audio_tracks: vec![
                make_track(1, "A1", TrackKind::Audio, vec![outer_a1]),
                make_track(2, "A5", TrackKind::Audio, vec![outer_a5]),
            ],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut project = Project {
            sequences: vec![mc_seq, nest_seq, main_seq],
            ..Default::default()
        };

        flatten_nested_and_multicam_clips(&mut project);
        let main = project
            .sequences
            .iter()
            .find(|s| s.name == "Multicam")
            .expect("main seq");
        // Empty leading V1 inside Nested Sequence 01 rebases V2 directly onto parent V2 (no V3 spill)
        assert_eq!(main.video_tracks.len(), 2);
        let flat_v2 = &main.video_tracks[1].clips[0];
        assert_eq!(flat_v2.media_path, "/media/Face.MOV");
        // 50% inner * 80% outer = 40%
        assert!((flat_v2.motion.scale - 40.0).abs() < 1e-4);
        // Premiere multicam adaptive audio tracks resolve channel 1 -> ch 1 and channel 5 -> ch 5
        assert_eq!(main.audio_tracks[0].clips[0].audio_channel, 1);
        assert_eq!(main.audio_tracks[1].clips[0].audio_channel, 5);
    }

    #[test]
    fn flattens_mixed_fps_head_trimmed_keyframes_and_inner_freeze_accurately() {
        // 50fps inner sequence with an opacity ramp 0->100 over 0..4s (frames 0..200) and a freeze clip
        let mut ramped = make_media_clip("v-ramp", "Ramp.mov", "/media/Ramp.mov", 0, 200, 0, 200);
        ramped.source_fps = Rational::FPS_50;
        ramped.opacity_keyframes = vec![
            crate::ScalarKeyframe {
                time_sec: 0.0,
                value: 0.0,
            },
            crate::ScalarKeyframe {
                time_sec: 4.0,
                value: 100.0,
            },
        ];

        let mut frozen = make_media_clip("v-freeze", "Freeze.mov", "/media/Freeze.mov", 200, 300, 42, 43);
        frozen.source_fps = Rational::FPS_50;
        frozen.speed_percent = 0.0;

        let inner_seq = Sequence {
            id: "inner-50".into(),
            name: "Inner50".into(),
            kind: SequenceKind::CompoundClip,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 300,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![ramped, frozen])],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        // 25fps parent referencing frames 100..250 of the 50fps inner sequence (t=2s..5s)
        let mut outer = Clip {
            id: "outer-1".into(),
            name: "Inner50".into(),
            media_id: "inner-50".into(),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::CompoundClip,
            start_frame: 0,
            end_frame: 75, // 3s at 25fps
            source_in_frame: 100, // 2.0s at 50fps
            source_out_frame: 250, // 5.0s at 50fps
            source_fps: Rational::FPS_50,
            ..Default::default()
        };
        outer.speed_percent = 100.0;

        let parent_seq = Sequence {
            id: "parent-25".into(),
            name: "Parent25".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 75,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer])],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut project = Project {
            sequences: vec![inner_seq, parent_seq],
            ..Default::default()
        };

        flatten_nested_and_multicam_clips(&mut project);
        let parent = project.sequences.iter().find(|s| s.id == "parent-25").unwrap();
        let clips = &parent.video_tracks[0].clips;
        assert_eq!(clips.len(), 2, "expected ramped + freeze clips without double FPS scaling");

        // Ramped clip covers t=2s..4s (parent frames 0..50), so opacity at t=0 must interpolate to 50.0, not snap back to 0.0!
        assert_eq!(clips[0].start_frame, 0);
        assert_eq!(clips[0].end_frame, 50);
        assert!((clips[0].opacity_keyframes[0].time_sec - 0.0).abs() < 1e-4);
        assert!((clips[0].opacity_keyframes[0].value - 50.0).abs() < 1e-3);

        // Freeze clip covers inner frames 200..250 (parent frames 50..75) and must hold source_in_frame == 42
        assert_eq!(clips[1].start_frame, 50);
        assert_eq!(clips[1].end_frame, 75);
        assert_eq!(clips[1].source_in_frame, 42);
        assert_eq!(clips[1].speed_percent, 0.0);
    }

    #[test]
    fn flatten_inverted_outer_range_does_not_panic_and_speed_ramp_slice_updates_source_and_speed() {
        use crate::SpeedKeyframe;

        // Inner clip at 25fps: 0..200f (0s..8s) with a ramp:
        //   0s..4s: 100% (source 0s..4s)
        //   4s..8s: 200% (source 4s..12s)
        // Average speed on the clip is 150%, while slicing 4s..8s falls strictly inside the 200% segment.
        let mut ramp_clip = Clip {
            id: "inner-ramp".into(),
            name: "RampClip".into(),
            media_id: "m1".into(),
            media_path: "/Media/Ramp.mov".into(),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::Media,
            start_frame: 0,
            end_frame: 200,
            source_in_frame: 0,
            source_out_frame: 300,
            source_fps: Rational::FPS_25,
            speed_percent: 150.0,
            speed_keyframes: vec![
                SpeedKeyframe {
                    timeline_sec: 0.0,
                    source_sec: 0.0,
                    ..Default::default()
                },
                SpeedKeyframe {
                    timeline_sec: 4.0,
                    source_sec: 4.0,
                    ..Default::default()
                },
                SpeedKeyframe {
                    timeline_sec: 8.0,
                    source_sec: 12.0,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        ramp_clip.enabled = true;

        let inner_seq = Sequence {
            id: "inner-seq".into(),
            name: "InnerSeq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![ramp_clip])],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        // Outer 1: malformed inverted clip (end_frame < start_frame) must not panic
        let inverted_outer = Clip {
            id: "outer-inverted".into(),
            name: "Inverted".into(),
            media_id: "inner-seq".into(),
            source_kind: ClipSourceKind::NestedSequence,
            start_frame: 50,
            end_frame: 10,
            source_in_frame: 0,
            source_out_frame: 50,
            source_fps: Rational::FPS_25,
            speed_percent: 100.0,
            enabled: true,
            ..Default::default()
        };

        // Outer 2: slices inner 100..200 (4s..8s, the 200% segment -> source 100..300)
        let ramp_slice_outer = Clip {
            id: "outer-slice".into(),
            name: "Slice".into(),
            media_id: "inner-seq".into(),
            source_kind: ClipSourceKind::NestedSequence,
            start_frame: 0,
            end_frame: 100,
            source_in_frame: 100,
            source_out_frame: 200,
            source_fps: Rational::FPS_25,
            speed_percent: 100.0,
            enabled: true,
            ..Default::default()
        };

        let parent_seq = Sequence {
            id: "parent-seq".into(),
            name: "Parent".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(
                1,
                "V1",
                TrackKind::Video,
                vec![inverted_outer, ramp_slice_outer],
            )],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut project = Project {
            sequences: vec![inner_seq, parent_seq],
            ..Default::default()
        };

        flatten_nested_and_multicam_clips(&mut project);
        let parent = project.sequences.iter().find(|s| s.id == "parent-seq").unwrap();
        let clips = &parent.video_tracks[0].clips;
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].source_in_frame, 100, "4s at 25fps = frame 100");
        assert_eq!(clips[0].source_out_frame, 300, "12s at 25fps = frame 300");
        assert!((clips[0].speed_percent - 200.0).abs() < 1e-3);
        assert!(clips[0].speed_keyframes.is_empty());
    }

    #[test]
    fn flatten_syncs_single_keyframe_collapse_and_folds_outer_scalars_into_curves() {
        // Inner video clip has:
        // - opacity ramp 40 -> 80 over 0..4s (trimmed to 2..4s -> 60 -> 80)
        // - scale ramp 100 -> 150 finishing at 1.0s (trimmed to 2..4s -> collapses to 1 kf at 150%!)
        let mut inner_v = make_media_clip("iv", "Shot.mov", "/media/Shot.mov", 0, 100, 0, 100);
        inner_v.opacity = 100.0;
        inner_v.opacity_keyframes = vec![
            crate::ScalarKeyframe {
                time_sec: 0.0,
                value: 40.0,
            },
            crate::ScalarKeyframe {
                time_sec: 4.0,
                value: 80.0,
            },
        ];
        inner_v.motion.scale = 100.0;
        inner_v.motion.scale_keyframes = vec![
            crate::ScalarKeyframe {
                time_sec: 0.0,
                value: 100.0,
            },
            crate::ScalarKeyframe {
                time_sec: 1.0,
                value: 150.0,
            },
        ];

        // Inner audio clip has a volume curve (0 dB -> -6 dB) and pan curve (-20 -> 20) over 0..4s
        let mut inner_a = make_media_clip("ia", "Shot.mov", "/media/Shot.mov", 0, 100, 0, 100);
        inner_a.media_kind = MediaKind::Audio;
        inner_a.volume_keyframes = vec![
            crate::ScalarKeyframe {
                time_sec: 0.0,
                value: 0.0,
            },
            crate::ScalarKeyframe {
                time_sec: 4.0,
                value: -6.0,
            },
        ];
        inner_a.pan_keyframes = vec![
            crate::ScalarKeyframe {
                time_sec: 0.0,
                value: -20.0,
            },
            crate::ScalarKeyframe {
                time_sec: 4.0,
                value: 20.0,
            },
        ];

        let comp_seq = Sequence {
            id: "comp-kf".into(),
            name: "CompKF".into(),
            kind: SequenceKind::CompoundClip,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![inner_v])],
            audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![inner_a])],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        // Trim outer compound to second half (frames 50..100 -> inner 2.0s..4.0s)
        let mut outer_v = make_media_clip("ov", "CompKF", "", 0, 50, 50, 100);
        outer_v.source_kind = ClipSourceKind::CompoundClip;
        outer_v.media_id = "comp-kf".into();
        outer_v.opacity = 50.0;

        let mut outer_a = make_media_clip("oa", "CompKF", "", 0, 50, 50, 100);
        outer_a.media_kind = MediaKind::Audio;
        outer_a.source_kind = ClipSourceKind::CompoundClip;
        outer_a.media_id = "comp-kf".into();
        outer_a.volume_db = -3.0;
        outer_a.pan = 10.0;

        let main_seq = Sequence {
            id: "main-kf".into(),
            name: "MainKF".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer_v])],
            audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![outer_a])],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut proj = Project {
            sequences: vec![comp_seq, main_seq],
            ..Default::default()
        };
        flatten_nested_and_multicam_clips(&mut proj);
        let main = proj.sequences.iter().find(|s| s.id == "main-kf").unwrap();

        let fv = &main.video_tracks[0].clips[0];
        // Scale ramp finished at 1s before trimmed 2..4s window -> collapsed to 1 kf -> synced to static 150%
        assert!(fv.motion.scale_keyframes.is_empty());
        assert!((fv.motion.scale - 150.0).abs() < 1e-4);
        // Inner opacity 2..4s is [60, 80]; outer 50% folds into [30, 40]
        assert_eq!(fv.opacity_keyframes.len(), 2);
        assert!((fv.opacity_keyframes[0].value - 30.0).abs() < 1e-4);
        assert!((fv.opacity_keyframes[1].value - 40.0).abs() < 1e-4);

        let fa = &main.audio_tracks[0].clips[0];
        // Inner volume 2..4s is [-3, -6]; outer -3dB folds into [-6, -9]
        assert_eq!(fa.volume_keyframes.len(), 2);
        assert!((fa.volume_keyframes[0].value - (-6.0)).abs() < 1e-4);
        assert!((fa.volume_keyframes[1].value - (-9.0)).abs() < 1e-4);
        // Inner pan 2..4s is [0, 20]; outer +10 folds into [10, 30]
        assert_eq!(fa.pan_keyframes.len(), 2);
        assert!((fa.pan_keyframes[0].value - 10.0).abs() < 1e-4);
        assert!((fa.pan_keyframes[1].value - 30.0).abs() < 1e-4);
    }
}
