use crate::error::Diagnostic;
use crate::time::TimeValue;
use nle_core::{Clip, Rational, ScalarKeyframe, convert_frames};
use std::collections::BTreeSet;

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_jl_cut_offsets(
    v_start: i64,
    v_end: i64,
    v_src_in: i64,
    v_src_out: i64,
    src_dur: i64,
    src_fps: Rational,
    seq_fps: Rational,
    speed_abs: f64,
    reversed: bool,
    in_off: Option<&TimeValue>,
    out_off: Option<&TimeValue>,
    item_path: &str,
    clamp: bool,
    diags: &mut Vec<Diagnostic>,
) -> (i64, i64, i64, i64) {
    let mut a_start = v_start;
    let mut a_end = v_end;
    let mut a_in = v_src_in;
    let mut a_out = v_src_out;
    let eff_speed = speed_abs.max(0.01);

    if let Some(io) = in_off {
        match io.to_relative_frames(seq_fps) {
            Ok(delta_seq) => {
                let delta_src =
                    (convert_frames(delta_seq, seq_fps, src_fps) as f64 * eff_speed).round() as i64;
                let mut new_start = v_start + delta_seq;
                if !reversed {
                    let mut new_in = v_src_in + delta_src;
                    if new_start < 0 {
                        let shift = -new_start;
                        new_start = 0;
                        new_in += (convert_frames(shift, seq_fps, src_fps) as f64 * eff_speed)
                            .round() as i64;
                    }
                    if new_in < 0 {
                        let msg = format!(
                            "J-cut audio_in_offset exceeds available source head handle ({v_src_in}f)"
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                -((convert_frames(v_src_in, src_fps, seq_fps) as f64) / eff_speed)
                                    .round() as i64;
                            new_start = (v_start + clamped_delta_seq).max(0);
                            new_in = 0;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            return (v_start, v_end, v_src_in, v_src_out);
                        }
                    }
                    a_start = new_start;
                    a_in = new_in;
                } else {
                    // Reversed playback runs backward from `v_src_out` down to `v_src_in`:
                    // head handle is above `v_src_out` up to `src_dur`.
                    let mut new_out = v_src_out - delta_src;
                    if new_start < 0 {
                        let shift = -new_start;
                        new_start = 0;
                        new_out -= (convert_frames(shift, seq_fps, src_fps) as f64 * eff_speed)
                            .round() as i64;
                    }
                    if new_out > src_dur {
                        let avail = (src_dur - v_src_out).max(0);
                        let msg = format!(
                            "J-cut audio_in_offset exceeds available reversed source head handle ({avail}f remaining)"
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                -((convert_frames(avail, src_fps, seq_fps) as f64) / eff_speed)
                                    .round() as i64;
                            new_start = (v_start + clamped_delta_seq).max(0);
                            new_out = src_dur;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_in_offset")),
                                msg,
                            ));
                            return (v_start, v_end, v_src_in, v_src_out);
                        }
                    }
                    a_start = new_start;
                    a_out = new_out;
                }
            }
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{item_path}.audio_in_offset")),
                e,
            )),
        }
    }

    if let Some(oo) = out_off {
        match oo.to_relative_frames(seq_fps) {
            Ok(delta_seq) => {
                let delta_src =
                    (convert_frames(delta_seq, seq_fps, src_fps) as f64 * eff_speed).round() as i64;
                let mut new_end = v_end + delta_seq;
                if !reversed {
                    let mut new_out = v_src_out + delta_src;
                    if new_out > src_dur {
                        let msg = format!(
                            "L-cut audio_out_offset exceeds available source tail handle ({}f remaining)",
                            src_dur - v_src_out
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                ((convert_frames(src_dur - v_src_out, src_fps, seq_fps) as f64)
                                    / eff_speed)
                                    .round() as i64;
                            new_end = v_end + clamped_delta_seq;
                            new_out = src_dur;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            return (a_start, v_end, a_in, v_src_out);
                        }
                    }
                    a_end = new_end;
                    a_out = new_out;
                } else {
                    // Reversed tail handle extends downward from `v_src_in` toward `0`.
                    let mut new_in = v_src_in - delta_src;
                    if new_in < 0 {
                        let msg = format!(
                            "L-cut audio_out_offset exceeds available reversed source tail handle ({v_src_in}f)"
                        );
                        if clamp {
                            diags.push(Diagnostic::warning(
                                "JL_CUT_CLAMPED",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            let clamped_delta_seq =
                                ((convert_frames(v_src_in, src_fps, seq_fps) as f64) / eff_speed)
                                    .round() as i64;
                            new_end = v_end + clamped_delta_seq;
                            new_in = 0;
                        } else {
                            diags.push(Diagnostic::error(
                                "INSUFFICIENT_HANDLE",
                                Some(format!("{item_path}.audio_out_offset")),
                                msg,
                            ));
                            return (a_start, v_end, v_src_in, a_out);
                        }
                    }
                    a_end = new_end;
                    a_in = new_in;
                }
            }
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{item_path}.audio_out_offset")),
                e,
            )),
        }
    }

    if a_end <= a_start || a_out <= a_in {
        diags.push(Diagnostic::error(
            "INVALID_JL_CUT",
            Some(item_path.into()),
            "J/L-cut audio offsets produced zero/negative audio clip duration",
        ));
        return (v_start, v_end, v_src_in, v_src_out);
    }

    (a_start, a_end, a_in, a_out)
}

pub(super) fn apply_ducking_keyframes(
    clip: &mut Clip,
    raw_intervals: &[(i64, i64)],
    duck_db: f64,
    ramp_sec: f64,
    seq_fps: Rational,
) {
    let fps_f = seq_fps.as_f64();
    let clip_start_sec = clip.start_frame as f64 / fps_f;
    let clip_dur_sec = clip.duration_frames() as f64 / fps_f;
    if clip_dur_sec <= 0.05 {
        return;
    }

    // Clip intervals to [0, clip_dur_sec] in clip-local seconds and merge gaps <= 2 * ramp_sec
    let mut local: Vec<(f64, f64)> = raw_intervals
        .iter()
        .filter_map(|&(s, e)| {
            let ls = (s as f64 / fps_f - clip_start_sec).max(0.0);
            let le = (e as f64 / fps_f - clip_start_sec).min(clip_dur_sec);
            if le > ls + 0.02 { Some((ls, le)) } else { None }
        })
        .collect();
    if local.is_empty() {
        return;
    }
    local.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in local {
        if let Some(last) = merged.last_mut()
            && s <= last.1 + ramp_sec * 2.0
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }

    let base_db = clip.volume_db;
    let ducked_db = (base_db + duck_db).clamp(-96.0, 24.0);
    let mut kfs: Vec<ScalarKeyframe> = Vec::new();
    let push_kf = |kfs: &mut Vec<ScalarKeyframe>, t: f64, v: f64| {
        let tc = t.clamp(0.0, clip_dur_sec);
        if let Some(last) = kfs.last_mut()
            && (last.time_sec - tc).abs() < 1e-4
        {
            last.value = v;
            return;
        }
        kfs.push(ScalarKeyframe {
            time_sec: (tc * 1000.0).round() / 1000.0,
            value: v,
            interpolation: Default::default(),
        });
    };

    for (s, e) in merged {
        let pre = (s - ramp_sec).max(0.0);
        let post = (e + ramp_sec).min(clip_dur_sec);
        if pre > 0.0 {
            push_kf(&mut kfs, pre, base_db);
        }
        push_kf(&mut kfs, s, ducked_db);
        push_kf(&mut kfs, e, ducked_db);
        if post < clip_dur_sec {
            push_kf(&mut kfs, post, base_db);
        }
    }

    if kfs.len() >= 2 {
        clip.volume_keyframes = kfs;
    }
}

pub(super) fn roll_trim_spine_audio(clips: &mut [Clip], seq_fps: Rational, l_cut_ids: &BTreeSet<String>) {
    for i in 1..clips.len() {
        let (left, right) = clips.split_at_mut(i);
        let prev = &mut left[i - 1];
        let cur = &mut right[0];
        if cur.start_frame < prev.end_frame && cur.start_frame > prev.start_frame {
            let trim_seq = prev.end_frame.saturating_sub(cur.start_frame);
            if l_cut_ids.contains(&prev.id) && prev.end_frame < cur.end_frame {
                // L-cut roll: prev extended into cur, so trim cur's head forward to prev.end_frame
                let cur_speed = (cur.speed_percent.abs() / 100.0).clamp(0.01, 1000.0);
                let trim_src = (convert_frames(trim_seq, seq_fps, cur.source_fps) as f64
                    * cur_speed)
                    .round()
                    .clamp(0.0, (i64::MAX / 2) as f64) as i64;
                if cur.reversed {
                    if cur.source_out_frame.saturating_sub(trim_src) > cur.source_in_frame {
                        cur.start_frame = prev.end_frame;
                        cur.source_out_frame = cur.source_out_frame.saturating_sub(trim_src);
                        continue;
                    }
                } else if cur.source_in_frame.saturating_add(trim_src) < cur.source_out_frame {
                    cur.start_frame = prev.end_frame;
                    cur.source_in_frame = cur.source_in_frame.saturating_add(trim_src);
                    continue;
                }
            }
            // J-cut roll: trim prev's tail back to cur.start_frame
            let prev_speed = (prev.speed_percent.abs() / 100.0).clamp(0.01, 1000.0);
            let trim_src = (convert_frames(trim_seq, seq_fps, prev.source_fps) as f64 * prev_speed)
                .round()
                .clamp(0.0, (i64::MAX / 2) as f64) as i64;
            if prev.reversed {
                if prev.source_in_frame.saturating_add(trim_src) < prev.source_out_frame {
                    prev.end_frame = cur.start_frame;
                    prev.source_in_frame = prev.source_in_frame.saturating_add(trim_src);
                }
            } else if prev.source_out_frame.saturating_sub(trim_src) > prev.source_in_frame {
                prev.end_frame = cur.start_frame;
                prev.source_out_frame = prev.source_out_frame.saturating_sub(trim_src);
            }
        }
    }
}
