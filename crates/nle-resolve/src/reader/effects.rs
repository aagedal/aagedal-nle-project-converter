use crate::binary::{ProtoValue, decode_protobuf, decode_wrapper_hex, hex_decode};
use crate::titles::{
    decode_edit_page_ofx_param, decode_rich_title_blob, decode_solid_color_qcolor,
};
use nle_core::{
    BlendMode, EffectCategory, EffectInstance, EffectParameter, KeyframeInterpolation,
    MotionTransform, PointKeyframe, Rational, RetimeInterpolation, ScalarKeyframe, SolidColorData,
    TitleData, TrackKind,
};

pub(super) struct DecodedResolveEffects {
    pub(super) motion: MotionTransform,
    pub(super) opacity: f64,
    pub(super) opacity_keyframes: Vec<ScalarKeyframe>,
    pub(super) blend_mode: BlendMode,
    pub(super) retime_interpolation: RetimeInterpolation,
    /// Filter 44 Param 92 (`Scaling`): `Some(3)` = Fill, `Some(2)` = Fit, `Some(1)` = Crop, `Some(4)` = Stretch.
    pub(super) scaling_mode: Option<u64>,
    pub(super) volume_db: f64,
    pub(super) volume_keyframes: Vec<ScalarKeyframe>,
    pub(super) pan: f64,
    pub(super) pan_keyframes: Vec<ScalarKeyframe>,
    pub(super) pitch_semitones: f64,
    pub(super) video_fade_in_frames: i64,
    pub(super) video_fade_out_frames: i64,
    pub(super) audio_fade_in_frames: i64,
    pub(super) audio_fade_out_frames: i64,
    pub(super) audio_fade_in_curve: Option<[f64; 2]>,
    pub(super) audio_fade_out_curve: Option<[f64; 2]>,
    pub(super) rich_title: Option<TitleData>,
    pub(super) solid_color: Option<SolidColorData>,
    pub(super) edit_ofx_effects: Vec<EffectInstance>,
}

impl Default for DecodedResolveEffects {
    fn default() -> Self {
        Self {
            motion: MotionTransform::default(),
            opacity: 100.0,
            opacity_keyframes: Vec::new(),
            blend_mode: BlendMode::Normal,
            retime_interpolation: RetimeInterpolation::Default,
            scaling_mode: None,
            volume_db: 0.0,
            volume_keyframes: Vec::new(),
            pan: 0.0,
            pan_keyframes: Vec::new(),
            pitch_semitones: 0.0,
            video_fade_in_frames: 0,
            video_fade_out_frames: 0,
            audio_fade_in_frames: 0,
            audio_fade_out_frames: 0,
            audio_fade_in_curve: None,
            audio_fade_out_curve: None,
            rich_title: None,
            solid_color: None,
            edit_ofx_effects: Vec::new(),
        }
    }
}

/// Compute trailing payload bytes after the value field in a Resolve `param.f10` keyframe record:
/// - `flags & 0x0001 != 0`: +48 bytes (6 × `f64le` Bezier tangent handles; e.g. `0x000D`, `0x0035`)
/// - `flags & 0x0200 != 0`: +8 bytes (`f64le` audio curve tension; e.g. `0x020C`)
fn resolve_f10_extra_bytes(flags: u16) -> usize {
    let mut extra = 0usize;
    if (flags & 0x0001) != 0 {
        extra += 48;
    }
    if (flags & 0x0200) != 0 {
        extra += 8;
    }
    extra
}

/// Decode Resolve's compact `param.f10` scalar keyframe array.
/// Supports linear (`0x000C`, 16 B/entry), Bezier eased (`0x000D`, 64 B/entry — e.g. AI Smart Reframe
/// Pan/Tilt & Dynamic Zoom), and audio curve tension (`0x020C`, 24 B/entry — e.g. Volume keyframes).
/// Returns `(source_frame, value, interpolation)` tuples sorted by frame.
fn decode_resolve_f10_scalar(raw: &[u8]) -> Vec<(i64, f64, KeyframeInterpolation)> {
    if raw.len() < 4 + 16 {
        return Vec::new();
    }
    let body = &raw[4..];
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 16 <= body.len() {
        let frame = i32::from_le_bytes(body[pos..pos + 4].try_into().unwrap()) as i64;
        let flags = u16::from_le_bytes(body[pos + 6..pos + 8].try_into().unwrap());
        if (flags & 0x003C) != 0x000C {
            break;
        }
        let step = 16 + resolve_f10_extra_bytes(flags);
        if pos + step > body.len() {
            break;
        }
        let val = f64::from_le_bytes(body[pos + 8..pos + 16].try_into().unwrap());
        let interp = if (flags & 0x0001) != 0 {
            KeyframeInterpolation::Bezier
        } else {
            KeyframeInterpolation::Linear
        };
        if val.is_finite() {
            out.push((frame, val, interp));
        }
        pos += step;
    }
    out.sort_by_key(|(f, _, _)| *f);
    out
}

/// Decode Resolve's compact `param.f10` 2D point keyframe array (`(flags & 0x003C) == 0x0034`,
/// 24 B/entry linear or 72 B/entry with Bezier handles `0x0035`, used by Filter 4 Param 48
/// `AnchorPoint` and Filter 118 Param 60). Returns `(source_frame, x, y, interpolation)` tuples sorted by frame.
fn decode_resolve_f10_point(raw: &[u8]) -> Vec<(i64, f64, f64, KeyframeInterpolation)> {
    if raw.len() < 4 + 24 {
        return Vec::new();
    }
    let body = &raw[4..];
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 24 <= body.len() {
        let frame = i32::from_le_bytes(body[pos..pos + 4].try_into().unwrap()) as i64;
        let flags = u16::from_le_bytes(body[pos + 6..pos + 8].try_into().unwrap());
        if (flags & 0x003C) != 0x0034 {
            break;
        }
        let step = 24 + resolve_f10_extra_bytes(flags);
        if pos + step > body.len() {
            break;
        }
        let x = f64::from_le_bytes(body[pos + 8..pos + 16].try_into().unwrap());
        let y = f64::from_le_bytes(body[pos + 16..pos + 24].try_into().unwrap());
        let interp = if (flags & 0x0001) != 0 {
            KeyframeInterpolation::Bezier
        } else {
            KeyframeInterpolation::Linear
        };
        if x.is_finite() && y.is_finite() {
            out.push((frame, x, y, interp));
        }
        pos += step;
    }
    out.sort_by_key(|(f, _, _, _)| *f);
    out
}

/// Parse Resolve's `<In>` field (`whole` or `whole|<f64_le_hex>`) preserving sub-frame precision.
pub(super) fn parse_resolve_in_frames_f64(raw: &str) -> Option<f64> {
    let mut parts = raw.trim().split('|');
    let whole = parts.next()?.trim().parse::<i64>().ok()? as f64;
    let frac = parts
        .next()
        .and_then(|hex| hex_decode(hex.trim()).ok())
        .and_then(|bytes| {
            let arr: [u8; 8] = bytes.try_into().ok()?;
            let v = f64::from_le_bytes(arr);
            if v.is_finite() && (0.0..=1.0).contains(&v) {
                Some(v)
            } else {
                None
            }
        })
        .unwrap_or(0.0);
    Some(whole + frac)
}

fn eval_scalar_curve_at(pts: &[(i64, f64, KeyframeInterpolation)], frame: i64) -> f64 {
    if pts.is_empty() {
        return 0.0;
    }
    if frame <= pts[0].0 {
        return pts[0].1;
    }
    let last = pts[pts.len() - 1];
    if frame >= last.0 {
        return last.1;
    }
    for w in pts.windows(2) {
        let (f0, v0, _) = w[0];
        let (f1, v1, _) = w[1];
        if frame >= f0 && frame <= f1 {
            if f1 == f0 {
                return v1;
            }
            let alpha = (frame - f0) as f64 / (f1 - f0) as f64;
            return v0 + (v1 - v0) * alpha;
        }
    }
    last.1
}

fn eval_point_curve_at(pts: &[(i64, f64, f64, KeyframeInterpolation)], frame: i64) -> (f64, f64) {
    if pts.is_empty() {
        return (0.0, 0.0);
    }
    if frame <= pts[0].0 {
        return (pts[0].1, pts[0].2);
    }
    let last = pts[pts.len() - 1];
    if frame >= last.0 {
        return (last.1, last.2);
    }
    for w in pts.windows(2) {
        let (f0, x0, y0, _) = w[0];
        let (f1, x1, y1, _) = w[1];
        if frame >= f0 && frame <= f1 {
            if f1 == f0 {
                return (x1, y1);
            }
            let alpha = (frame - f0) as f64 / (f1 - f0) as f64;
            return (x0 + (x1 - x0) * alpha, y0 + (y1 - y0) * alpha);
        }
    }
    (last.1, last.2)
}

/// Trim a source-frame scalar keyframe curve into clip-local seconds `[0.0, dur / fps]`,
/// linearly interpolating boundary values when keyframes lie outside `[in_frame, in_frame + dur]`.
fn trim_scalar_curve_to_clip(
    pts: &[(i64, f64, KeyframeInterpolation)],
    in_frame: i64,
    dur_frames: i64,
    fps: f64,
) -> Vec<ScalarKeyframe> {
    if pts.is_empty() {
        return Vec::new();
    }
    let out_frame = in_frame.saturating_add(dur_frames.max(1));
    let mut clipped: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let has_before = pts.first().is_some_and(|(f, _, _)| *f < in_frame);
    let has_after = pts.last().is_some_and(|(f, _, _)| *f > out_frame);

    if has_before && !pts.iter().any(|(f, _, _)| *f == in_frame) {
        clipped.push((
            in_frame,
            eval_scalar_curve_at(pts, in_frame),
            KeyframeInterpolation::Linear,
        ));
    }
    for &(f, v, interp) in pts {
        if f >= in_frame && f <= out_frame {
            clipped.push((f, v, interp));
        }
    }
    if has_after && !pts.iter().any(|(f, _, _)| *f == out_frame) {
        clipped.push((
            out_frame,
            eval_scalar_curve_at(pts, out_frame),
            KeyframeInterpolation::Linear,
        ));
    }
    if clipped.is_empty() {
        clipped.push((
            in_frame,
            eval_scalar_curve_at(pts, in_frame),
            KeyframeInterpolation::Linear,
        ));
    }
    clipped.sort_by_key(|(f, _, _)| *f);
    clipped.dedup_by_key(|(f, _, _)| *f);
    clipped
        .into_iter()
        .map(|(f, v, interpolation)| ScalarKeyframe {
            time_sec: (f.saturating_sub(in_frame) as f64 / fps.max(1.0)).max(0.0),
            value: v,
            interpolation,
        })
        .collect()
}

/// Trim a source-frame 2D point keyframe curve into clip-local seconds `[0.0, dur / fps]`.
fn trim_point_curve_to_clip(
    pts: &[(i64, f64, f64, KeyframeInterpolation)],
    in_frame: i64,
    dur_frames: i64,
    fps: f64,
) -> Vec<PointKeyframe> {
    if pts.is_empty() {
        return Vec::new();
    }
    let out_frame = in_frame.saturating_add(dur_frames.max(1));
    let mut clipped: Vec<(i64, f64, f64, KeyframeInterpolation)> = Vec::new();
    let has_before = pts.first().is_some_and(|(f, _, _, _)| *f < in_frame);
    let has_after = pts.last().is_some_and(|(f, _, _, _)| *f > out_frame);

    if has_before && !pts.iter().any(|(f, _, _, _)| *f == in_frame) {
        let (x, y) = eval_point_curve_at(pts, in_frame);
        clipped.push((in_frame, x, y, KeyframeInterpolation::Linear));
    }
    for &(f, x, y, interp) in pts {
        if f >= in_frame && f <= out_frame {
            clipped.push((f, x, y, interp));
        }
    }
    if has_after && !pts.iter().any(|(f, _, _, _)| *f == out_frame) {
        let (x, y) = eval_point_curve_at(pts, out_frame);
        clipped.push((out_frame, x, y, KeyframeInterpolation::Linear));
    }
    if clipped.is_empty() {
        let (x, y) = eval_point_curve_at(pts, in_frame);
        clipped.push((in_frame, x, y, KeyframeInterpolation::Linear));
    }
    clipped.sort_by_key(|(f, _, _, _)| *f);
    clipped.dedup_by_key(|(f, _, _, _)| *f);
    clipped
        .into_iter()
        .map(|(f, x, y, interpolation)| PointKeyframe {
            time_sec: (f.saturating_sub(in_frame) as f64 / fps.max(1.0)).max(0.0),
            x,
            y,
            interpolation,
        })
        .collect()
}

/// Merge two independent source-frame scalar curves (`x` and `y`) onto the sorted union of
/// their timestamps (linearly interpolating the missing axis), then trim to clip-local seconds.
fn merge_xy_curves_to_clip(
    xs: &[(i64, f64, KeyframeInterpolation)],
    ys: &[(i64, f64, KeyframeInterpolation)],
    static_x: f64,
    static_y: f64,
    in_frame: i64,
    dur_frames: i64,
    fps: f64,
) -> Vec<PointKeyframe> {
    let mut frames: Vec<i64> = xs
        .iter()
        .map(|(f, _, _)| *f)
        .chain(ys.iter().map(|(f, _, _)| *f))
        .collect();
    frames.sort_unstable();
    frames.dedup();
    if frames.is_empty() {
        return Vec::new();
    }
    let combined: Vec<(i64, f64, f64, KeyframeInterpolation)> = frames
        .into_iter()
        .map(|f| {
            let x = if xs.is_empty() {
                static_x
            } else {
                eval_scalar_curve_at(xs, f)
            };
            let y = if ys.is_empty() {
                static_y
            } else {
                eval_scalar_curve_at(ys, f)
            };
            let xi = xs.iter().find(|(xf, _, _)| *xf == f).map(|(_, _, i)| *i);
            let yi = ys.iter().find(|(yf, _, _)| *yf == f).map(|(_, _, i)| *i);
            let interp = match (xi, yi) {
                (Some(KeyframeInterpolation::Bezier), _)
                | (_, Some(KeyframeInterpolation::Bezier)) => KeyframeInterpolation::Bezier,
                (Some(KeyframeInterpolation::Hold), _)
                | (_, Some(KeyframeInterpolation::Hold)) => KeyframeInterpolation::Hold,
                _ => KeyframeInterpolation::Linear,
            };
            (f, x, y, interp)
        })
        .collect();
    trim_point_curve_to_clip(&combined, in_frame, dur_frames, fps)
}

/// Decode Resolve `<EffectFiltersBA>` (`0x80` or `0x81` zstd) including static `f3` parameters,
/// compact `f10` keyframe curves (ZoomX/Y, Pan, Tilt, Rotation, AnchorPoint, Opacity, AudioVolume),
/// and native fade handles (Filter 72 Video FadeIn/FadeOut, Filter 124 Audio FadeIn/FadeOut).
pub(super) fn decode_effect_filters(
    hex: &str,
    in_frame: i64,
    dur_frames: i64,
    seq_fps: Rational,
) -> DecodedResolveEffects {
    let mut out = DecodedResolveEffects::default();
    let fps = seq_fps.as_f64().max(1.0);

    let Ok(raw) = decode_wrapper_hex(hex) else {
        return out;
    };
    let Ok(outer) = decode_protobuf(&raw) else {
        return out;
    };

    let mut zoom_x: Option<f64> = None;
    let mut zoom_y: Option<f64> = None;
    let mut zoom_x_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut zoom_y_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut pan_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut tilt_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut pitch_semitones_int: Option<f64> = None;
    let mut pitch_cents_int: Option<f64> = None;
    let mut dz_center_kfs: Vec<(i64, f64, f64, KeyframeInterpolation)> = Vec::new();
    let mut dz_size_kfs: Vec<(i64, f64, KeyframeInterpolation)> = Vec::new();
    let mut clip_eq_params: Vec<EffectParameter> = Vec::new();

    for f in outer {
        if f.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(filter_bytes) = f.value else {
            continue;
        };
        let Ok(filter_fields) = decode_protobuf(&filter_bytes) else {
            continue;
        };
        let filter_id = filter_fields
            .iter()
            .find_map(|ff| match (ff.number, &ff.value) {
                (1, ProtoValue::Varint(v)) => Some(*v),
                _ => None,
            });
        let Some(filter_id) = filter_id else {
            continue;
        };

        // Filter 126: Fairlight 6-Band Clip Equalizer (one filter message per band:
        // Param 105 = band slot 0/2/4/6/8/10 -> Band 1..6, Param 102 = freq Hz,
        // Param 104 = gain, Param 103 = Q factor; all k.f1 varints).
        if filter_id == 126 {
            let mut band_slot: Option<i64> = None;
            let mut freq_hz: Option<i64> = None;
            let mut gain_raw: Option<i64> = None;
            let mut q_raw: Option<i64> = None;
            for ff in &filter_fields {
                if ff.number != 9 {
                    continue;
                }
                let ProtoValue::Bytes(pbytes) = &ff.value else {
                    continue;
                };
                let Ok(pfields) = decode_protobuf(pbytes) else {
                    continue;
                };
                let pid = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                    (1, ProtoValue::Varint(v)) => Some(*v),
                    _ => None,
                });
                let curve_bytes = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                    (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                    _ => None,
                });
                let (Some(pid), Some(cb)) = (pid, curve_bytes) else {
                    continue;
                };
                let Ok(cfields) = decode_protobuf(cb) else {
                    continue;
                };
                let iv = cfields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kb) = &cf.value else {
                        return None;
                    };
                    let ksub = decode_protobuf(kb).ok()?;
                    ksub.iter().find_map(|k| match (k.number, &k.value) {
                        (1, ProtoValue::Varint(v)) => Some(*v as i64),
                        _ => None,
                    })
                });
                if let Some(v) = iv {
                    match pid {
                        105 => band_slot = Some(v),
                        102 => freq_hz = Some(v),
                        104 => gain_raw = Some(v),
                        103 => q_raw = Some(v),
                        _ => {}
                    }
                }
            }
            if freq_hz.is_some() || gain_raw.is_some() || q_raw.is_some() {
                let band_num = band_slot.map(|s| (s / 2) + 1).unwrap_or(1);
                if let Some(hz) = freq_hz {
                    clip_eq_params.push(EffectParameter {
                        id: format!("band{band_num}_freq"),
                        name: format!("Band {band_num} Freq"),
                        value: format!("{hz} Hz"),
                        is_animated: false,
                    });
                }
                if let Some(g) = gain_raw {
                    clip_eq_params.push(EffectParameter {
                        id: format!("band{band_num}_gain"),
                        name: format!("Band {band_num} Gain"),
                        value: g.to_string(),
                        is_animated: false,
                    });
                }
                if let Some(q) = q_raw {
                    clip_eq_params.push(EffectParameter {
                        id: format!("band{band_num}_q"),
                        name: format!("Band {band_num} Q"),
                        value: q.to_string(),
                        is_animated: false,
                    });
                }
            }
            continue;
        }

        for ff in &filter_fields {
            if ff.number != 9 {
                continue;
            }
            let ProtoValue::Bytes(param_bytes) = &ff.value else {
                continue;
            };
            if param_bytes.is_empty() {
                continue;
            }
            let Ok(pfields) = decode_protobuf(param_bytes) else {
                continue;
            };
            let pid = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                (1, ProtoValue::Varint(v)) => Some(*v),
                _ => None,
            });
            let Some(pid) = pid else {
                continue;
            };

            // 1. Compact multi-keyframe array (`param.f10`, verified live on Resolve 21.2)
            if let Some(f10_bytes) = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                (10, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            }) {
                if filter_id == 4 && pid == 48 {
                    // Filter 4 Param 48: 2D AnchorPoint (x right, y up -> IR anchor_y is +down)
                    let pts: Vec<(i64, f64, f64, KeyframeInterpolation)> =
                        decode_resolve_f10_point(f10_bytes)
                            .into_iter()
                            .map(|(fr, x, y, interp)| (fr, x, -y, interp))
                            .collect();
                    let trimmed = trim_point_curve_to_clip(&pts, in_frame, dur_frames, fps);
                    if let Some(first) = trimmed.first() {
                        out.motion.anchor_x = first.x;
                        out.motion.anchor_y = first.y;
                    }
                    if trimmed.len() > 1 {
                        out.motion.anchor_keyframes = trimmed;
                        out.motion.has_keyframes = true;
                    }
                    continue;
                }
                if filter_id == 118 && pid == 60 {
                    let pts = decode_resolve_f10_point(f10_bytes);
                    if !pts.is_empty() {
                        dz_center_kfs = pts;
                    }
                    continue;
                }
                let pts = decode_resolve_f10_scalar(f10_bytes);
                if !pts.is_empty() {
                    match (filter_id, pid) {
                        (118, 61) => {
                            dz_size_kfs = pts;
                        }
                        (4, 42) => {
                            zoom_x = Some(eval_scalar_curve_at(&pts, in_frame));
                            zoom_x_kfs = pts;
                        }
                        (4, 43) => {
                            zoom_y = Some(eval_scalar_curve_at(&pts, in_frame));
                            zoom_y_kfs = pts;
                        }
                        (4, 40) => {
                            out.motion.position_x = eval_scalar_curve_at(&pts, in_frame);
                            pan_kfs = pts;
                        }
                        (4, 41) => {
                            out.motion.position_y = eval_scalar_curve_at(&pts, in_frame);
                            tilt_kfs = pts;
                        }
                        (4, 47) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, -v, interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.rotation = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.rotation_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (2, 1) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, v.clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.opacity = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.opacity_keyframes = trimmed;
                            }
                        }
                        (124, 95) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| {
                                    (fr, v.clamp(nle_core::AUDIO_SILENCE_DB, 24.0), interp)
                                })
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.volume_db = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.volume_keyframes = trimmed;
                            }
                        }
                        (144, 96) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, v.clamp(-100.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.pan = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.pan_keyframes = trimmed;
                            }
                        }
                        (134, 140) => {
                            out.pitch_semitones =
                                eval_scalar_curve_at(&pts, in_frame).clamp(-24.0, 24.0);
                        }
                        (6, 54) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_left = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_left_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 55) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_right = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_right_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 56) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_top = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_top_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 57) => {
                            let mapped: Vec<(i64, f64, KeyframeInterpolation)> = pts
                                .into_iter()
                                .map(|(fr, v, interp)| (fr, (v * 100.0).clamp(0.0, 100.0), interp))
                                .collect();
                            let trimmed =
                                trim_scalar_curve_to_clip(&mapped, in_frame, dur_frames, fps);
                            if let Some(first) = trimmed.first() {
                                out.motion.crop_bottom = first.value;
                            }
                            if trimmed.len() > 1 {
                                out.motion.crop_bottom_keyframes = trimmed;
                                out.motion.has_keyframes = true;
                            }
                        }
                        (6, 58) => {
                            out.motion.crop_softness = eval_scalar_curve_at(&pts, in_frame);
                        }
                        (4, 45) => {
                            out.motion.pitch = eval_scalar_curve_at(&pts, in_frame);
                        }
                        (4, 46) => {
                            out.motion.yaw = eval_scalar_curve_at(&pts, in_frame);
                        }
                        _ => {}
                    }
                    continue;
                }
            }

            // Edit-page OpenFX filter (Filter 50, Param 109)
            if filter_id == 50 && pid == 109 {
                if let Some(ofx_fx) = decode_edit_page_ofx_param(&pfields) {
                    out.edit_ofx_effects.push(ofx_fx);
                }
                continue;
            }

            // 2. Static protobuf curve (`param.f3`)
            let curve_bytes = pfields.iter().find_map(|pf| match (pf.number, &pf.value) {
                (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            });
            let Some(curve_bytes) = curve_bytes else {
                continue;
            };
            let Ok(curve_fields) = decode_protobuf(curve_bytes) else {
                continue;
            };

            // Solid Color Generator Qt QColor payload (Filter 10, Param 6, c.f1.k.f6)
            if filter_id == 10 && pid == 6 {
                let qcolor_blob = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (6, ProtoValue::Bytes(b)) => Some(b.clone()),
                        _ => None,
                    })
                });
                if let Some(blob) = qcolor_blob
                    && let Some(sc) = decode_solid_color_qcolor(&blob)
                {
                    out.solid_color = Some(sc);
                }
                continue;
            }

            // Basic Title (`Rich`) binary text/style payload (Filter 48, Param 15, c.f1.k.f8)
            if filter_id == 48 && pid == 15 {
                let rich_blob = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (8, ProtoValue::Bytes(b)) => Some(b.clone()),
                        _ => None,
                    })
                });
                if let Some(blob) = rich_blob
                    && let Some(title) = decode_rich_title_blob(&blob)
                {
                    out.rich_title = Some(title);
                }
                continue;
            }
            let kf_count = curve_fields.iter().filter(|cf| cf.number == 1).count();
            if kf_count > 1 && filter_id == 4 {
                out.motion.has_keyframes = true;
            }

            // Handle enum-valued parameters:
            // - Filter 2 param 0: CompositeMode (Blend Mode)
            // - Filter 44 param 91: RetimeProcess
            // - Filter 44 param 92: Scaling (0=Project, 1=Crop, 2=Fit, 3=Fill, 4=Stretch)
            if (filter_id == 2 && pid == 0) || (filter_id == 44 && (pid == 91 || pid == 92)) {
                let first_enum = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (4, ProtoValue::Varint(v)) => Some(*v),
                        _ => None,
                    })
                });
                if let Some(ev) = first_enum {
                    if filter_id == 2 && pid == 0 {
                        if let Some(bm) = BlendMode::from_resolve_code(ev) {
                            out.blend_mode = bm;
                        }
                    } else if pid == 92 {
                        out.scaling_mode = Some(ev);
                    } else {
                        out.retime_interpolation = match ev {
                            1 => RetimeInterpolation::FrameSampling,
                            2 => RetimeInterpolation::FrameBlending,
                            3 => RetimeInterpolation::OpticalFlow,
                            _ => RetimeInterpolation::Default,
                        };
                    }
                }
                continue;
            }

            // Handle Audio Fade Curve Bezier handles (Filter 124 Params 99/100, 2x f64be in k.f7)
            if filter_id == 124 && (pid == 99 || pid == 100) {
                let first_handle = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (7, ProtoValue::Bytes(b)) if b.len() >= 16 => {
                            let x = f64::from_be_bytes(b[0..8].try_into().ok()?);
                            let y = f64::from_be_bytes(b[8..16].try_into().ok()?);
                            if x.is_finite() && y.is_finite() {
                                Some([x, y])
                            } else {
                                None
                            }
                        }
                        _ => None,
                    })
                });
                if let Some(handle) = first_handle {
                    if pid == 99 {
                        out.audio_fade_in_curve = Some(handle);
                    } else {
                        out.audio_fade_out_curve = Some(handle);
                    }
                }
                continue;
            }

            // Handle static 2D AnchorPoint (Filter 4 param 48, QPointF stored as two big-endian f64s in k.f7)
            if filter_id == 4 && pid == 48 {
                let first_pt = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (7, ProtoValue::Bytes(b)) if b.len() >= 16 => {
                            let x = f64::from_be_bytes(b[0..8].try_into().ok()?);
                            let y = f64::from_be_bytes(b[8..16].try_into().ok()?);
                            if x.is_finite() && y.is_finite() {
                                Some((x, -y))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    })
                });
                if let Some((ax, ay)) = first_pt {
                    out.motion.anchor_x = ax;
                    out.motion.anchor_y = ay;
                }
                continue;
            }

            // Handle bool-valued parameters:
            // - Filter 4 param 50: FlipX
            // - Filter 4 param 51: FlipY
            if filter_id == 4 && (pid == 50 || pid == 51) {
                let first_bool = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (5, ProtoValue::Varint(v)) | (4, ProtoValue::Varint(v)) => Some(*v != 0),
                        (2, ProtoValue::Fixed64(arr)) => Some(f64::from_le_bytes(*arr).abs() > 0.5),
                        _ => None,
                    })
                });
                if let Some(flag) = first_bool {
                    if pid == 50 {
                        out.motion.flip_h = flag;
                    } else {
                        out.motion.flip_v = flag;
                    }
                }
                continue;
            }

            // Handle Filter 134: Audio Pitch (Param 140 = integer semitones, Param 141 = integer cents).
            // Native Resolve 21.2 stores both as signed two's-complement varint in `k.f1`, while
            // older generated files may store `k.f2` f64le on Param 140.
            if filter_id == 134 && (pid == 140 || pid == 141) {
                let first_pitch = curve_fields.iter().find_map(|cf| {
                    if cf.number != 1 {
                        return None;
                    }
                    let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                        return None;
                    };
                    let kf_sub = decode_protobuf(kf_bytes).ok()?;
                    kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                        (1, ProtoValue::Varint(v)) => Some((*v as i64) as f64),
                        (2, ProtoValue::Fixed64(arr)) => {
                            let val = f64::from_le_bytes(*arr);
                            val.is_finite().then_some(val)
                        }
                        _ => None,
                    })
                });
                if let Some(val) = first_pitch {
                    if pid == 140 {
                        pitch_semitones_int = Some(val);
                    } else {
                        pitch_cents_int = Some(val);
                    }
                }
                continue;
            }

            let first_val = curve_fields.iter().find_map(|cf| {
                if cf.number != 1 {
                    return None;
                }
                let ProtoValue::Bytes(kf_bytes) = &cf.value else {
                    return None;
                };
                let kf_sub = decode_protobuf(kf_bytes).ok()?;
                kf_sub.iter().find_map(|k| match (k.number, &k.value) {
                    (2, ProtoValue::Fixed64(arr)) => Some(f64::from_le_bytes(*arr)),
                    _ => None,
                })
            });
            let Some(val) = first_val.filter(|v| v.is_finite()) else {
                continue;
            };
            match (filter_id, pid) {
                (4, 42) => zoom_x = Some(val),
                (4, 43) => zoom_y = Some(val),
                (4, 40) => out.motion.position_x = val,
                (4, 41) => out.motion.position_y = val,
                (4, 45) => out.motion.pitch = val,
                (4, 46) => out.motion.yaw = val,
                (4, 47) => out.motion.rotation = -val,
                (6, 54) => out.motion.crop_left = val * 100.0,
                (6, 55) => out.motion.crop_right = val * 100.0,
                (6, 56) => out.motion.crop_top = val * 100.0,
                (6, 57) => out.motion.crop_bottom = val * 100.0,
                (6, 58) => out.motion.crop_softness = val,
                (2, 1) => out.opacity = val.clamp(0.0, 100.0),
                // Filter 72: Video Fade Handles (frames)
                (72, 137) => out.video_fade_in_frames = val.round().max(0.0) as i64,
                (72, 138) => out.video_fade_out_frames = val.round().max(0.0) as i64,
                // Filter 124: Audio Volume (dB) & Audio Fade Handles (frames)
                (124, 95) => out.volume_db = val.clamp(nle_core::AUDIO_SILENCE_DB, 24.0),
                (124, 97) => out.audio_fade_in_frames = val.round().max(0.0) as i64,
                (124, 98) => out.audio_fade_out_frames = val.round().max(0.0) as i64,
                // Filter 144: Audio Pan (-100..=100)
                (144, 96) => out.pan = val.clamp(-100.0, 100.0),
                _ => {}
            }
        }
    }

    if pitch_semitones_int.is_some() || pitch_cents_int.is_some() {
        let total = pitch_semitones_int.unwrap_or(0.0) + pitch_cents_int.unwrap_or(0.0) / 100.0;
        out.pitch_semitones = total.clamp(-24.0, 24.0);
    }

    if !clip_eq_params.is_empty() {
        out.edit_ofx_effects.push(EffectInstance {
            id: "resolve-clip-eq".to_string(),
            match_name: "resolve.fairlight.clip_eq".to_string(),
            display_name: "Clip Equalizer".to_string(),
            category: EffectCategory::Audio,
            media_kind: TrackKind::Audio,
            enabled: true,
            is_intrinsic: false,
            is_animated: false,
            parameters: clip_eq_params,
            masks: Vec::new(),
        });
    }

    // Finalize ZoomX / ZoomY static & animated scale curves (handle ZoomY-only overrides when ZoomX is default 1.0)
    if zoom_x.is_some() || zoom_y.is_some() {
        let zx = zoom_x.unwrap_or(1.0);
        out.motion.scale = zx * 100.0;
        if let Some(zy) = zoom_y
            && (zx - zy).abs() > 1e-4
        {
            out.motion.scale_y = Some(zy * 100.0);
        }
    }
    if !zoom_x_kfs.is_empty() || !zoom_y_kfs.is_empty() {
        let zx_pct: Vec<(i64, f64, KeyframeInterpolation)> = zoom_x_kfs
            .iter()
            .map(|&(f, v, interp)| (f, v * 100.0, interp))
            .collect();
        let zy_pct: Vec<(i64, f64, KeyframeInterpolation)> = zoom_y_kfs
            .iter()
            .map(|&(f, v, interp)| (f, v * 100.0, interp))
            .collect();
        let sx_trimmed = if !zx_pct.is_empty() {
            trim_scalar_curve_to_clip(&zx_pct, in_frame, dur_frames, fps)
        } else {
            Vec::new()
        };
        let sy_trimmed = if !zy_pct.is_empty() {
            trim_scalar_curve_to_clip(&zy_pct, in_frame, dur_frames, fps)
        } else {
            Vec::new()
        };
        if sx_trimmed.len() > 1 {
            out.motion.scale = sx_trimmed[0].value;
            out.motion.scale_keyframes = sx_trimmed;
            out.motion.has_keyframes = true;
        }
        let non_uniform = sy_trimmed.len() > 1
            && (out.motion.scale_keyframes.is_empty()
                || sy_trimmed.len() != out.motion.scale_keyframes.len()
                || sy_trimmed
                    .iter()
                    .zip(out.motion.scale_keyframes.iter())
                    .any(|(a, b)| {
                        (a.value - b.value).abs() > 1e-2 || (a.time_sec - b.time_sec).abs() > 1e-3
                    }));
        if non_uniform {
            out.motion.scale_y = Some(sy_trimmed[0].value);
            out.motion.scale_y_keyframes = sy_trimmed;
            out.motion.has_keyframes = true;
        } else if out.motion.scale_keyframes.len() > 1 && sy_trimmed.len() <= 1 {
            // Unlinked animated ZoomX with static/single-keyframe ZoomY: lock scale_y explicitly
            // so writers don't treat `scale_y: None` as uniform animated scale.
            let static_y = sy_trimmed
                .first()
                .map(|k| k.value)
                .unwrap_or_else(|| zoom_y.unwrap_or(1.0) * 100.0);
            if static_y.is_finite() {
                out.motion.scale_y = Some(static_y);
            }
        }
    }

    // Merge Pan (40) & Tilt (41) keyframe curves into canonical 2D position_keyframes
    if !pan_kfs.is_empty() || !tilt_kfs.is_empty() {
        let merged = merge_xy_curves_to_clip(
            &pan_kfs,
            &tilt_kfs,
            out.motion.position_x,
            out.motion.position_y,
            in_frame,
            dur_frames,
            fps,
        );
        if let Some(first) = merged.first() {
            out.motion.position_x = first.x;
            out.motion.position_y = first.y;
        }
        if merged.len() > 1 {
            out.motion.position_keyframes = merged;
            out.motion.has_keyframes = true;
        }
    }

    // Bake Resolve Dynamic Zoom (`Filter 118`, Param 60 center + Param 61 rect size) into
    // canonical Transform scale & position keyframes when the clip has no manual Transform curves.
    if dz_size_kfs.len() >= 2 && dur_frames > 0 && fps.is_finite() && fps > 0.0 {
        let s0 = dz_size_kfs[0].1;
        let s1 = dz_size_kfs[dz_size_kfs.len() - 1].1;
        if s0.is_finite() && s1.is_finite() && s0 > 0.01 && s1 > 0.01 {
            let dur_sec = dur_frames as f64 / fps;
            let scale0 = (100.0 / s0).clamp(1.0, 10000.0);
            let scale1 = (100.0 / s1).clamp(1.0, 10000.0);
            if zoom_x.is_none()
                && zoom_y.is_none()
                && out.motion.scale_keyframes.is_empty()
                && out.motion.scale_y_keyframes.is_empty()
            {
                if (scale0 - scale1).abs() > 1e-2 {
                    out.motion.scale = scale0;
                    out.motion.scale_keyframes = vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: scale0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: dur_sec,
                            value: scale1,
                            interpolation: Default::default(),
                        },
                    ];
                    out.motion.has_keyframes = true;
                } else if (scale0 - 100.0).abs() > 1e-2 {
                    out.motion.scale = scale0;
                }
            }
            if dz_center_kfs.len() >= 2
                && pan_kfs.is_empty()
                && tilt_kfs.is_empty()
                && out.motion.position_keyframes.is_empty()
                && out.motion.position_x.abs() <= 1e-6
                && out.motion.position_y.abs() <= 1e-6
            {
                let (_, rx0, ry0, _) = dz_center_kfs[0];
                let (_, rx1, ry1, _) = dz_center_kfs[dz_center_kfs.len() - 1];
                let px0 = -rx0 / s0;
                let py0 = -ry0 / s0;
                let px1 = -rx1 / s1;
                let py1 = -ry1 / s1;
                if px0.is_finite()
                    && py0.is_finite()
                    && px1.is_finite()
                    && py1.is_finite()
                    && (px0.abs() > 1e-4
                        || py0.abs() > 1e-4
                        || px1.abs() > 1e-4
                        || py1.abs() > 1e-4)
                {
                    out.motion.position_x = px0;
                    out.motion.position_y = py0;
                    out.motion.position_keyframes = vec![
                        PointKeyframe {
                            time_sec: 0.0,
                            x: px0,
                            y: py0,
                            interpolation: Default::default(),
                        },
                        PointKeyframe {
                            time_sec: dur_sec,
                            x: px1,
                            y: py1,
                            interpolation: Default::default(),
                        },
                    ];
                    out.motion.has_keyframes = true;
                }
            }
        }
    }

    out
}

