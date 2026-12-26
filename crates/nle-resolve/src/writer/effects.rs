use crate::binary::{
    ProtoField, encode_keyed_fields, encode_protobuf, encode_utf16be, encode_wrapper_hex,
    hex_encode,
};
use nle_core::{Clip, KeyframeInterpolation, RetimeInterpolation};

/// Build Resolve 21.2 clip `<FieldsBlob>` encoding linked sibling DbIds (`f1.f1.f1`)
/// and/or active multicam angle name (`f1.f3`, `f1.f4 = 1`).
pub(super) fn build_clip_fields_blob(sibling_ids: &[String], active_angle: Option<&str>) -> Option<String> {
    let angle = active_angle.map(str::trim).filter(|s| !s.is_empty());
    if sibling_ids.is_empty() && angle.is_none() {
        return None;
    }
    let mut f1_fields: Vec<ProtoField> = Vec::new();
    if !sibling_ids.is_empty() {
        let entries: Vec<(String, u32, Vec<u8>)> = sibling_ids
            .iter()
            .enumerate()
            .map(|(idx, id)| (idx.to_string(), 10u32, encode_utf16be(id)))
            .collect();
        let dict_bytes = encode_keyed_fields(&entries);
        let f11 = encode_protobuf(&[ProtoField::bytes(1, dict_bytes)]);
        f1_fields.push(ProtoField::bytes(1, f11));
    }
    if let Some(a) = angle {
        f1_fields.push(ProtoField::bytes(3, a.as_bytes().to_vec()));
    }
    // Resolve 21.2 sets f1.f4 = 1 on both linked clips and active multicam angles.
    f1_fields.push(ProtoField::varint(4, 1));
    let outer = encode_protobuf(&[ProtoField::bytes(1, encode_protobuf(&f1_fields))]);
    Some(encode_wrapper_hex(&outer))
}

/// Format a frame position or duration for Resolve's `<Start>` / `<Duration>` tags,
/// emitting `whole|<f64le hex>` when sub-frame precision is needed (e.g. sample-accurate audio trims).
pub(super) fn format_resolve_subframe_val(frames: f64) -> String {
    let clamped = frames.max(0.0);
    let whole = clamped.floor() as i64;
    let frac = clamped - (whole as f64);
    if frac > 1e-6 && frac < 1.0 - 1e-6 {
        format!("{whole}|{}", hex_encode(&frac.to_le_bytes()))
    } else {
        (clamped.round() as i64).to_string()
    }
}

/// Encode a Resolve compact `param.f10` scalar keyframe array:
/// - `Linear`: `flags = 0x000C` (16 bytes/entry)
/// - `Bezier`: `flags = 0x000D` (64 bytes/entry = 16B scalar + 48B Easy Ease tangent handles)
/// - `Hold`: emits `0x000C` at `frame` plus a step hold point at `next_frame - 1` when separated by > 1 frame.
fn encode_resolve_f10_scalar(points: &[(i64, f64, KeyframeInterpolation)]) -> Vec<u8> {
    let mut sorted = points.to_vec();
    sorted.sort_by_key(|p| p.0);
    let mut expanded: Vec<(i64, f64, KeyframeInterpolation)> = Vec::with_capacity(sorted.len());
    for (i, &(frame, val, interp)) in sorted.iter().enumerate() {
        expanded.push((frame, val, interp));
        if interp == KeyframeInterpolation::Hold
            && let Some(&(next_frame, _, _)) = sorted.get(i + 1)
            && next_frame > frame.saturating_add(1)
        {
            expanded.push((next_frame - 1, val, KeyframeInterpolation::Linear));
        }
    }
    let mut body = Vec::with_capacity(expanded.len() * 16);
    for (i, &(frame, val, interp)) in expanded.iter().enumerate() {
        body.extend_from_slice(&(frame.clamp(0, i32::MAX as i64) as i32).to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        if interp == KeyframeInterpolation::Bezier {
            body.extend_from_slice(&0x000Du16.to_le_bytes());
            body.extend_from_slice(&val.to_le_bytes());
            let left_dx = if i > 0 {
                -((frame - expanded[i - 1].0).max(0) as f64 / 3.0)
            } else {
                0.0
            };
            let right_dx = if i + 1 < expanded.len() {
                (expanded[i + 1].0 - frame).max(0) as f64 / 3.0
            } else {
                0.0
            };
            for handle in [left_dx, 0.0, right_dx, 0.0, 0.0, 0.0] {
                body.extend_from_slice(&handle.to_le_bytes());
            }
        } else {
            body.extend_from_slice(&0x000Cu16.to_le_bytes());
            body.extend_from_slice(&val.to_le_bytes());
        }
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).wrapping_neg().to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// Encode a Resolve compact `param.f10` 2D point keyframe array (used by Filter 4 Param 48 `AnchorPoint`):
/// - `Linear`: `flags = 0x0034` (24 bytes/entry)
/// - `Bezier`: `flags = 0x0035` (72 bytes/entry = 24B point + 48B Easy Ease tangent handles)
/// - `Hold`: emits `0x0034` at `frame` plus a step hold point at `next_frame - 1` when separated by > 1 frame.
fn encode_resolve_f10_point(points: &[(i64, f64, f64, KeyframeInterpolation)]) -> Vec<u8> {
    let mut sorted = points.to_vec();
    sorted.sort_by_key(|p| p.0);
    let mut expanded: Vec<(i64, f64, f64, KeyframeInterpolation)> =
        Vec::with_capacity(sorted.len());
    for (i, &(frame, x, y, interp)) in sorted.iter().enumerate() {
        expanded.push((frame, x, y, interp));
        if interp == KeyframeInterpolation::Hold
            && let Some(&(next_frame, _, _, _)) = sorted.get(i + 1)
            && next_frame > frame.saturating_add(1)
        {
            expanded.push((next_frame - 1, x, y, KeyframeInterpolation::Linear));
        }
    }
    let mut body = Vec::with_capacity(expanded.len() * 24);
    for (i, &(frame, x, y, interp)) in expanded.iter().enumerate() {
        body.extend_from_slice(&(frame.clamp(0, i32::MAX as i64) as i32).to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        if interp == KeyframeInterpolation::Bezier {
            body.extend_from_slice(&0x0035u16.to_le_bytes());
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
            let left_dx = if i > 0 {
                -((frame - expanded[i - 1].0).max(0) as f64 / 3.0)
            } else {
                0.0
            };
            let right_dx = if i + 1 < expanded.len() {
                (expanded[i + 1].0 - frame).max(0) as f64 / 3.0
            } else {
                0.0
            };
            for handle in [left_dx, 0.0, right_dx, 0.0, 0.0, 0.0] {
                body.extend_from_slice(&handle.to_le_bytes());
            }
        } else {
            body.extend_from_slice(&0x0034u16.to_le_bytes());
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
        }
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).wrapping_neg().to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn encode_static_f64_param(pid: u64, val: f64) -> Vec<u8> {
    let kf = encode_protobuf(&[ProtoField::f64_le(2, val)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_static_bool_param(pid: u64, val: bool) -> Vec<u8> {
    let kf = encode_protobuf(&[ProtoField::varint(5, if val { 1 } else { 0 })]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_static_int_param(pid: u64, val: i64) -> Vec<u8> {
    let kf = encode_protobuf(&[ProtoField::varint(1, val as u64)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_static_f64be_pair_param(pid: u64, x: f64, y: f64) -> Vec<u8> {
    let mut payload = Vec::with_capacity(16);
    payload.extend_from_slice(&x.to_be_bytes());
    payload.extend_from_slice(&y.to_be_bytes());
    let kf = encode_protobuf(&[ProtoField::bytes(7, payload)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_keyframed_scalar_param(
    pid: u64,
    points: &[(i64, f64, KeyframeInterpolation)],
) -> Vec<u8> {
    encode_protobuf(&[
        ProtoField::varint(1, pid),
        ProtoField::bytes(10, encode_resolve_f10_scalar(points)),
    ])
}

fn encode_keyframed_point_param(
    pid: u64,
    points: &[(i64, f64, f64, KeyframeInterpolation)],
) -> Vec<u8> {
    encode_protobuf(&[
        ProtoField::varint(1, pid),
        ProtoField::bytes(10, encode_resolve_f10_point(points)),
    ])
}

pub(super) fn build_video_effects_payload(
    clip: &Clip,
    in_frame: i64,
    seq_fps: f64,
    source_geom: (u32, u32),
    source_par: f64,
    timeline_geom: (u32, u32),
) -> Option<String> {
    let motion = &clip.motion;
    let opacity = clip.opacity;
    let blend_mode = clip.blend_mode;
    let retime_interpolation = clip.retime_interpolation;
    let fps = seq_fps.max(1.0);

    let has_pos_kfs = motion
        .position_keyframes
        .iter()
        .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite() && kf.y.is_finite())
        .count()
        > 1;
    let has_scale_kfs = motion
        .scale_keyframes
        .iter()
        .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
        .count()
        > 1;
    let has_scale_y_kfs = motion
        .scale_y_keyframes
        .iter()
        .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
        .count()
        > 1;
    let has_rot_kfs = motion
        .rotation_keyframes
        .iter()
        .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
        .count()
        > 1;
    let has_anchor_kfs = motion
        .anchor_keyframes
        .iter()
        .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite() && kf.y.is_finite())
        .count()
        > 1;
    let any_transform_kf =
        has_pos_kfs || has_scale_kfs || has_scale_y_kfs || has_rot_kfs || has_anchor_kfs;

    let (sw, sh) = source_geom;
    let (tw, th) = timeline_geom;
    let par = if source_par.is_finite() && source_par > 0.0 {
        source_par
    } else {
        1.0
    };
    let fit = if sw > 0 && sh > 0 && tw > 0 && th > 0 {
        let eff_w = (sw as f64) * par;
        (tw as f64 / eff_w).min(th as f64 / sh as f64)
    } else {
        1.0
    }
    .max(1e-6);
    let safe_f = |v: f64, fallback: f64| if v.is_finite() { v } else { fallback };
    let scale_val = safe_f(motion.scale, 100.0);
    let scale_y_opt = motion.scale_y.filter(|v| v.is_finite());
    let pos_x = safe_f(motion.position_x, 0.0);
    let pos_y = safe_f(motion.position_y, 0.0);
    let rot = safe_f(motion.rotation, 0.0);
    let anc_x = safe_f(motion.anchor_x, 0.0);
    let anc_y = safe_f(motion.anchor_y, 0.0);
    let crop_l = safe_f(motion.crop_left, 0.0);
    let crop_r = safe_f(motion.crop_right, 0.0);
    let crop_t = safe_f(motion.crop_top, 0.0);
    let crop_b = safe_f(motion.crop_bottom, 0.0);
    let zoom = (scale_val / 100.0) / fit;
    let zoom_y = scale_y_opt.map(|sy| (sy / 100.0) / fit).unwrap_or(zoom);

    let has_transform = any_transform_kf
        || (zoom - 1.0).abs() > 1e-4
        || (zoom_y - 1.0).abs() > 1e-4
        || pos_x.abs() > 1e-6
        || pos_y.abs() > 1e-6
        || rot.abs() > 1e-6
        || (motion.pitch.is_finite() && motion.pitch.abs() > 1e-6)
        || (motion.yaw.is_finite() && motion.yaw.abs() > 1e-6)
        || anc_x.abs() > 1e-6
        || anc_y.abs() > 1e-6
        || motion.flip_h
        || motion.flip_v;
    let finite_scalar_kfs_gt1 = |kfs: &[nle_core::ScalarKeyframe]| {
        kfs.iter()
            .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
            .count()
            > 1
    };
    let has_crop_kfs = finite_scalar_kfs_gt1(&motion.crop_left_keyframes)
        || finite_scalar_kfs_gt1(&motion.crop_right_keyframes)
        || finite_scalar_kfs_gt1(&motion.crop_top_keyframes)
        || finite_scalar_kfs_gt1(&motion.crop_bottom_keyframes);
    let has_crop = has_crop_kfs
        || crop_l.abs() > 1e-6
        || crop_r.abs() > 1e-6
        || crop_t.abs() > 1e-6
        || crop_b.abs() > 1e-6
        || (motion.crop_softness.is_finite() && motion.crop_softness.abs() > 1e-6);
    let has_opacity_kfs = finite_scalar_kfs_gt1(&clip.opacity_keyframes);
    let has_opacity = has_opacity_kfs || (opacity.is_finite() && (opacity - 100.0).abs() > 1e-3);
    let has_blend = !blend_mode.is_normal();
    let has_video_fades = clip.fade_in_frames > 0 || clip.fade_out_frames > 0;
    let has_retime_interp = retime_interpolation != RetimeInterpolation::Default;
    if !has_transform
        && !has_crop
        && !has_opacity
        && !has_blend
        && !has_video_fades
        && !has_retime_interp
    {
        return None;
    }

    let mut outer_fields: Vec<ProtoField> = Vec::new();
    let to_frame = |time_sec: f64| -> i64 {
        if !time_sec.is_finite() || !fps.is_finite() {
            return in_frame;
        }
        in_frame.saturating_add((time_sec.max(0.0) * fps).round() as i64)
    };

    if has_transform {
        // Verified Resolve 21.2 Filter 4 (Transform) slot layout:
        // slot 0: param 42 (ZoomX)
        // slot 1: param 43 (ZoomY)
        // slot 2: empty (ZoomRetainAspect)
        // slot 3: param 40 (Pan)
        // slot 4: param 41 (Tilt)
        // slot 5: param 47 (RotationAngle)
        // slot 6: param 48 (AnchorPoint 2D)
        // slot 9: param 50 (FlipX bool)
        // slot 10: param 51 (FlipY bool)
        let mut slots: Vec<Vec<u8>> = vec![Vec::new(); 12];

        slots[0] = if has_scale_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .scale_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), (kf.value / 100.0) / fit, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(42, &pts)
        } else {
            encode_static_f64_param(42, zoom)
        };

        slots[1] = if has_scale_y_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .scale_y_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), (kf.value / 100.0) / fit, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(43, &pts)
        } else if has_scale_kfs && scale_y_opt.is_none() {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .scale_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), (kf.value / 100.0) / fit, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(43, &pts)
        } else {
            encode_static_f64_param(43, zoom_y)
        };

        slots[3] = if has_pos_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .position_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.x, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(40, &pts)
        } else {
            encode_static_f64_param(40, pos_x)
        };

        slots[4] = if has_pos_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .position_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.y.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.y, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(41, &pts)
        } else {
            encode_static_f64_param(41, pos_y)
        };

        slots[5] = if has_rot_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .rotation_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), -kf.value, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(47, &pts)
        } else {
            encode_static_f64_param(47, -rot)
        };

        if has_anchor_kfs {
            let pts: Vec<(i64, f64, f64, KeyframeInterpolation)> = motion
                .anchor_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite() && kf.y.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.x, -kf.y, kf.interpolation))
                .collect();
            slots[6] = encode_keyframed_point_param(48, &pts);
        } else if anc_x.abs() > 1e-6 || anc_y.abs() > 1e-6 {
            slots[6] = encode_keyframed_point_param(
                48,
                &[(in_frame, anc_x, -anc_y, KeyframeInterpolation::Linear)],
            );
        }

        if motion.pitch.is_finite() && motion.pitch.abs() > 1e-6 {
            slots[7] = encode_static_f64_param(45, motion.pitch);
        }
        if motion.yaw.is_finite() && motion.yaw.abs() > 1e-6 {
            slots[8] = encode_static_f64_param(46, motion.yaw);
        }
        if motion.flip_h {
            slots[9] = encode_static_bool_param(50, true);
        }
        if motion.flip_v {
            slots[10] = encode_static_bool_param(51, true);
        }

        let mut fields = vec![
            ProtoField::varint(1, 4),
            ProtoField::varint(7, if any_transform_kf { 0 } else { 20 }),
        ];
        for slot_bytes in slots {
            fields.push(ProtoField::bytes(9, slot_bytes));
        }
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&fields)));
    }

    if has_crop {
        // Resolve Filter 6 (Cropping): params 54=CropLeft, 55=CropRight, 56=CropTop, 57=CropBottom
        // (normalized 0.0..=1.0, static via f3 or animated via compact f10 `0x000C` array)
        let crop_specs: [(u64, f64, &[nle_core::ScalarKeyframe]); 4] = [
            (54, (crop_l / 100.0).clamp(0.0, 1.0), &motion.crop_left_keyframes),
            (55, (crop_r / 100.0).clamp(0.0, 1.0), &motion.crop_right_keyframes),
            (56, (crop_t / 100.0).clamp(0.0, 1.0), &motion.crop_top_keyframes),
            (57, (crop_b / 100.0).clamp(0.0, 1.0), &motion.crop_bottom_keyframes),
        ];
        let mut crop_fields = vec![ProtoField::varint(1, 6)];
        if has_crop_kfs {
            crop_fields.push(ProtoField::varint(7, 0));
        }
        for (pid, val, kfs) in crop_specs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = kfs
                .iter()
                .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
                .map(|k| {
                    (
                        to_frame(k.time_sec),
                        (k.value / 100.0).clamp(0.0, 1.0),
                        k.interpolation,
                    )
                })
                .collect();
            if pts.len() > 1 {
                crop_fields.push(ProtoField::bytes(
                    9,
                    encode_keyframed_scalar_param(pid, &pts),
                ));
            } else if val.abs() > 1e-6 {
                crop_fields.push(ProtoField::bytes(9, encode_static_f64_param(pid, val)));
            } else {
                crop_fields.push(ProtoField::bytes(9, Vec::new()));
            }
        }
        if motion.crop_softness.is_finite() && motion.crop_softness.abs() > 1e-6 {
            crop_fields.push(ProtoField::bytes(
                9,
                encode_static_f64_param(58, motion.crop_softness.clamp(-100.0, 100.0)),
            ));
        }
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&crop_fields)));
    }

    if has_opacity || has_blend {
        // Resolve Filter 2 (Composite):
        // - slot 0: param 0 CompositeMode (varint enum, or empty for Normal)
        // - slot 1: param 1 Opacity (f64le 0..=100 static via f3 or animated via f10)
        let slot0 = if has_blend {
            let kf = encode_protobuf(&[ProtoField::varint(4, blend_mode.to_resolve_code())]);
            let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
            encode_protobuf(&[ProtoField::varint(1, 0), ProtoField::bytes(3, curve)])
        } else {
            Vec::new()
        };
        let slot1 = if has_opacity_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = clip
                .opacity_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.value.clamp(0.0, 100.0), kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(1, &pts)
        } else if has_opacity {
            encode_static_f64_param(1, opacity.clamp(0.0, 100.0))
        } else {
            Vec::new()
        };
        let mut comp_fields = vec![ProtoField::varint(1, 2)];
        if has_opacity_kfs {
            comp_fields.push(ProtoField::varint(7, 14));
        }
        comp_fields.push(ProtoField::bytes(9, slot0));
        comp_fields.push(ProtoField::bytes(9, slot1));
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&comp_fields)));
    }

    if has_video_fades {
        // Verified Resolve 21.2 Filter 72 (Video Fade Handles):
        // - slot 0: param 137 FadeIn (frames, f64le)
        // - slot 1: param 138 FadeOut (frames, f64le)
        let slot0 = if clip.fade_in_frames > 0 {
            encode_static_f64_param(137, clip.fade_in_frames as f64)
        } else {
            Vec::new()
        };
        let slot1 = if clip.fade_out_frames > 0 {
            encode_static_f64_param(138, clip.fade_out_frames as f64)
        } else {
            Vec::new()
        };
        let fade_fields = vec![
            ProtoField::varint(1, 72),
            ProtoField::varint(3, 6),
            ProtoField::varint(7, 20),
            ProtoField::bytes(9, slot0),
            ProtoField::bytes(9, slot1),
        ];
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&fade_fields)));
    }

    if has_retime_interp {
        // Resolve Filter 44 (Retime & Scaling): param 91 RetimeProcess enum (1 = Nearest, 2 = Frame Blend, 3 = Optical Flow)
        let enum_val: u64 = match retime_interpolation {
            RetimeInterpolation::FrameSampling => 1,
            RetimeInterpolation::FrameBlending => 2,
            RetimeInterpolation::OpticalFlow => 3,
            RetimeInterpolation::Default => 0,
        };
        if enum_val > 0 {
            let kf = encode_protobuf(&[ProtoField::varint(4, enum_val)]);
            let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
            let param = encode_protobuf(&[ProtoField::varint(1, 91), ProtoField::bytes(3, curve)]);
            let retime_fields = vec![ProtoField::varint(1, 44), ProtoField::bytes(9, param)];
            outer_fields.push(ProtoField::bytes(1, encode_protobuf(&retime_fields)));
        }
    }

    let outer = encode_protobuf(&outer_fields);
    Some(encode_wrapper_hex(&outer))
}

/// Encode Resolve audio Inspector filters for `<Sm2TiAudioClip>`:
/// - Filter 124: Audio Volume (param 95 static/f10 dB) + Audio Fade Handles (param 97 FadeIn / param 98 FadeOut frames)
/// - Filter 144: Audio Pan (param 96 static/f10 `-100..=100`)
/// - Filter 134: Audio Pitch (param 140 static semitones)
pub(super) fn build_audio_effects_payload(clip: &Clip, in_frame: i64, seq_fps: f64) -> Option<String> {
    let has_vol_kfs = clip
        .volume_keyframes
        .iter()
        .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
        .count()
        > 1;
    let has_vol = has_vol_kfs || (clip.volume_db.is_finite() && clip.volume_db.abs() > 1e-3);
    let has_fade_in = clip.fade_in_frames > 0;
    let has_fade_out = clip.fade_out_frames > 0;
    let has_pan_kfs = clip
        .pan_keyframes
        .iter()
        .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
        .count()
        > 1;
    let has_pan = has_pan_kfs || (clip.pan.is_finite() && clip.pan.abs() > 1e-3);
    let has_pitch = clip.pitch_semitones.is_finite() && clip.pitch_semitones.abs() > 1e-4;
    if !has_vol && !has_fade_in && !has_fade_out && !has_pan && !has_pitch {
        return None;
    }

    let fps = seq_fps.max(1.0);
    let to_frame = |time_sec: f64| -> i64 {
        if !time_sec.is_finite() || !fps.is_finite() {
            return in_frame;
        }
        in_frame.saturating_add((time_sec.max(0.0) * fps).round() as i64)
    };
    let mut outer_fields: Vec<ProtoField> = Vec::new();

    if has_vol || has_fade_in || has_fade_out {
        let slot0 = if has_vol_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = clip
                .volume_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| {
                    (
                        to_frame(kf.time_sec),
                        kf.value.clamp(nle_core::AUDIO_SILENCE_DB, 24.0),
                        kf.interpolation,
                    )
                })
                .collect();
            encode_keyframed_scalar_param(95, &pts)
        } else if has_vol {
            encode_static_f64_param(95, clip.volume_db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0))
        } else {
            Vec::new()
        };
        let slot1 = if has_fade_in {
            encode_static_f64_param(97, clip.fade_in_frames as f64)
        } else {
            Vec::new()
        };
        let slot2 = if has_fade_out {
            encode_static_f64_param(98, clip.fade_out_frames as f64)
        } else {
            Vec::new()
        };
        let slot3 = if has_fade_in
            && let Some([x, y]) = clip.fade_in_curve
            && x.is_finite()
            && y.is_finite()
        {
            encode_static_f64be_pair_param(99, x, y)
        } else {
            Vec::new()
        };
        let slot4 = if has_fade_out
            && let Some([x, y]) = clip.fade_out_curve
            && x.is_finite()
            && y.is_finite()
        {
            encode_static_f64be_pair_param(100, x, y)
        } else {
            Vec::new()
        };

        let vol_fields = vec![
            ProtoField::varint(1, 124),
            ProtoField::varint(7, 0),
            ProtoField::bytes(9, slot0),
            ProtoField::bytes(9, slot1),
            ProtoField::bytes(9, slot2),
            ProtoField::bytes(9, slot3),
            ProtoField::bytes(9, slot4),
        ];
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&vol_fields)));
    }

    if has_pan {
        let slot0 = if has_pan_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = clip
                .pan_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.value.clamp(-100.0, 100.0), kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(96, &pts)
        } else {
            encode_static_f64_param(96, clip.pan.clamp(-100.0, 100.0))
        };
        let pan_fields = vec![
            ProtoField::varint(1, 144),
            ProtoField::varint(7, 0),
            ProtoField::bytes(9, slot0),
        ];
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&pan_fields)));
    }

    if has_pitch {
        let clamped = clip.pitch_semitones.clamp(-24.0, 24.0);
        let mut semitones = clamped.trunc() as i64;
        let mut cents = ((clamped - semitones as f64) * 100.0).round() as i64;
        if cents >= 100 {
            semitones += 1;
            cents -= 100;
        } else if cents <= -100 {
            semitones -= 1;
            cents += 100;
        }
        let mut pitch_fields = vec![ProtoField::varint(1, 134), ProtoField::varint(7, 4)];
        if semitones != 0 || cents == 0 {
            pitch_fields.push(ProtoField::bytes(
                9,
                encode_static_int_param(140, semitones),
            ));
        } else {
            pitch_fields.push(ProtoField::bytes(9, Vec::new()));
        }
        if cents != 0 {
            pitch_fields.push(ProtoField::bytes(9, encode_static_int_param(141, cents)));
        }
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&pitch_fields)));
    }

    let outer = encode_protobuf(&outer_fields);
    Some(encode_wrapper_hex(&outer))
}

