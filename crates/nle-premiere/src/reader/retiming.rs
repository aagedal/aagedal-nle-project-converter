use super::resolve_node;
use crate::lumetri::{child_text, find_descendant};
use nle_core::{ADOBE_TICKS_PER_SECOND, Rational, SpeedKeyframe, slice_speed_curve};
use roxmltree::Node;
use std::collections::HashMap;

pub(super) struct NativePremiereTimeRemap {
    pub(super) speed_percent: f64,
    pub(super) reversed: bool,
    pub(super) speed_keyframes: Vec<SpeedKeyframe>,
    pub(super) source_min_sec: f64,
    pub(super) source_max_sec: f64,
    pub(super) media_dur_sec: f64,
}

/// Parse Premiere Pro's native `<Clip><TimeRemapping ObjectRef="..."/>` (`<TimeRemapping>` ->
/// `<TimeComponentParam><Keyframes>`) and compose it with `<Clip><InPoint>`, `<OutPoint>`,
/// `<PlaybackSpeed>`, and `<PlayBackwards>`.
///
/// Premiere's `<TimeComponentParam><Keyframes>` stores `u_ticks,source_sec,ktype,0,0,0,0,0` where:
/// - `u_ticks / 254_016_000_000` is the remap-domain time `u` (seconds) spanning `[0, U_max]`
/// - `source_sec` is the source media timestamp (seconds) spanning `[0, UpperBound]`
/// - `ktype == 6` is a sharp linear corner knot
/// - `ktype == 7` followed by `ktype == 8` is a split speed-ramp ease transition `[u_a, u_b]`
///   whose incoming/outgoing tangent lines intersect at the exact midpoint `u_mid = (u_a + u_b) / 2`
///   with symmetric ease duration `half = (u_b - u_a) / 2`.
///
/// `<Clip><InPoint>` and `<OutPoint>` trim the curve in `u`-space, and static `<PlaybackSpeed>` /
/// `<PlayBackwards>` step through `[InPoint, OutPoint]` forward (`u(t) = u_in + t * s`) or
/// backward (`u(t) = u_out - t * s`).
#[allow(clippy::too_many_arguments)]
pub(super) fn parse_native_clip_time_remapping(
    tr_node: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
    raw_in_ticks: Option<i64>,
    raw_out_ticks: Option<i64>,
    source_in_frame: i64,
    source_fps: Rational,
    clip_dur_sec: f64,
    static_speed: f64,
    static_reversed: bool,
) -> Option<NativePremiereTimeRemap> {
    let kf_param = tr_node
        .children()
        .find(|n| n.has_tag_name("Keyframes"))
        .and_then(|r| resolve_node(r, by_id, by_uid))?;

    let media_dur_sec = child_text(kf_param, "UpperBound")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);

    let raw_kfs = child_text(kf_param, "Keyframes")?;
    let mut raw_pts: Vec<(f64, f64, i32)> = Vec::new();
    for seg in raw_kfs.split(';') {
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let ktype = parts
            .next()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(6);
        if let (Ok(u_ticks), Ok(src_sec)) =
            (t_str.trim().parse::<i64>(), v_str.trim().parse::<f64>())
            && src_sec.is_finite()
        {
            let u_sec = (u_ticks as f64) / (ADOBE_TICKS_PER_SECOND as f64);
            raw_pts.push((u_sec, src_sec, ktype));
        }
    }
    if raw_pts.len() < 2 {
        return None;
    }
    raw_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Reconstruct canonical corner knots from sharp (type 6) and split-ease (type 7 -> 8) keyframes.
    let mut knots: Vec<SpeedKeyframe> = Vec::with_capacity(raw_pts.len());
    let mut i = 0usize;
    while i < raw_pts.len() {
        let (u_a, s_a, kt_a) = raw_pts[i];
        if kt_a == 7 && i + 1 < raw_pts.len() && raw_pts[i + 1].2 == 8 {
            let (u_b, _s_b, _) = raw_pts[i + 1];
            let dt_ease = (u_b - u_a).max(0.0);
            let half = 0.5 * dt_ease;
            // Incoming segment slope before type-7 keyframe
            let s_in = if i > 0 {
                let (u_prev, s_prev, _) = raw_pts[i - 1];
                let du = u_a - u_prev;
                if du.abs() > 1e-6 {
                    (s_a - s_prev) / du
                } else {
                    1.0
                }
            } else {
                1.0
            };
            let u_mid = u_a + half;
            let s_mid = s_a + s_in * half;
            knots.push(SpeedKeyframe::eased(u_mid, s_mid, half, half));
            i += 2;
        } else {
            knots.push(SpeedKeyframe::linear(u_a, s_a));
            i += 1;
        }
    }
    if knots.len() < 2 {
        return None;
    }

    let ps = if static_speed.is_finite() && static_speed > 1e-5 {
        static_speed
    } else {
        1.0
    };
    let u_in = raw_in_ticks
        .map(|t| (t.max(0) as f64) / (ADOBE_TICKS_PER_SECOND as f64))
        .unwrap_or_else(|| (source_in_frame.max(0) as f64) / source_fps.as_f64().max(1.0));
    let u_span_from_clip = raw_out_ticks
        .zip(raw_in_ticks)
        .map(|(o, i_t)| (o.saturating_sub(i_t) as f64) / (ADOBE_TICKS_PER_SECOND as f64))
        .filter(|d| d.is_finite() && *d > 1e-4);
    let effective_u_dur = u_span_from_clip.unwrap_or(clip_dur_sec * ps);
    if effective_u_dur <= 1e-6 {
        return None;
    }

    let sliced = slice_speed_curve(&knots, u_in, effective_u_dur)?;
    let time_scale = clip_dur_sec / effective_u_dur;

    let (speed_percent, reversed, speed_keyframes) = if !static_reversed {
        let avg_spd = sliced.speed_percent / time_scale;
        let kfs: Vec<SpeedKeyframe> = sliced
            .speed_keyframes
            .into_iter()
            .map(|k| {
                SpeedKeyframe::eased(
                    k.timeline_sec * time_scale,
                    k.source_sec,
                    k.ease_in_sec * time_scale,
                    k.ease_out_sec * time_scale,
                )
            })
            .collect();
        (avg_spd, avg_spd < 0.0, kfs)
    } else {
        // Static PlayBackwards traverses u from u_out down to u_in as timeline tau goes 0 -> clip_dur_sec.
        let avg_spd = -sliced.speed_percent / time_scale;
        let kfs: Vec<SpeedKeyframe> = sliced
            .speed_keyframes
            .into_iter()
            .rev()
            .map(|k| {
                SpeedKeyframe::eased(
                    ((effective_u_dur - k.timeline_sec) * time_scale).clamp(0.0, clip_dur_sec),
                    k.source_sec,
                    k.ease_out_sec * time_scale,
                    k.ease_in_sec * time_scale,
                )
            })
            .collect();
        (avg_spd, avg_spd < 0.0, kfs)
    };

    Some(NativePremiereTimeRemap {
        speed_percent,
        reversed,
        speed_keyframes,
        source_min_sec: sliced.source_min_sec,
        source_max_sec: sliced.source_max_sec,
        media_dur_sec,
    })
}

/// Parse legacy/synthetic `AE.ADBE Time Remapping` component `Speed` keyframe curve into
/// canonical `(average_speed_percent, reversed, speed_keyframes)` mapping clip-local timeline seconds
/// to source media seconds.
#[allow(clippy::too_many_arguments)]
pub(super) fn parse_time_remapping_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    clip_start_frame: i64,
    clip_end_frame: i64,
    source_in_frame: i64,
    source_in_ticks: Option<i64>,
    source_fps: Rational,
    seq_fps: Rational,
) -> Option<(f64, bool, Vec<SpeedKeyframe>)> {
    let params_sec = find_descendant(component, "Params")?;
    let fps_f = seq_fps.as_f64().max(1.0);
    let src_fps_f = if source_fps.num > 0 && source_fps.den > 0 {
        source_fps.as_f64()
    } else {
        fps_f
    };
    let clip_dur_sec = (clip_end_frame.saturating_sub(clip_start_frame).max(1) as f64) / fps_f;
    let start_ticks = seq_fps.frames_to_adobe_ticks(clip_start_frame.max(0));
    let end_ticks =
        seq_fps.frames_to_adobe_ticks(clip_end_frame.max(clip_start_frame.saturating_add(1)));
    let dur_ticks = end_ticks.saturating_sub(start_ticks).max(1);
    let in_ticks =
        source_in_ticks.unwrap_or_else(|| source_fps.frames_to_adobe_ticks(source_in_frame.max(0)));

    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name").unwrap_or_default();
        if pid != "1" && !pname.eq_ignore_ascii_case("speed") {
            continue;
        }

        let raw_kfs = child_text(p, "Keyframes").unwrap_or_default();
        let mut raw_points: Vec<(i64, f64)> = Vec::new();
        for seg in raw_kfs.split(';') {
            let trimmed = seg.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.split(',');
            let Some(t_str) = parts.next() else { continue };
            let Some(v_str) = parts.next() else { continue };
            if let (Ok(t_ticks), Ok(val)) =
                (t_str.trim().parse::<i64>(), v_str.trim().parse::<f64>())
                && val.is_finite()
            {
                raw_points.push((t_ticks, val));
            }
        }
        if raw_points.len() < 2 {
            continue;
        }
        raw_points.sort_by_key(|(t, _)| *t);
        raw_points.dedup_by_key(|(t, _)| *t);
        if raw_points.len() < 2 {
            continue;
        }

        // Determine whether values are stored as percentage (100 = 1x) or speed ratio (1.0 = 1x).
        let units = child_text(p, "UnitsString").unwrap_or_default();
        let upper_bound = child_text(p, "UpperBound")
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let values_are_percent = units.contains('%')
            || upper_bound >= 100.0
            || raw_points.iter().any(|(_, v)| v.abs() > 10.0);

        // Normalize timestamps to clip-local seconds (supporting 0-based clip-local,
        // timeline-domain [start_ticks, end_ticks], or source-domain [in_ticks, in_ticks+dur_ticks]).
        let first_t = raw_points[0].0;
        let last_t = raw_points.last().unwrap().0;
        let tol = ADOBE_TICKS_PER_SECOND / 2;
        let shift_ticks = if first_t >= 0 && last_t <= dur_ticks.saturating_add(tol) {
            0
        } else if start_ticks > 0
            && first_t >= start_ticks.saturating_sub(tol)
            && last_t <= end_ticks.saturating_add(tol)
        {
            start_ticks
        } else if in_ticks > 0
            && first_t >= in_ticks.saturating_sub(tol)
            && last_t <= in_ticks.saturating_add(dur_ticks).saturating_add(tol)
        {
            in_ticks
        } else if (first_t as f64 / ADOBE_TICKS_PER_SECOND as f64) > clip_dur_sec * 0.99 {
            first_t
        } else {
            0
        };

        let mut speed_pts: Vec<(f64, f64)> = raw_points
            .into_iter()
            .map(|(t, v)| {
                let t_sec = (t.saturating_sub(shift_ticks) as f64 / ADOBE_TICKS_PER_SECOND as f64)
                    .clamp(0.0, clip_dur_sec);
                let spd_pct = if values_are_percent { v } else { v * 100.0 };
                (t_sec, spd_pct)
            })
            .collect();

        // Ensure endpoints cover [0.0, clip_dur_sec].
        if speed_pts[0].0 > 1e-4 {
            let first_spd = speed_pts[0].1;
            speed_pts.insert(0, (0.0, first_spd));
        }
        if let Some(&(last_sec, last_spd)) = speed_pts.last()
            && clip_dur_sec - last_sec > 1e-4
        {
            speed_pts.push((clip_dur_sec, last_spd));
        }

        // Integrate piecewise-linear speed(t) -> source_sec(t) starting at clip source in-point.
        let mut cur_src_sec = if let Some(in_t) = source_in_ticks {
            (in_t.max(0) as f64) / (ADOBE_TICKS_PER_SECOND as f64)
        } else {
            (source_in_frame.max(0) as f64) / src_fps_f
        };
        let mut curve: Vec<SpeedKeyframe> = Vec::with_capacity(speed_pts.len());
        curve.push(SpeedKeyframe::linear(speed_pts[0].0, cur_src_sec));

        for win in speed_pts.windows(2) {
            let (t0, s0) = win[0];
            let (t1, s1) = win[1];
            let dt = (t1 - t0).max(0.0);
            // Step speed transitions (e.g. 1-tick hold pairs) switch speed instantaneously
            // without emitting a duplicate timestamp into the canonical curve.
            if dt < 1e-6 {
                continue;
            }
            if (s1 - s0).abs() > 1.0 {
                // Subdivide sloped speed ramps parabolically so acceleration/deceleration curves
                // don't collapse to flat constant-speed chords.
                let steps = 4usize;
                for step in 1..=steps {
                    let u = (step as f64) / (steps as f64);
                    let seg_t = t0 + u * dt;
                    let seg_src = cur_src_sec + (u * dt) * (s0 + 0.5 * u * (s1 - s0)) / 100.0;
                    curve.push(SpeedKeyframe::linear(seg_t, seg_src));
                }
                cur_src_sec += dt * 0.5 * (s0 + s1) / 100.0;
            } else {
                let avg_ratio = 0.5 * (s0 + s1) / 100.0;
                cur_src_sec += dt * avg_ratio;
                curve.push(SpeedKeyframe::linear(t1, cur_src_sec));
            }
        }

        let total_dt = (curve.last().unwrap().timeline_sec - curve[0].timeline_sec).max(1e-6);
        let total_dv = curve.last().unwrap().source_sec - curve[0].source_sec;
        let avg_speed = (total_dv / total_dt) * 100.0;
        let reversed = avg_speed < 0.0;
        let kfs = if curve.len() > 2 { curve } else { Vec::new() };
        return Some((avg_speed, reversed, kfs));
    }

    None
}
