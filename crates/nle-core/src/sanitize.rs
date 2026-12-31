//! Post-parse clamping of timeline coordinates to a range every writer can do arithmetic on.
//!
//! Readers saturate out-of-range values from untrusted project files (e.g. a corrupt
//! `"start_frame": 9223372036854775807` or a `99999999999999/1s` FCPXML offset) instead of
//! failing. Writers then add timecode offsets, multiply by ticks-per-frame, etc., which would
//! overflow (panicking in debug builds, silently wrapping into garbage in release builds).
//! [`clamp_project_timing`] bounds every frame / tick / keyframe-time field once, right after
//! loading, so downstream arithmetic stays well inside `i64`.

use crate::model::{
    Clip, Marker, MotionTransform, PointKeyframe, Project, ScalarKeyframe, Sequence, SpeedKeyframe,
};
use crate::time::Rational;

/// Largest absolute frame coordinate kept (2^28 ≈ 268M frames: ~31 days at 100 fps, ~129 days at
/// 24 fps). Chosen so `frames * ticks_per_frame` (Premiere ticks at ≥ 24 fps) and
/// `frames + timecode_offset` cannot overflow `i64`.
pub const MAX_TIMELINE_FRAMES: i64 = 1 << 28;

/// Largest absolute Premiere-style tick value kept (2^58 ticks ≈ 13 days at 254,016,000,000 ticks/s).
pub const MAX_TIMELINE_TICKS: i64 = 1 << 58;

/// Largest absolute clip-local keyframe / speed-curve time in seconds kept (~115 days).
pub const MAX_TIMELINE_SECONDS: f64 = 1.0e7;

/// Frame-rate bounds: rates outside `[MIN_FPS, MAX_FPS]` or with terms above `MAX_RATE_TERM`
/// would turn `convert_frames` between clip and sequence rates into near-`i64::MAX` frame counts.
const MIN_FPS: f64 = 0.1;
const MAX_FPS: f64 = 1000.0;
const MAX_RATE_TERM: i64 = 1 << 31;

/// Reset an absurd positive frame rate to the default (25 fps). Non-positive rates are left alone:
/// readers use them as "unknown", and every consumer already falls back for them.
fn rate(r: &mut Rational) {
    if r.num <= 0 || r.den <= 0 {
        return;
    }
    let fps = r.as_f64();
    if r.num > MAX_RATE_TERM || r.den > MAX_RATE_TERM || !(MIN_FPS..=MAX_FPS).contains(&fps) {
        *r = Rational::default();
    }
}

#[inline]
fn frames(v: &mut i64) {
    *v = (*v).clamp(-MAX_TIMELINE_FRAMES, MAX_TIMELINE_FRAMES);
}

#[inline]
fn opt_frames(v: &mut Option<i64>) {
    if let Some(x) = v {
        frames(x);
    }
}

#[inline]
fn opt_ticks(v: &mut Option<i64>) {
    if let Some(x) = v {
        *x = (*x).clamp(-MAX_TIMELINE_TICKS, MAX_TIMELINE_TICKS);
    }
}

#[inline]
fn seconds(v: &mut f64) {
    *v = if v.is_nan() {
        0.0
    } else {
        v.clamp(-MAX_TIMELINE_SECONDS, MAX_TIMELINE_SECONDS)
    };
}

fn scalar_keys(keys: &mut [ScalarKeyframe]) {
    for k in keys {
        seconds(&mut k.time_sec);
    }
}

fn point_keys(keys: &mut [PointKeyframe]) {
    for k in keys {
        seconds(&mut k.time_sec);
    }
}

fn speed_keys(keys: &mut [SpeedKeyframe]) {
    for k in keys {
        seconds(&mut k.timeline_sec);
        seconds(&mut k.source_sec);
        seconds(&mut k.ease_in_sec);
        seconds(&mut k.ease_out_sec);
    }
}

fn markers(list: &mut [Marker]) {
    for m in list {
        frames(&mut m.frame);
        frames(&mut m.duration_frames);
    }
}

fn motion(m: &mut MotionTransform) {
    point_keys(&mut m.position_keyframes);
    point_keys(&mut m.anchor_keyframes);
    for keys in [
        &mut m.scale_keyframes,
        &mut m.scale_y_keyframes,
        &mut m.rotation_keyframes,
        &mut m.crop_left_keyframes,
        &mut m.crop_right_keyframes,
        &mut m.crop_top_keyframes,
        &mut m.crop_bottom_keyframes,
    ] {
        scalar_keys(keys);
    }
}

fn clip(c: &mut Clip) {
    rate(&mut c.source_fps);
    frames(&mut c.start_frame);
    frames(&mut c.end_frame);
    frames(&mut c.source_in_frame);
    frames(&mut c.source_out_frame);
    frames(&mut c.fade_in_frames);
    frames(&mut c.fade_out_frames);
    opt_ticks(&mut c.start_ticks);
    opt_ticks(&mut c.end_ticks);
    opt_ticks(&mut c.source_in_ticks);
    opt_ticks(&mut c.source_out_ticks);
    speed_keys(&mut c.speed_keyframes);
    scalar_keys(&mut c.opacity_keyframes);
    scalar_keys(&mut c.volume_keyframes);
    scalar_keys(&mut c.pan_keyframes);
    motion(&mut c.motion);
    markers(&mut c.markers);
}

fn sequence(s: &mut Sequence) {
    rate(&mut s.frame_rate);
    frames(&mut s.duration_frames);
    frames(&mut s.start_tc_frame);
    opt_frames(&mut s.mark_in);
    opt_frames(&mut s.mark_out);
    markers(&mut s.markers);
    for track in s.video_tracks.iter_mut().chain(s.audio_tracks.iter_mut()) {
        for c in &mut track.clips {
            clip(c);
        }
        for t in &mut track.transitions {
            frames(&mut t.start_frame);
            frames(&mut t.end_frame);
        }
    }
    for st in &mut s.subtitle_tracks {
        for cue in &mut st.cues {
            frames(&mut cue.start_frame);
            frames(&mut cue.end_frame);
        }
    }
}

/// Clamp every frame rate and every frame, tick and keyframe-time coordinate in `project` to the writer-safe ranges
/// [`MAX_TIMELINE_FRAMES`], [`MAX_TIMELINE_TICKS`] and [`MAX_TIMELINE_SECONDS`]. Values already
/// in range (every real-world project) are left untouched.
pub fn clamp_project_timing(project: &mut Project) {
    for asset in &mut project.media_assets {
        rate(&mut asset.frame_rate);
        frames(&mut asset.duration_frames);
        frames(&mut asset.source_tc_frame);
        opt_frames(&mut asset.mark_in);
        opt_frames(&mut asset.mark_out);
        markers(&mut asset.markers);
    }
    for seq in &mut project.sequences {
        sequence(seq);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Track, TrackKind};

    #[test]
    fn clamps_out_of_range_values_and_keeps_real_ones() {
        let mut clip = Clip {
            start_frame: i64::MIN,
            end_frame: i64::MAX,
            source_in_frame: 86_400,
            source_in_ticks: Some(i64::MAX),
            source_fps: Rational {
                num: 24_000,
                den: 1001,
            },
            ..Default::default()
        };
        clip.opacity_keyframes
            .push(ScalarKeyframe::linear(f64::NAN, 1.0));
        clip.motion
            .scale_keyframes
            .push(ScalarKeyframe::linear(f64::INFINITY, 100.0));
        let mut track = Track {
            kind: TrackKind::Video,
            ..Default::default()
        };
        track.clips.push(clip);
        let mut project = Project::default();
        project.sequences.push(Sequence {
            id: "s".into(),
            name: "S".into(),
            kind: Default::default(),
            width: 1920,
            height: 1080,
            frame_rate: Rational {
                num: 1,
                den: i64::MAX,
            },
            duration_frames: 100,
            start_tc_frame: 86_400,
            mark_in: Some(i64::MAX),
            mark_out: None,
            video_tracks: vec![track],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: Default::default(),
        });

        clamp_project_timing(&mut project);

        let seq = &project.sequences[0];
        assert_eq!(seq.frame_rate, Rational::default());
        assert_eq!(seq.start_tc_frame, 86_400);
        assert_eq!(seq.mark_in, Some(MAX_TIMELINE_FRAMES));
        let c = &seq.video_tracks[0].clips[0];
        assert_eq!(c.start_frame, -MAX_TIMELINE_FRAMES);
        assert_eq!(c.end_frame, MAX_TIMELINE_FRAMES);
        assert_eq!(c.source_in_frame, 86_400);
        assert_eq!(c.source_in_ticks, Some(MAX_TIMELINE_TICKS));
        assert_eq!(
            c.source_fps,
            Rational {
                num: 24_000,
                den: 1001
            }
        );
        assert_eq!(c.opacity_keyframes[0].time_sec, 0.0);
        assert_eq!(c.motion.scale_keyframes[0].time_sec, MAX_TIMELINE_SECONDS);
    }
}
