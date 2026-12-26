use crate::error::Diagnostic;
use crate::spec::{MarkerSpec, TransformSpec, TransitionSpec};
use crate::time::{ResolvedSpan, TimeValue};
use nle_core::{BlendMode, Clip, Marker, MarkerScope, MotionTransform, Rational, Track, TrackKind, Transition};
use std::collections::BTreeMap;

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_video_styling(
    clip: &mut Clip,
    transform: Option<&TransformSpec>,
    opacity: Option<f64>,
    blend_mode: Option<&str>,
    fade_in: Option<&TimeValue>,
    fade_out: Option<&TimeValue>,
    color: Option<&str>,
    note: Option<&str>,
    seq_fps: Rational,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if let Some(t) = transform {
        clip.motion = MotionTransform {
            scale: t.scale.unwrap_or(100.0),
            scale_y: t.scale_y,
            position_x: t.position_x.unwrap_or(0.0),
            position_y: t.position_y.unwrap_or(0.0),
            rotation: t.rotation.unwrap_or(0.0),
            crop_left: t.crop_left.unwrap_or(0.0),
            crop_right: t.crop_right.unwrap_or(0.0),
            crop_top: t.crop_top.unwrap_or(0.0),
            crop_bottom: t.crop_bottom.unwrap_or(0.0),
            flip_h: t.flip_h,
            flip_v: t.flip_v,
            ..Default::default()
        };
    }
    if let Some(op) = opacity {
        clip.opacity = op.clamp(0.0, 100.0);
    }
    if let Some(bm) = blend_mode {
        if let Some(parsed) = BlendMode::parse_name(bm) {
            clip.blend_mode = parsed;
        } else {
            diags.push(Diagnostic::warning(
                "UNKNOWN_BLEND_MODE",
                Some(format!("{diag_path}.blend_mode")),
                format!("Unrecognized blend_mode '{bm}'; using Normal"),
            ));
        }
    }
    if let Some(fi) = fade_in {
        match fi.to_relative_frames(seq_fps) {
            Ok(f) => clip.fade_in_frames = f.max(0),
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{diag_path}.fade_in")),
                e,
            )),
        }
    }
    if let Some(fo) = fade_out {
        match fo.to_relative_frames(seq_fps) {
            Ok(f) => clip.fade_out_frames = f.max(0),
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{diag_path}.fade_out")),
                e,
            )),
        }
    }
    if let Some(col) = color {
        apply_clip_color(clip, col, diag_path, diags);
    }
    if let Some(n) = note {
        clip.markers.push(Marker {
            frame: 0,
            duration_frames: 0,
            name: n.to_string(),
            comment: String::new(),
            color: color.unwrap_or("blue").to_string(),
            scope: MarkerScope::Clip,
            ..Default::default()
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_audio_styling(
    clip: &mut Clip,
    volume_db: Option<f64>,
    pan: Option<f64>,
    pitch_semitones: Option<f64>,
    fade_in: Option<&TimeValue>,
    fade_out: Option<&TimeValue>,
    color: Option<&str>,
    seq_fps: Rational,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if let Some(v) = volume_db {
        clip.volume_db = v.clamp(-96.0, 24.0);
    }
    if let Some(p) = pan {
        clip.pan = p.clamp(-100.0, 100.0);
    }
    if let Some(ps) = pitch_semitones {
        clip.pitch_semitones = ps.clamp(-24.0, 24.0);
    }
    if let Some(fi) = fade_in {
        match fi.to_relative_frames(seq_fps) {
            Ok(f) => clip.fade_in_frames = f.max(0),
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{diag_path}.fade_in")),
                e,
            )),
        }
    }
    if let Some(fo) = fade_out {
        match fo.to_relative_frames(seq_fps) {
            Ok(f) => clip.fade_out_frames = f.max(0),
            Err(e) => diags.push(Diagnostic::error(
                "INVALID_TIME",
                Some(format!("{diag_path}.fade_out")),
                e,
            )),
        }
    }
    if let Some(col) = color {
        apply_clip_color(clip, col, diag_path, diags);
    }
}

fn apply_clip_color(clip: &mut Clip, color: &str, diag_path: &str, diags: &mut Vec<Diagnostic>) {
    let preset = match color.trim().to_ascii_lowercase().as_str() {
        "purple" | "violet" => Some(0u8),
        "blue" | "iris" => Some(1),
        "cyan" | "teal" | "mint" => Some(2),
        "pink" | "lavender" | "rose" => Some(3),
        "sky" | "navy" => Some(4),
        "green" | "forest" => Some(5),
        "lime" => Some(6),
        "yellow" | "lemon" | "cream" => Some(9),
        "red" | "apricot" => Some(10),
        "magenta" => Some(12),
        "orange" | "sand" => Some(13),
        "brown" | "tan" => Some(15),
        "white" => Some(11),
        _ => None,
    };
    if let Some(idx) = preset {
        clip.label_preset_index = Some(idx);
        clip.label_name = Some(format!("BE.Prefs.LabelColors.{idx}"));
    } else {
        diags.push(Diagnostic::warning(
            "UNKNOWN_COLOR",
            Some(format!("{diag_path}.color")),
            format!("Unrecognized color '{color}'"),
        ));
    }
}

pub(super) fn attach_transition_if_present(
    track: &mut Track,
    spec: Option<&TransitionSpec>,
    cut_frame: i64,
    seq_fps: Rational,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let Some(ts) = spec else {
        return;
    };
    let dur = match ts.duration.to_relative_frames(seq_fps) {
        Ok(f) if f > 0 => f,
        Ok(_) => {
            diags.push(Diagnostic::warning(
                "INVALID_TRANSITION_DURATION",
                Some(diag_path.into()),
                "Transition duration must be > 0; skipping",
            ));
            return;
        }
        Err(e) => {
            diags.push(Diagnostic::error("INVALID_TIME", Some(diag_path.into()), e));
            return;
        }
    };
    let align = ts
        .alignment
        .as_deref()
        .unwrap_or("center")
        .to_ascii_lowercase();
    let (start_f, end_f) = match align.as_str() {
        "start" => (cut_frame, cut_frame + dur),
        "end" => ((cut_frame - dur).max(0), cut_frame),
        _ => {
            let half = dur / 2;
            let s = (cut_frame - half).max(0);
            (s, s + dur)
        }
    };
    let (name, effect_id) = ts.kind.canonical_name_and_id();
    track.transitions.push(Transition {
        name: name.to_string(),
        effect_id: effect_id.to_string(),
        start_frame: start_f,
        end_frame: end_f,
        alignment: align,
        ..Default::default()
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_marker(
    m: &MarkerSpec,
    scope: MarkerScope,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    clip_start_frame: Option<i64>,
    anchors: &BTreeMap<String, ResolvedSpan>,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<Marker> {
    let frame = match m.at.resolve(seq_fps, seq_start_tc_frame, anchors) {
        Ok(f) => {
            if let Some(clip_start) = clip_start_frame
                && m.at.is_symbolic()
            {
                f.saturating_sub(clip_start).max(0)
            } else {
                f.max(0)
            }
        }
        Err(e) => {
            diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{diag_path}.at")), e));
            return None;
        }
    };
    let duration_frames = match &m.duration {
        Some(tv) => match tv.to_relative_frames(seq_fps) {
            Ok(f) => f.max(0),
            Err(e) => {
                diags.push(Diagnostic::error(
                    "INVALID_TIME",
                    Some(format!("{diag_path}.duration")),
                    e,
                ));
                0
            }
        },
        None => 0,
    };
    Some(Marker {
        frame,
        duration_frames,
        name: m.name.clone(),
        comment: m.comment.clone().unwrap_or_default(),
        color: m.color.clone().unwrap_or_else(|| "blue".to_string()),
        scope,
        ..Default::default()
    })
}

pub(super) fn check_track_overlaps(
    sorted_clips: &[Clip],
    track_label: &str,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    for pair in sorted_clips.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if b.start_frame < a.end_frame {
            diags.push(Diagnostic::error(
                "CLIP_OVERLAP",
                Some(diag_path.into()),
                format!(
                    "Overlapping clips on {track_label}: '{}' [{}..{}] overlaps '{}' [{}..{}]",
                    a.name, a.start_frame, a.end_frame, b.name, b.start_frame, b.end_frame
                ),
            ));
        }
    }
}

pub(super) fn parse_speed(raw: f64, diag_path: &str, diags: &mut Vec<Diagnostic>) -> (f64, bool, f64) {
    if !raw.is_finite() {
        diags.push(Diagnostic::error(
            "INVALID_SPEED",
            Some(format!("{diag_path}.speed")),
            "Clip speed must be finite",
        ));
        return (100.0, false, 1.0);
    }
    let abs = raw.abs();
    if abs < 1e-6 {
        (0.0, false, 0.0)
    } else if !(0.01..=1000.0).contains(&abs) {
        diags.push(Diagnostic::error(
            "INVALID_SPEED",
            Some(format!("{diag_path}.speed")),
            format!("Clip speed ({raw}) must be 0 (freeze) or have magnitude in 0.01..=1000.0"),
        ));
        (100.0, false, 1.0)
    } else if raw < 0.0 {
        (abs * 100.0, true, abs)
    } else {
        (abs * 100.0, false, abs)
    }
}

pub(super) fn ensure_track<'a>(
    map: &'a mut BTreeMap<usize, Track>,
    index: usize,
    kind: TrackKind,
    name: &str,
    audio_channels: u32,
) -> &'a mut Track {
    map.entry(index).or_insert_with(|| Track {
        index,
        kind,
        name: name.to_string(),
        enabled: true,
        locked: false,
        muted: false,
        solo: false,
        audio_channels,
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        clips: Vec::new(),
        transitions: Vec::new(),
        markers: Vec::new(),
    })
}

pub(super) fn register_anchor(
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    id: &str,
    start_frame: i64,
    end_frame: i64,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    if anchors.contains_key(id) {
        diags.push(Diagnostic::warning(
            "DUPLICATE_ANCHOR_ID",
            Some(format!("{diag_path}.id")),
            format!("Duplicate anchor id '{id}'; later definition overwrites earlier one"),
        ));
    }
    anchors.insert(
        id.to_string(),
        ResolvedSpan {
            start_frame,
            end_frame,
        },
    );
}
