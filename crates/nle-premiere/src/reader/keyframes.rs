use crate::lumetri::{child_text, find_descendant};
use nle_core::{ADOBE_TICKS_PER_SECOND, KeyframeInterpolation, PointKeyframe, ScalarKeyframe};
use roxmltree::Node;
use std::collections::HashMap;

pub(super) struct PremiereKeyframeCtx {
    pub(super) start_ticks: i64,
    pub(super) end_ticks: i64,
    pub(super) in_ticks: i64,
    pub(super) out_ticks: i64,
    pub(super) speed_factor: f64,
    pub(super) clip_dur_sec: f64,
}

impl PremiereKeyframeCtx {
    /// Returns `(origin_ticks, is_timeline_domain)`.
    pub(super) fn normalize_ticks(&self, raw_ticks: &[i64]) -> (i64, bool) {
        let Some(&first) = raw_ticks.first() else {
            return (0, false);
        };
        let Some(&last) = raw_ticks.last() else {
            return (0, false);
        };
        let tol = ADOBE_TICKS_PER_SECOND / 2;
        let local_max_ticks = ((self.clip_dur_sec * self.speed_factor.max(1e-4) + 0.5)
            * ADOBE_TICKS_PER_SECOND as f64)
            .round() as i64;
        if self.out_ticks > self.in_ticks
            && first >= self.in_ticks.saturating_sub(tol)
            && last <= self.out_ticks.saturating_add(tol)
        {
            (self.in_ticks, false)
        } else if self.start_ticks > 0
            && first >= self.start_ticks.saturating_sub(tol)
            && last <= self.end_ticks.saturating_add(tol)
        {
            (self.start_ticks, true)
        } else if self.out_ticks > self.in_ticks
            && self.in_ticks > 0
            && last >= self.in_ticks.saturating_sub(tol)
            && first <= self.out_ticks.saturating_add(tol)
            && !(first >= 0 && last <= local_max_ticks)
        {
            (self.in_ticks, false)
        } else if (first as f64 / ADOBE_TICKS_PER_SECOND as f64) > self.clip_dur_sec * 1.05 {
            (first, false)
        } else {
            (0, false)
        }
    }

    pub(super) fn ticks_to_local_sec(&self, t: i64, origin: i64, is_timeline_domain: bool) -> f64 {
        let dt_ticks = t.saturating_sub(origin) as f64;
        let denom = if is_timeline_domain {
            ADOBE_TICKS_PER_SECOND as f64
        } else {
            (ADOBE_TICKS_PER_SECOND as f64) * self.speed_factor.max(1e-4)
        };
        (dt_ticks / denom).clamp(0.0, self.clip_dur_sec)
    }
}

pub(super) fn parse_premiere_kf_interp(ktype: Option<&str>) -> KeyframeInterpolation {
    match ktype.map(str::trim) {
        Some("4") => KeyframeInterpolation::Hold,
        Some("5") => KeyframeInterpolation::Bezier,
        _ => KeyframeInterpolation::Linear,
    }
}

pub(super) fn parse_premiere_scalar_keyframes(raw_kf: &str, ctx: &PremiereKeyframeCtx) -> Vec<ScalarKeyframe> {
    let mut raw: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    for entry in raw_kf.split(';') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let ktype = parts.next();
        let Ok(t_ticks) = t_str.trim().parse::<i64>() else {
            continue;
        };
        let Ok(val) = v_str.trim().parse::<f64>() else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        raw.push((t_ticks, val, parse_premiere_kf_interp(ktype)));
    }
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by_key(|(t, _, _)| *t);
    let ticks_only: Vec<i64> = raw.iter().map(|(t, _, _)| *t).collect();
    let (origin, is_tl) = ctx.normalize_ticks(&ticks_only);
    let mut out: Vec<ScalarKeyframe> = raw
        .into_iter()
        .map(|(t, v, interpolation)| ScalarKeyframe {
            time_sec: ctx.ticks_to_local_sec(t, origin, is_tl),
            value: v,
            interpolation,
        })
        .collect();
    out.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-5 && (a.value - b.value).abs() < 1e-6);
    out
}

pub(super) fn parse_premiere_point_keyframes(raw_kf: &str, ctx: &PremiereKeyframeCtx) -> Vec<PointKeyframe> {
    let mut raw: Vec<(i64, f64, f64, KeyframeInterpolation)> = Vec::new();
    for entry in raw_kf.split(';') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let ktype = parts.next();
        let Ok(t_ticks) = t_str.trim().parse::<i64>() else {
            continue;
        };
        let coords: Vec<f64> = v_str
            .trim()
            .split(':')
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        if coords.len() < 2 || !coords[0].is_finite() || !coords[1].is_finite() {
            continue;
        }
        raw.push((t_ticks, coords[0], coords[1], parse_premiere_kf_interp(ktype)));
    }
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by_key(|(t, _, _, _)| *t);
    let ticks_only: Vec<i64> = raw.iter().map(|(t, _, _, _)| *t).collect();
    let (origin, is_tl) = ctx.normalize_ticks(&ticks_only);
    let mut out: Vec<PointKeyframe> = raw
        .into_iter()
        .map(|(t, x, y, interpolation)| PointKeyframe {
            time_sec: ctx.ticks_to_local_sec(t, origin, is_tl),
            x,
            y,
            interpolation,
        })
        .collect();
    out.dedup_by(|a, b| {
        (a.time_sec - b.time_sec).abs() < 1e-5
            && (a.x - b.x).abs() < 1e-6
            && (a.y - b.y).abs() < 1e-6
    });
    out
}

pub(super) fn parse_opacity_keyframes(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
) -> Option<Vec<ScalarKeyframe>> {
    let params_sec = find_descendant(component, "Params")?;
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name").unwrap_or_default();
        if pid != "1" && !pname.eq_ignore_ascii_case("opacity") {
            continue;
        }
        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        if raw_kf.trim().is_empty() {
            return None;
        }
        let mut kfs = parse_premiere_scalar_keyframes(&raw_kf, ctx);
        for kf in &mut kfs {
            kf.value = kf.value.clamp(0.0, 100.0);
        }
        if !kfs.is_empty() {
            return Some(kfs);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ticks_handles_trimmed_clips_with_off_clip_keyframes() {
        let t = ADOBE_TICKS_PER_SECOND;
        // Tail-trimmed: timeline [0..10s], source [5..15s], keyframes at source [5s, 10s, 16s]
        let ctx_tail = PremiereKeyframeCtx {
            start_ticks: 0,
            end_ticks: 10 * t,
            in_ticks: 5 * t,
            out_ticks: 15 * t,
            speed_factor: 1.0,
            clip_dur_sec: 10.0,
        };
        let (origin, is_tl) = ctx_tail.normalize_ticks(&[5 * t, 10 * t, 16 * t]);
        assert_eq!((origin, is_tl), (5 * t, false));
        assert!((ctx_tail.ticks_to_local_sec(5 * t, origin, is_tl) - 0.0).abs() < 1e-6);
        assert!((ctx_tail.ticks_to_local_sec(10 * t, origin, is_tl) - 5.0).abs() < 1e-6);

        // Head-trimmed: timeline [0..10s], source [20..30s], keyframes at source [18s, 25s, 28s]
        let ctx_head = PremiereKeyframeCtx {
            start_ticks: 0,
            end_ticks: 10 * t,
            in_ticks: 20 * t,
            out_ticks: 30 * t,
            speed_factor: 1.0,
            clip_dur_sec: 10.0,
        };
        let (origin_h, is_tl_h) = ctx_head.normalize_ticks(&[18 * t, 25 * t, 28 * t]);
        assert_eq!((origin_h, is_tl_h), (20 * t, false));
        assert!((ctx_head.ticks_to_local_sec(25 * t, origin_h, is_tl_h) - 5.0).abs() < 1e-6);
        assert!((ctx_head.ticks_to_local_sec(28 * t, origin_h, is_tl_h) - 8.0).abs() < 1e-6);

        // 0-based local keyframes [0s, 5s, 10s] must still remain 0-based
        let (origin_local, is_tl_local) = ctx_tail.normalize_ticks(&[0, 5 * t, 10 * t]);
        assert_eq!((origin_local, is_tl_local), (0, false));
    }
}
