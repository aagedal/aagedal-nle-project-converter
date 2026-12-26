use crate::model::{Clip, ClipSourceKind, Project, Sequence, SequenceKind, Track, TrackKind};
use crate::report::{ConversionMessage, Severity};
use crate::time::Rational;
use std::collections::{HashMap, HashSet};

const MAX_FLATTEN_DEPTH: usize = 8;
const MAX_FLATTENED_CLIPS_PER_SEQUENCE: usize = 50_000;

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
        let seq_w = seq.width;
        let seq_h = seq.height;

        let mut remaining_budget = MAX_FLATTENED_CLIPS_PER_SEQUENCE;

        flatten_track_set(
            &mut seq.video_tracks,
            TrackKind::Video,
            &seq.id,
            &seq_name,
            seq_fps,
            seq_w,
            seq_h,
            &seq_snapshot,
            &mut flattened_target_ids,
            &mut next_id_counter,
            &mut remaining_budget,
            &mut summary,
        );
        flatten_track_set(
            &mut seq.audio_tracks,
            TrackKind::Audio,
            &seq.id,
            &seq_name,
            seq_fps,
            seq_w,
            seq_h,
            &seq_snapshot,
            &mut flattened_target_ids,
            &mut next_id_counter,
            &mut remaining_budget,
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
    parent_width: u32,
    parent_height: u32,
    seq_snapshot: &HashMap<String, Sequence>,
    flattened_target_ids: &mut HashSet<String>,
    next_id_counter: &mut usize,
    remaining_budget: &mut usize,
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
                parent_width,
                parent_height,
                seq_snapshot,
                &mut visited,
                0,
                next_id_counter,
                remaining_budget,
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
                        | ClipSourceKind::AdjustmentLayer
                        | ClipSourceKind::SolidColor => {}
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
    let zero_based = tracks.first().is_some_and(|t| t.index == 0);
    for (pref_idx, clip, pref_ch) in overflow {
        let mut idx = pref_idx;
        loop {
            while tracks.len() <= idx {
                let n = tracks.len() + 1;
                tracks.push(Track {
                    index: if zero_based { tracks.len() } else { n },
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
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: Vec::new(),
                    transitions: Vec::new(),
                    markers: Vec::new(),
                });
            }
            let channel_compatible = kind != TrackKind::Audio
                || pref_ch == 0
                || tracks[idx].audio_channels == 0
                || tracks[idx].audio_channels == pref_ch;
            let overlaps = tracks[idx]
                .clips
                .iter()
                .any(|c| c.start_frame < clip.end_frame && clip.start_frame < c.end_frame);
            if channel_compatible && !overlaps {
                tracks[idx].clips.push(clip);
                tracks[idx].clips.sort_by_key(|c| c.start_frame);
                break;
            }
            idx += 1;
        }
    }
}

/// Expand a single nested/compound/multicam clip into `(layer_offset, flat_clip, track_channels)`.
#[allow(clippy::too_many_arguments)]
fn expand_container_clip(
    outer: &Clip,
    kind: TrackKind,
    parent_fps: Rational,
    parent_width: u32,
    parent_height: u32,
    seq_snapshot: &HashMap<String, Sequence>,
    visited: &mut HashSet<String>,
    depth: usize,
    next_id: &mut usize,
    remaining_budget: &mut usize,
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
    let src_in_clamped = outer.source_in_frame.max(0);
    let win_start_inner = (src_in_clamped as f64) * outer_src_to_inner;
    let win_span_inner = if is_freeze {
        1.0
    } else if outer.source_out_frame > src_in_clamped {
        (outer.source_out_frame.saturating_sub(src_in_clamped) as f64) * outer_src_to_inner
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
        let inner_track_vol_db =
            if kind == TrackKind::Audio && inner_track.volume_db.is_finite() {
                inner_track.volume_db
            } else {
                0.0
            };
        let inner_track_pan = if kind == TrackKind::Audio && inner_track.pan.is_finite() {
            inner_track.pan
        } else {
            0.0
        };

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
            let inner_src_fps_f = if inner.source_fps.num > 0 && inner.source_fps.den > 0 {
                inner.source_fps.as_f64().max(1.0)
            } else {
                inner_fps_f
            };
            let src_fps_ratio = inner_src_fps_f / inner_fps_f;

            let (new_src_in, new_src_out) = if inner_is_freeze {
                let s_in = inner.source_in_frame.max(0);
                (s_in, s_in.saturating_add(1))
            } else if inner.reversed {
                let trim_src_from_out =
                    (trim_head_inner * inner_speed_abs * src_fps_ratio).round() as i64;
                let trim_src_from_in =
                    (trim_tail_inner * inner_speed_abs * src_fps_ratio).round() as i64;
                let s_in = inner.source_in_frame.saturating_add(trim_src_from_in).max(0);
                let s_out = inner
                    .source_out_frame
                    .saturating_sub(trim_src_from_out)
                    .max(s_in.saturating_add(1));
                (s_in, s_out)
            } else {
                let trim_src_head =
                    (trim_head_inner * inner_speed_abs * src_fps_ratio).round() as i64;
                let span_src = ((overlap_end - overlap_start) * inner_speed_abs * src_fps_ratio)
                    .round()
                    .max(1.0) as i64;
                let s_in = inner.source_in_frame.saturating_add(trim_src_head).max(0);
                (s_in, s_in.saturating_add(span_src))
            };

            let composed_reversed = inner.reversed ^ outer.reversed;
            let composed_speed_mag = if is_freeze || inner_is_freeze {
                0.0
            } else {
                (inner_speed_abs * 100.0 * outer_abs_speed).clamp(0.1, 10_000.0)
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
            let needs_inner_remap = is_freeze
                || trim_head_inner > 0.5
                || trim_tail_inner > 0.5
                || (outer_abs_speed - 1.0).abs() > 1e-4
                || outer.reversed;
            let outer_t_start = ((clipped_start - outer.start_frame).max(0) as f64) / parent_fps_f;
            let flat_dur_sec = ((clipped_end - clipped_start).max(1) as f64) / parent_fps_f;
            let outer_t_end = outer_t_start + flat_dur_sec;
            let needs_outer_remap = clipped_start > outer.start_frame || clipped_end < outer.end_frame;

            let mut inner_motion = inner.motion.clone();
            if is_freeze {
                freeze_motion_at(&mut inner_motion, inner_t_start);
            } else if needs_inner_remap {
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
                let inner_opaque_kfs = m.has_keyframes && !m.has_explicit_keyframes();
                let outer_opaque_kfs =
                    outer_motion.has_keyframes && !outer_motion.has_explicit_keyframes();
                let inner_base_scale = m.scale;
                let inner_base_scale_y = m.scale_y.unwrap_or(inner_base_scale);
                let sx_mul = outer_motion.scale / 100.0;
                let sy_mul = outer_motion.scale_y.unwrap_or(outer_motion.scale) / 100.0;
                let (sin_o, cos_o) = outer_motion.rotation.to_radians().sin_cos();
                let sx_signed = if outer_motion.flip_h { -sx_mul } else { sx_mul };
                let sy_signed = if outer_motion.flip_v { -sy_mul } else { sy_mul };
                let frame_w = if parent_width > 0 {
                    parent_width as f64
                } else if target_seq.width > 0 {
                    target_seq.width as f64
                } else {
                    1920.0
                };
                let frame_h = if parent_height > 0 {
                    parent_height as f64
                } else if target_seq.height > 0 {
                    target_seq.height as f64
                } else {
                    1080.0
                };
                // Canonical position is +X right, +Y up with CW-positive rotation.
                // Rotate in isotropic pixel space before re-normalizing to frame dimensions.
                let rotate_scaled = |ix: f64, iy: f64| -> (f64, f64) {
                    let px = ix * sx_signed * frame_w;
                    let py = iy * sy_signed * frame_h;
                    (
                        (px * cos_o + py * sin_o) / frame_w,
                        (-px * sin_o + py * cos_o) / frame_h,
                    )
                };
                let xform_pos = |ix: f64, iy: f64| -> (f64, f64) {
                    let (rx, ry) = rotate_scaled(ix, iy);
                    (rx + outer_motion.position_x, ry + outer_motion.position_y)
                };

                let inner_is_uniform = m.scale_y.is_none() && m.scale_y_keyframes.is_empty();
                let outer_is_uniform =
                    outer_motion.scale_y.is_none() && outer_motion.scale_y_keyframes.is_empty();
                let inner_scale_kfs = m.scale_keyframes.clone();

                m.scale *= sx_mul;
                if let Some(sy) = m.scale_y.as_mut() {
                    *sy *= sy_mul;
                } else if (sx_mul - sy_mul).abs() > 1e-4 {
                    m.scale_y = Some(inner_base_scale * sy_mul);
                }
                if !inner_scale_kfs.is_empty() && !outer_motion.scale_keyframes.is_empty() {
                    m.scale_keyframes = combine_scalar_curves(
                        &inner_scale_kfs,
                        &outer_motion.scale_keyframes,
                        |a, b| a * (b / 100.0),
                    );
                } else if !inner_scale_kfs.is_empty() {
                    for kf in &mut m.scale_keyframes {
                        kf.value *= sx_mul;
                    }
                } else if !outer_motion.scale_keyframes.is_empty() {
                    let inner_sx = inner_base_scale / 100.0;
                    m.scale_keyframes = outer_motion
                        .scale_keyframes
                        .iter()
                        .map(|kf| crate::ScalarKeyframe {
                            time_sec: kf.time_sec,
                            value: kf.value * inner_sx,
                            interpolation: kf.interpolation,
                        })
                        .collect();
                }
                if !inner_is_uniform || !outer_is_uniform {
                    let inner_y_kfs: &[crate::ScalarKeyframe] = if !m.scale_y_keyframes.is_empty() {
                        &m.scale_y_keyframes
                    } else if inner_is_uniform {
                        &inner_scale_kfs
                    } else {
                        &[]
                    };
                    let outer_y_kfs: &[crate::ScalarKeyframe] =
                        if !outer_motion.scale_y_keyframes.is_empty() {
                            &outer_motion.scale_y_keyframes
                        } else if outer_is_uniform {
                            &outer_motion.scale_keyframes
                        } else {
                            &[]
                        };
                    if !inner_y_kfs.is_empty() && !outer_y_kfs.is_empty() {
                        m.scale_y_keyframes =
                            combine_scalar_curves(inner_y_kfs, outer_y_kfs, |a, b| {
                                a * (b / 100.0)
                            });
                    } else if !inner_y_kfs.is_empty() {
                        m.scale_y_keyframes = inner_y_kfs
                            .iter()
                            .map(|kf| crate::ScalarKeyframe {
                                time_sec: kf.time_sec,
                                value: kf.value * sy_mul,
                                interpolation: kf.interpolation,
                            })
                            .collect();
                    } else if !outer_y_kfs.is_empty() {
                        let inner_sy = inner_base_scale_y / 100.0;
                        m.scale_y_keyframes = outer_y_kfs
                            .iter()
                            .map(|kf| crate::ScalarKeyframe {
                                time_sec: kf.time_sec,
                                value: kf.value * inner_sy,
                                interpolation: kf.interpolation,
                            })
                            .collect();
                    }
                    if m.scale_y.is_none()
                        && let Some(first) = m.scale_y_keyframes.first()
                    {
                        m.scale_y = Some(first.value);
                    }
                }
                let (base_px, base_py) = (m.position_x, m.position_y);
                if !m.position_keyframes.is_empty() && !outer_motion.position_keyframes.is_empty() {
                    m.position_keyframes = combine_point_curves(
                        &m.position_keyframes,
                        &outer_motion.position_keyframes,
                        |(ix, iy), (ox, oy)| {
                            let (rx, ry) = rotate_scaled(ix, iy);
                            (rx + ox, ry + oy)
                        },
                    );
                } else if !m.position_keyframes.is_empty() {
                    for kf in &mut m.position_keyframes {
                        let (nx, ny) = xform_pos(kf.x, kf.y);
                        kf.x = nx;
                        kf.y = ny;
                    }
                } else if !outer_motion.position_keyframes.is_empty() {
                    let (rx, ry) = rotate_scaled(base_px, base_py);
                    m.position_keyframes = outer_motion
                        .position_keyframes
                        .iter()
                        .map(|kf| crate::PointKeyframe {
                            time_sec: kf.time_sec,
                            x: rx + kf.x,
                            y: ry + kf.y,
                            interpolation: kf.interpolation,
                        })
                        .collect();
                }
                let (nx, ny) = xform_pos(base_px, base_py);
                m.position_x = nx;
                m.position_y = ny;

                if !m.rotation_keyframes.is_empty() && !outer_motion.rotation_keyframes.is_empty() {
                    m.rotation_keyframes = combine_scalar_curves(
                        &m.rotation_keyframes,
                        &outer_motion.rotation_keyframes,
                        |a, b| a + b,
                    );
                } else if !m.rotation_keyframes.is_empty() {
                    for kf in &mut m.rotation_keyframes {
                        kf.value += outer_motion.rotation;
                    }
                } else if !outer_motion.rotation_keyframes.is_empty() {
                    let base_rot = m.rotation;
                    m.rotation_keyframes = outer_motion
                        .rotation_keyframes
                        .iter()
                        .map(|kf| crate::ScalarKeyframe {
                            time_sec: kf.time_sec,
                            value: base_rot + kf.value,
                            interpolation: kf.interpolation,
                        })
                        .collect();
                }
                m.rotation += outer_motion.rotation;
                let combine_crop_kfs = |inner_kfs: &mut Vec<crate::ScalarKeyframe>,
                                        inner_val: f64,
                                        outer_kfs: &[crate::ScalarKeyframe],
                                        outer_val: f64| {
                    if !inner_kfs.is_empty() && !outer_kfs.is_empty() {
                        *inner_kfs =
                            combine_scalar_curves(inner_kfs, outer_kfs, |a, b| a.max(b));
                    } else if !inner_kfs.is_empty() && outer_val > 1e-4 {
                        for kf in inner_kfs.iter_mut() {
                            kf.value = kf.value.max(outer_val);
                        }
                    } else if inner_kfs.is_empty() && !outer_kfs.is_empty() {
                        *inner_kfs = outer_kfs
                            .iter()
                            .map(|kf| crate::ScalarKeyframe {
                                time_sec: kf.time_sec,
                                value: inner_val.max(kf.value),
                                interpolation: kf.interpolation,
                            })
                            .collect();
                    }
                };
                combine_crop_kfs(
                    &mut m.crop_left_keyframes,
                    m.crop_left,
                    &outer_motion.crop_left_keyframes,
                    outer_motion.crop_left,
                );
                combine_crop_kfs(
                    &mut m.crop_right_keyframes,
                    m.crop_right,
                    &outer_motion.crop_right_keyframes,
                    outer_motion.crop_right,
                );
                combine_crop_kfs(
                    &mut m.crop_top_keyframes,
                    m.crop_top,
                    &outer_motion.crop_top_keyframes,
                    outer_motion.crop_top,
                );
                combine_crop_kfs(
                    &mut m.crop_bottom_keyframes,
                    m.crop_bottom,
                    &outer_motion.crop_bottom_keyframes,
                    outer_motion.crop_bottom,
                );
                m.crop_left = m.crop_left.max(outer_motion.crop_left);
                m.crop_right = m.crop_right.max(outer_motion.crop_right);
                m.crop_top = m.crop_top.max(outer_motion.crop_top);
                m.crop_bottom = m.crop_bottom.max(outer_motion.crop_bottom);
                let inner_soft = if m.crop_softness.is_finite() {
                    m.crop_softness
                } else {
                    0.0
                };
                let outer_soft = if outer_motion.crop_softness.is_finite() {
                    outer_motion.crop_softness
                } else {
                    0.0
                };
                m.crop_softness = (inner_soft + outer_soft).clamp(-100.0, 100.0);
                if outer_motion.pitch.is_finite() {
                    m.pitch += outer_motion.pitch;
                }
                if outer_motion.yaw.is_finite() {
                    m.yaw += outer_motion.yaw;
                }
                m.corner_pin = match (m.corner_pin, outer_motion.corner_pin) {
                    (None, other) | (other, None) => other,
                    (Some(inner_cp), Some(outer_cp)) => {
                        if inner_cp.is_identity() {
                            Some(outer_cp)
                        } else if outer_cp.is_identity() {
                            Some(inner_cp)
                        } else {
                            Some(crate::CornerPin {
                                top_left: (
                                    inner_cp.top_left.0 + outer_cp.top_left.0,
                                    inner_cp.top_left.1 + outer_cp.top_left.1,
                                ),
                                top_right: (
                                    inner_cp.top_right.0 + outer_cp.top_right.0,
                                    inner_cp.top_right.1 + outer_cp.top_right.1,
                                ),
                                bot_left: (
                                    inner_cp.bot_left.0 + outer_cp.bot_left.0,
                                    inner_cp.bot_left.1 + outer_cp.bot_left.1,
                                ),
                                bot_right: (
                                    inner_cp.bot_right.0 + outer_cp.bot_right.0,
                                    inner_cp.bot_right.1 + outer_cp.bot_right.1,
                                ),
                            })
                        }
                    }
                };
                if m.anchor_x.abs() < 1e-4 && m.anchor_y.abs() < 1e-4 {
                    m.anchor_x = outer_motion.anchor_x;
                    m.anchor_y = outer_motion.anchor_y;
                }
                if m.anchor_keyframes.is_empty() && !outer_motion.anchor_keyframes.is_empty() {
                    m.anchor_keyframes = outer_motion.anchor_keyframes.clone();
                }
                m.flip_h ^= outer_motion.flip_h;
                m.flip_v ^= outer_motion.flip_v;
                m.has_keyframes =
                    m.has_explicit_keyframes() || inner_opaque_kfs || outer_opaque_kfs;
                m
            };

            let mut composed_effects = inner.effects.clone();
            if is_freeze {
                for fx in &mut composed_effects {
                    for mask in &mut fx.masks {
                        freeze_mask_at(&mut mask.keyframes, inner_t_start);
                    }
                }
            } else if needs_inner_remap {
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
            if is_freeze {
                for lum in &mut composed_lumetri {
                    for mask in &mut lum.masks {
                        freeze_mask_at(&mut mask.keyframes, inner_t_start);
                    }
                }
            } else if needs_inner_remap {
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

            let fade_scale = (outer_abs_speed * fps_ratio).max(1e-4);
            let overlap_len_inner = (overlap_end - overlap_start).max(1.0);
            let mut composed_markers = Vec::new();
            for marker in &inner.markers {
                let m_rel = marker.frame as f64 - trim_head_inner;
                if m_rel >= -0.5 && m_rel <= overlap_len_inner + 0.5 {
                    let mut m = marker.clone();
                    let clamped_inner = m_rel.clamp(0.0, overlap_len_inner);
                    let mapped_inner = if outer.reversed {
                        overlap_len_inner - clamped_inner
                    } else {
                        clamped_inner
                    };
                    m.frame = (mapped_inner / fade_scale).round().max(0.0) as i64;
                    m.duration_frames =
                        ((m.duration_frames.max(0) as f64) / fade_scale).round().max(0.0) as i64;
                    composed_markers.push(m);
                }
            }
            let outer_slice_start = clipped_start.saturating_sub(outer.start_frame);
            let outer_slice_end = clipped_end.saturating_sub(outer.start_frame);
            for marker in &outer.markers {
                if marker.frame >= outer_slice_start && marker.frame <= outer_slice_end {
                    let mut m = marker.clone();
                    m.frame = marker.frame.saturating_sub(outer_slice_start);
                    composed_markers.push(m);
                }
            }

            let cid = format!("flat-{}-{}", inner.id, *next_id);
            *next_id += 1;

            let mut flat = inner.clone();
            flat.id = cid;
            flat.start_frame = clipped_start;
            flat.end_frame = clipped_end;
            flat.start_ticks = None;
            flat.end_ticks = None;
            if is_freeze {
                if inner.speed_keyframes.len() >= 2 {
                    let held_sec = crate::eval_speed_curve(&inner.speed_keyframes, inner_t_start);
                    let h = (held_sec.max(0.0) * inner_src_fps_f).round() as i64;
                    flat.source_in_frame = h;
                    flat.source_out_frame = h.saturating_add(1);
                } else {
                    flat.source_in_frame = new_src_in;
                    flat.source_out_frame = new_src_in.saturating_add(1);
                }
                flat.source_in_ticks = None;
                flat.source_out_ticks = None;
                flat.speed_percent = 0.0;
                flat.reversed = false;
                flat.speed_keyframes.clear();
            } else if inner.speed_keyframes.len() >= 2 {
                flat.source_in_ticks = None;
                flat.source_out_ticks = None;
                if needs_inner_remap {
                    let slice_dur_inner = overlap_len_inner / inner_fps_f;
                    if let Some(sliced) = crate::slice_speed_curve(
                        &inner.speed_keyframes,
                        inner_t_start,
                        slice_dur_inner,
                    ) {
                        if let Some(hold_sec) = sliced.freeze_hold_sec {
                            let h = (hold_sec.max(0.0) * inner_src_fps_f).round() as i64;
                            flat.source_in_frame = h;
                            flat.source_out_frame = h.saturating_add(1);
                            flat.speed_percent = 0.0;
                            flat.reversed = false;
                            flat.speed_keyframes.clear();
                        } else {
                            let s_in =
                                (sliced.source_min_sec.max(0.0) * inner_src_fps_f).round() as i64;
                            let s_out = ((sliced
                                .source_max_sec
                                .max(sliced.source_min_sec)
                                * inner_src_fps_f)
                                .round() as i64)
                                .max(s_in.saturating_add(1));
                            flat.source_in_frame = s_in;
                            flat.source_out_frame = s_out;
                            let sliced_rev = sliced.reversed ^ outer.reversed;
                            let sliced_mag = (sliced.speed_percent.abs() * outer_abs_speed)
                                .clamp(0.1, 10_000.0);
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
                } else {
                    // Untrimmed 1x forward inner speed ramp: preserve exact source span & speed curve.
                    flat.speed_percent = composed_speed;
                    flat.reversed = composed_reversed;
                }
            } else {
                flat.source_in_frame = new_src_in;
                flat.source_out_frame = new_src_out;
                flat.source_in_ticks = None;
                flat.source_out_ticks = None;
                flat.speed_percent = composed_speed;
                flat.reversed = composed_reversed;
            }
            let total_static_vol_offset = inner_track_vol_db + outer.volume_db;
            let total_static_pan_offset = inner_track_pan + outer.pan;
            let mut inner_opacity_eff = inner.opacity;
            let mut inner_vol_eff = inner.volume_db + inner_track_vol_db;
            let mut inner_pan_eff = inner.pan + inner_track_pan;

            flat.enabled = outer.enabled && inner.enabled;
            flat.opacity = composed_opacity;
            flat.volume_db =
                (inner_vol_eff + outer.volume_db).clamp(crate::AUDIO_SILENCE_DB, 24.0);
            flat.pan = (inner_pan_eff + outer.pan).clamp(-100.0, 100.0);
            flat.pitch_semitones =
                (inner.pitch_semitones + outer.pitch_semitones).clamp(-24.0, 24.0);
            if is_freeze {
                if !flat.opacity_keyframes.is_empty() {
                    flat.opacity_keyframes
                        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                    let v = eval_scalar_at(&flat.opacity_keyframes, inner_t_start);
                    inner_opacity_eff = v;
                    flat.opacity = (v * (outer.opacity / 100.0)).clamp(0.0, 100.0);
                    flat.opacity_keyframes.clear();
                }
                if !flat.volume_keyframes.is_empty() {
                    flat.volume_keyframes
                        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                    let v = eval_scalar_at(&flat.volume_keyframes, inner_t_start);
                    inner_vol_eff = v + inner_track_vol_db;
                    flat.volume_db =
                        (inner_vol_eff + outer.volume_db).clamp(crate::AUDIO_SILENCE_DB, 24.0);
                    flat.volume_keyframes.clear();
                }
                if !flat.pan_keyframes.is_empty() {
                    flat.pan_keyframes
                        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                    let v = eval_scalar_at(&flat.pan_keyframes, inner_t_start);
                    inner_pan_eff = v + inner_track_pan;
                    flat.pan = (inner_pan_eff + outer.pan).clamp(-100.0, 100.0);
                    flat.pan_keyframes.clear();
                }
            } else if needs_inner_remap {
                remap_scalar_keyframes(
                    &mut flat.opacity_keyframes,
                    inner_t_start,
                    inner_t_end,
                    outer_abs_speed,
                    outer.reversed,
                );
                if flat.opacity_keyframes.len() == 1 {
                    inner_opacity_eff = flat.opacity_keyframes[0].value;
                    flat.opacity =
                        (inner_opacity_eff * (outer.opacity / 100.0)).clamp(0.0, 100.0);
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
                    inner_vol_eff = flat.volume_keyframes[0].value + inner_track_vol_db;
                    flat.volume_db =
                        (inner_vol_eff + outer.volume_db).clamp(crate::AUDIO_SILENCE_DB, 24.0);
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
                    inner_pan_eff = flat.pan_keyframes[0].value + inner_track_pan;
                    flat.pan = (inner_pan_eff + outer.pan).clamp(-100.0, 100.0);
                    flat.pan_keyframes.clear();
                }
            }
            // Compose outer opacity / volume / pan keyframes (or static values) onto flat clip
            let mut outer_op_kfs = outer.opacity_keyframes.clone();
            if needs_outer_remap {
                remap_scalar_keyframes(&mut outer_op_kfs, outer_t_start, outer_t_end, 1.0, false);
            }
            if !outer_op_kfs.is_empty() {
                if flat.opacity_keyframes.is_empty() {
                    let factor = (inner_opacity_eff / 100.0).clamp(0.0, 1.0);
                    flat.opacity_keyframes = outer_op_kfs
                        .into_iter()
                        .map(|kf| crate::ScalarKeyframe {
                            time_sec: kf.time_sec,
                            value: (kf.value * factor).clamp(0.0, 100.0),
                            interpolation: kf.interpolation,
                        })
                        .collect();
                } else {
                    flat.opacity_keyframes = combine_scalar_curves(
                        &flat.opacity_keyframes,
                        &outer_op_kfs,
                        |a, b| ((a / 100.0) * (b / 100.0) * 100.0).clamp(0.0, 100.0),
                    );
                }
                if flat.opacity_keyframes.len() == 1 {
                    flat.opacity = flat.opacity_keyframes[0].value;
                    flat.opacity_keyframes.clear();
                } else if let Some(first) = flat.opacity_keyframes.first() {
                    flat.opacity = first.value;
                }
            } else if !flat.opacity_keyframes.is_empty() && (outer.opacity - 100.0).abs() > 1e-4 {
                let factor = outer.opacity / 100.0;
                for kf in &mut flat.opacity_keyframes {
                    kf.value = (kf.value * factor).clamp(0.0, 100.0);
                }
            }

            let mut outer_vol_kfs = outer.volume_keyframes.clone();
            if needs_outer_remap {
                remap_scalar_keyframes(&mut outer_vol_kfs, outer_t_start, outer_t_end, 1.0, false);
            }
            if !outer_vol_kfs.is_empty() {
                if flat.volume_keyframes.is_empty() {
                    flat.volume_keyframes = outer_vol_kfs
                        .into_iter()
                        .map(|kf| crate::ScalarKeyframe {
                            time_sec: kf.time_sec,
                            value: (inner_vol_eff + kf.value).clamp(crate::AUDIO_SILENCE_DB, 24.0),
                            interpolation: kf.interpolation,
                        })
                        .collect();
                } else {
                    flat.volume_keyframes = combine_scalar_curves(
                        &flat.volume_keyframes,
                        &outer_vol_kfs,
                        |a, b| (a + inner_track_vol_db + b).clamp(crate::AUDIO_SILENCE_DB, 24.0),
                    );
                }
                if flat.volume_keyframes.len() == 1 {
                    flat.volume_db = flat.volume_keyframes[0].value;
                    flat.volume_keyframes.clear();
                } else if let Some(first) = flat.volume_keyframes.first() {
                    flat.volume_db = first.value;
                }
            } else if !flat.volume_keyframes.is_empty() && total_static_vol_offset.abs() > 1e-4 {
                for kf in &mut flat.volume_keyframes {
                    kf.value =
                        (kf.value + total_static_vol_offset).clamp(crate::AUDIO_SILENCE_DB, 24.0);
                }
            }

            let mut outer_pan_kfs = outer.pan_keyframes.clone();
            if needs_outer_remap {
                remap_scalar_keyframes(&mut outer_pan_kfs, outer_t_start, outer_t_end, 1.0, false);
            }
            if !outer_pan_kfs.is_empty() {
                if flat.pan_keyframes.is_empty() {
                    flat.pan_keyframes = outer_pan_kfs
                        .into_iter()
                        .map(|kf| crate::ScalarKeyframe {
                            time_sec: kf.time_sec,
                            value: (inner_pan_eff + kf.value).clamp(-100.0, 100.0),
                            interpolation: kf.interpolation,
                        })
                        .collect();
                } else {
                    flat.pan_keyframes = combine_scalar_curves(
                        &flat.pan_keyframes,
                        &outer_pan_kfs,
                        |a, b| (a + inner_track_pan + b).clamp(-100.0, 100.0),
                    );
                }
                if flat.pan_keyframes.len() == 1 {
                    flat.pan = flat.pan_keyframes[0].value;
                    flat.pan_keyframes.clear();
                } else if let Some(first) = flat.pan_keyframes.first() {
                    flat.pan = first.value;
                }
            } else if !flat.pan_keyframes.is_empty() && total_static_pan_offset.abs() > 1e-4 {
                for kf in &mut flat.pan_keyframes {
                    kf.value = (kf.value + total_static_pan_offset).clamp(-100.0, 100.0);
                }
            }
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
            let mut fade_in_curve = if fade_in > 0 {
                flat.fade_in_curve
            } else {
                None
            };
            let mut fade_out_curve = if fade_out > 0 {
                flat.fade_out_curve
            } else {
                None
            };
            if outer.reversed {
                std::mem::swap(&mut fade_in, &mut fade_out);
                std::mem::swap(&mut fade_in_curve, &mut fade_out_curve);
            }
            let flat_len = (clipped_end - clipped_start).max(0);
            if clipped_start == outer.start_frame && outer.fade_in_frames > 0 {
                let outer_in = outer.fade_in_frames.min(flat_len);
                if outer_in > fade_in {
                    fade_in = outer_in;
                    fade_in_curve = outer.fade_in_curve;
                } else if outer_in == fade_in && fade_in_curve.is_none() {
                    fade_in_curve = outer.fade_in_curve;
                }
            }
            if clipped_end == outer.end_frame && outer.fade_out_frames > 0 {
                let outer_out = outer.fade_out_frames.min(flat_len);
                if outer_out > fade_out {
                    fade_out = outer_out;
                    fade_out_curve = outer.fade_out_curve;
                } else if outer_out == fade_out && fade_out_curve.is_none() {
                    fade_out_curve = outer.fade_out_curve;
                }
            }
            flat.fade_in_frames = fade_in;
            flat.fade_out_frames = fade_out;
            flat.fade_in_curve = if fade_in > 0 { fade_in_curve } else { None };
            flat.fade_out_curve = if fade_out > 0 { fade_out_curve } else { None };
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
                    parent_width,
                    parent_height,
                    seq_snapshot,
                    visited,
                    depth + 1,
                    next_id,
                    remaining_budget,
                ) {
                    Ok(nested_layers) => {
                        for (sub_layer, sub_clip, sub_ch) in nested_layers {
                            out_layers.push((layer_idx + sub_layer, sub_clip, sub_ch));
                        }
                    }
                    Err(reason) => {
                        visited.remove(&target_seq.id);
                        return Err(reason);
                    }
                }
            } else {
                if *remaining_budget == 0 {
                    visited.remove(&target_seq.id);
                    return Err(format!(
                        "exceeded maximum flattened clip budget ({MAX_FLATTENED_CLIPS_PER_SEQUENCE})"
                    ));
                }
                *remaining_budget -= 1;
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
    let names: Vec<&str> = tracks.iter().map(|t| t.name.as_str()).collect();
    crate::resolve_multicam_angle_index(active_angle, &names, true)
}

fn remap_motion_keyframes(
    motion: &mut crate::MotionTransform,
    t_start: f64,
    t_end: f64,
    speed: f64,
    reversed: bool,
) {
    let had_opaque_kfs = motion.has_keyframes && !motion.has_explicit_keyframes();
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
    motion.has_keyframes = motion.has_explicit_keyframes() || had_opaque_kfs;
}

fn freeze_motion_at(motion: &mut crate::MotionTransform, t: f64) {
    if !motion.position_keyframes.is_empty() {
        let mut s = motion.position_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        let (x, y) = eval_point_at(&s, t);
        motion.position_x = x;
        motion.position_y = y;
        motion.position_keyframes.clear();
    }
    if !motion.scale_keyframes.is_empty() {
        let mut s = motion.scale_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        motion.scale = eval_scalar_at(&s, t);
        motion.scale_keyframes.clear();
    }
    if !motion.scale_y_keyframes.is_empty() {
        let mut s = motion.scale_y_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        motion.scale_y = Some(eval_scalar_at(&s, t));
        motion.scale_y_keyframes.clear();
    }
    if !motion.rotation_keyframes.is_empty() {
        let mut s = motion.rotation_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        motion.rotation = eval_scalar_at(&s, t);
        motion.rotation_keyframes.clear();
    }
    if !motion.anchor_keyframes.is_empty() {
        let mut s = motion.anchor_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        let (ax, ay) = eval_point_at(&s, t);
        motion.anchor_x = ax;
        motion.anchor_y = ay;
        motion.anchor_keyframes.clear();
    }
    if !motion.crop_left_keyframes.is_empty() {
        let mut s = motion.crop_left_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        motion.crop_left = eval_scalar_at(&s, t);
        motion.crop_left_keyframes.clear();
    }
    if !motion.crop_right_keyframes.is_empty() {
        let mut s = motion.crop_right_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        motion.crop_right = eval_scalar_at(&s, t);
        motion.crop_right_keyframes.clear();
    }
    if !motion.crop_top_keyframes.is_empty() {
        let mut s = motion.crop_top_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        motion.crop_top = eval_scalar_at(&s, t);
        motion.crop_top_keyframes.clear();
    }
    if !motion.crop_bottom_keyframes.is_empty() {
        let mut s = motion.crop_bottom_keyframes.clone();
        s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        motion.crop_bottom = eval_scalar_at(&s, t);
        motion.crop_bottom_keyframes.clear();
    }
    motion.has_keyframes = false;
}

fn freeze_mask_at(kfs: &mut Vec<crate::MaskKeyframe>, t: f64) {
    if kfs.is_empty() {
        return;
    }
    let mut s = kfs.clone();
    s.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let mut held = sample_mask_at(&s, t);
    held.time_sec = 0.0;
    *kfs = vec![held];
}

fn combine_scalar_curves(
    a: &[crate::ScalarKeyframe],
    b: &[crate::ScalarKeyframe],
    combine: impl Fn(f64, f64) -> f64,
) -> Vec<crate::ScalarKeyframe> {
    let mut sa = a.to_vec();
    sa.sort_by(|x, y| x.time_sec.total_cmp(&y.time_sec));
    let mut sb = b.to_vec();
    sb.sort_by(|x, y| x.time_sec.total_cmp(&y.time_sec));
    let mut times: Vec<f64> = sa
        .iter()
        .chain(sb.iter())
        .map(|k| k.time_sec)
        .filter(|t| t.is_finite())
        .collect();
    times.sort_by(|x, y| x.total_cmp(y));
    let mut deduped: Vec<f64> = Vec::with_capacity(times.len());
    for t in times {
        if deduped.last().is_none_or(|&prev| (t - prev).abs() > 1e-4) {
            deduped.push(t);
        }
    }
    deduped
        .into_iter()
        .map(|t| crate::ScalarKeyframe {
            time_sec: t,
            value: combine(eval_scalar_at(&sa, t), eval_scalar_at(&sb, t)),
            interpolation: Default::default(),
        })
        .collect()
}

fn combine_point_curves(
    a: &[crate::PointKeyframe],
    b: &[crate::PointKeyframe],
    combine: impl Fn((f64, f64), (f64, f64)) -> (f64, f64),
) -> Vec<crate::PointKeyframe> {
    let mut sa = a.to_vec();
    sa.sort_by(|x, y| x.time_sec.total_cmp(&y.time_sec));
    let mut sb = b.to_vec();
    sb.sort_by(|x, y| x.time_sec.total_cmp(&y.time_sec));
    let mut times: Vec<f64> = sa
        .iter()
        .chain(sb.iter())
        .map(|k| k.time_sec)
        .filter(|t| t.is_finite())
        .collect();
    times.sort_by(|x, y| x.total_cmp(y));
    let mut deduped: Vec<f64> = Vec::with_capacity(times.len());
    for t in times {
        if deduped.last().is_none_or(|&prev| (t - prev).abs() > 1e-4) {
            deduped.push(t);
        }
    }
    deduped
        .into_iter()
        .map(|t| {
            let (x, y) = combine(eval_point_at(&sa, t), eval_point_at(&sb, t));
            crate::PointKeyframe { time_sec: t, x, y, interpolation: Default::default() }
        })
        .collect()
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
            if w[0].interpolation == crate::KeyframeInterpolation::Hold && t < w[1].time_sec - 1e-9
            {
                return w[0].value;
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
    let has_at_start = kfs.iter().any(|k| (k.time_sec - t_start).abs() <= 1e-4);
    let has_at_end = kfs.iter().any(|k| (k.time_sec - t_end).abs() <= 1e-4);
    if has_before && !has_at_start {
        let start_interp = kfs
            .iter()
            .rev()
            .find(|k| k.time_sec < t_start - 1e-4)
            .filter(|k| k.interpolation == crate::KeyframeInterpolation::Hold)
            .map_or(crate::KeyframeInterpolation::Linear, |k| k.interpolation);
        sliced.push(crate::ScalarKeyframe {
            time_sec: t_start,
            value: eval_scalar_at(kfs, t_start),
            interpolation: start_interp,
        });
    }
    for kf in kfs.iter() {
        if kf.time_sec >= t_start - 1e-4 && kf.time_sec <= t_end + 1e-4 {
            let mut k = *kf;
            k.time_sec = k.time_sec.clamp(t_start, t_end);
            sliced.push(k);
        }
    }
    if has_after && !has_at_end {
        sliced.push(crate::ScalarKeyframe {
            time_sec: t_end,
            value: eval_scalar_at(kfs, t_end),
            interpolation: Default::default(),
        });
    }
    if sliced.is_empty() {
        sliced.push(crate::ScalarKeyframe {
            time_sec: t_start,
            value: eval_scalar_at(kfs, t_start),
            interpolation: Default::default(),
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
            if w[0].interpolation == crate::KeyframeInterpolation::Hold && t < w[1].time_sec - 1e-9
            {
                return (w[0].x, w[0].y);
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
    let has_at_start = kfs.iter().any(|k| (k.time_sec - t_start).abs() <= 1e-4);
    let has_at_end = kfs.iter().any(|k| (k.time_sec - t_end).abs() <= 1e-4);
    if has_before && !has_at_start {
        let start_interp = kfs
            .iter()
            .rev()
            .find(|k| k.time_sec < t_start - 1e-4)
            .filter(|k| k.interpolation == crate::KeyframeInterpolation::Hold)
            .map_or(crate::KeyframeInterpolation::Linear, |k| k.interpolation);
        let (x, y) = eval_point_at(kfs, t_start);
        sliced.push(crate::PointKeyframe {
            time_sec: t_start,
            x,
            y,
            interpolation: start_interp,
        });
    }
    for kf in kfs.iter() {
        if kf.time_sec >= t_start - 1e-4 && kf.time_sec <= t_end + 1e-4 {
            let mut k = *kf;
            k.time_sec = k.time_sec.clamp(t_start, t_end);
            sliced.push(k);
        }
    }
    if has_after && !has_at_end {
        let (x, y) = eval_point_at(kfs, t_end);
        sliced.push(crate::PointKeyframe {
            time_sec: t_end,
            x,
            y,
            interpolation: Default::default(),
        });
    }
    if sliced.is_empty() {
        let (x, y) = eval_point_at(kfs, t_start);
        sliced.push(crate::PointKeyframe {
            time_sec: t_start,
            x,
            y,
            interpolation: Default::default(),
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
        ClipSourceKind::SolidColor => "solid color",
    }
}

#[cfg(test)]
#[path = "flatten_tests.rs"]
mod tests;
