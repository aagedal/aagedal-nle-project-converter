use crate::binary::{ProtoField, ProtoValue, decode_protobuf, encode_protobuf};
use nle_core::{
    AiMaskKind, AiMaskPrompt, EffectCategory, EffectInstance, EffectParameter, MaskBlendMode,
    MaskGeometry, MaskKeyframe, MaskLayer, TrackKind, decompose_homography_for_ellipse,
    homography_norm_to_resolve_px, homography_resolve_px_to_norm,
};
use std::collections::BTreeMap;
use uuid::Uuid;

// ── Resolve 21.2 Power Window & Magic Mask Corrector IDs ─────────────
pub const DRX_MAGIC_MASK_CORRECTOR_ID: u64 = 2;
pub const DRX_LINEAR_WINDOW_CORRECTOR_ID: u64 = 3;
pub const DRX_CIRCLE_WINDOW_CORRECTOR_ID: u64 = 4;
pub const DRX_POLYGON_WINDOW_CORRECTOR_ID: u64 = 5;
pub const DRX_CURVE_WINDOW_CORRECTOR_ID: u64 = 6;
pub const DRX_GRADIENT_WINDOW_CORRECTOR_ID: u64 = 18;

// Linear Window (Corrector 3) parameter IDs
const LIN_SOFT1: u64 = 0x0870_0009;
const LIN_SOFT2: u64 = 0x0870_000A;
const LIN_SOFT3: u64 = 0x0870_000B;
const LIN_SOFT4: u64 = 0x0870_000C;
const LIN_POINTS: u64 = 0x0870_0014;
const LIN_PAN: u64 = 0x0870_0015;
const LIN_TILT: u64 = 0x0870_0016;
const LIN_SIZE: u64 = 0x0870_0017;
const LIN_ASPECT: u64 = 0x0870_0018;
const LIN_CENTROID_X: u64 = 0x0870_001C;
const LIN_CENTROID_Y: u64 = 0x0870_001D;
const LIN_ENABLED: u64 = 0x8870_000F;
const LIN_INVERT: u64 = 0x8870_0010;
const LIN_ROTATE: u64 = 0x8870_0012;
const LIN_MASK: u64 = 0x8870_0013;
const LIN_MATRIX: u64 = 0x8870_001E;

// Circle Window (Corrector 4) parameter IDs
const CIR_ROTATE: u64 = 0x0850_0001;
/// Resolve Circle Window Aspect slider (`0.0` = perfect circle; `< 0` stretches X via `rx = ry / (1 + aspect)`).
const CIR_ASPECT: u64 = 0x0850_0004;
const CIR_SOFT1: u64 = 0x0850_0005;
/// Resolve Circle Window uniform Size multiplier (`1.0` = neutral; effective `ry_px = CIR_RADIUS * CIR_SIZE`).
const CIR_SIZE: u64 = 0x0850_0006;
const CIR_PAN: u64 = 0x0850_000B;
const CIR_TILT: u64 = 0x0850_000C;
const CIR_ENABLED: u64 = 0x8850_0008;
const CIR_INVERT: u64 = 0x8850_0009;
const CIR_MASK: u64 = 0x8850_000A;
const CIR_RADIUS: u64 = 0x8850_000D;
const CIR_SOFT_IN: u64 = 0x8850_000E;
const CIR_SOFT_OUT: u64 = 0x8850_000F;
const CIR_MATRIX: u64 = 0x8850_0010;

// Polygon Window (Corrector 5) parameter IDs
const POLY_ENABLED: u64 = 0x08B0_0002;
const POLY_INVERT: u64 = 0x08B0_0003;
const POLY_ROTATE: u64 = 0x08B0_0004;
const POLY_POINTS: u64 = 0x08B0_0006;
const POLY_PAN: u64 = 0x08B0_0007;
const POLY_TILT: u64 = 0x08B0_0008;
const POLY_SIZE: u64 = 0x08B0_0009;
const POLY_ASPECT: u64 = 0x08B0_000A;
const POLY_MASK: u64 = 0x88B0_0011;

// Curve / Bezier Window (Corrector 6) parameter IDs
const CURVE_ENABLED: u64 = 0x08D0_0002;
const CURVE_INVERT: u64 = 0x08D0_0003;
const CURVE_ROTATE: u64 = 0x08D0_0004;
const CURVE_POINTS: u64 = 0x08D0_0006;
const CURVE_PAN: u64 = 0x08D0_0009;
const CURVE_TILT: u64 = 0x08D0_000A;
const CURVE_SIZE: u64 = 0x08D0_000B;
const CURVE_ASPECT: u64 = 0x08D0_000C;
const CURVE_MASK: u64 = 0x88D0_0013;

// Cloud Tracker per-frame 3×3 homography parameter ID (inside f6[0].f2.f4)
const TRACKER_HOMOGRAPHY_ID: u64 = 0x8600_004F;

// Gradient Window (Corrector 18) parameter IDs
const GRAD_ENABLED: u64 = 0x08F0_0001;
const GRAD_INVERT: u64 = 0x08F0_0002;
const GRAD_ROTATE: u64 = 0x08F0_0003;
const GRAD_PAN: u64 = 0x08F0_0005;
const GRAD_TILT: u64 = 0x08F0_0006;
const GRAD_MASK: u64 = 0x08F0_0007;
const GRAD_SOFTNESS: u64 = 0x08F0_000B;

// Magic Mask (Corrector 2) sample-point parameter ID (inside f6[0].f2.f4)
const MAGIC_MASK_STROKES_ID: u64 = 0x8830_0036;

// Node OpenFX attachment (f1.f7.f10) parameter IDs
const OFX_ENABLE_ID: u64 = 0xC000_0001;
const OFX_PLUGIN_ID: u64 = 0xC000_0049;
const OFX_INSTANCE_ID: u64 = 0xC000_005E;
const OFX_FLAG_63: u64 = 0xC000_0063;
const OFX_PARAMS_ID: u64 = 0xC000_0087;
const OFX_FLAG_D2: u64 = 0xC000_00D2;
const OFX_MAGIC_OFY: u64 = 0x004F_4659;

/// Softness UI-to-normalized-width conversion:
/// Resolve wire = ui * 16.0; ui = 0.5 corresponds to ~1% of frame width (~19px on 1920).
fn resolve_soft_wire_to_norm(soft_wire: f64) -> f64 {
    ((soft_wire / 16.0) * 0.02).clamp(0.0, 0.5)
}

fn norm_feather_to_resolve_soft_wire(feather_norm: f64) -> f32 {
    ((feather_norm / 0.02) * 16.0).clamp(0.0, 800.0) as f32
}

fn px_to_norm(px: f64, py: f64, w: f64, h: f64) -> (f64, f64) {
    (0.5 + px / w, 0.5 - py / h)
}

fn norm_to_px(nx: f64, ny: f64, w: f64, h: f64) -> (f64, f64) {
    ((nx - 0.5) * w, (0.5 - ny) * h)
}

fn f32_param(pid: u64, val: f32) -> ProtoField {
    ProtoField::bytes(
        3,
        encode_protobuf(&[
            ProtoField::varint(1, pid),
            ProtoField::bytes(2, encode_protobuf(&[ProtoField::f32_le(1, val)])),
        ]),
    )
}

fn varint_param(pid: u64, val: u64) -> ProtoField {
    ProtoField::bytes(
        3,
        encode_protobuf(&[
            ProtoField::varint(1, pid),
            ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(2, val)])),
        ]),
    )
}

fn mat3_param(pid: u64, m: &[f32; 9]) -> ProtoField {
    let m_fields: Vec<ProtoField> = m
        .iter()
        .enumerate()
        .map(|(i, &v)| ProtoField::f32_le((i + 1) as u32, v))
        .collect();
    ProtoField::bytes(
        3,
        encode_protobuf(&[
            ProtoField::varint(1, pid),
            ProtoField::bytes(
                2,
                encode_protobuf(&[ProtoField::bytes(10, encode_protobuf(&m_fields))]),
            ),
        ]),
    )
}

fn identity_mat3_f32() -> [f32; 9] {
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
}

fn read_param_f32(val_bytes: &[u8]) -> Option<f64> {
    let fields = decode_protobuf(val_bytes).ok()?;
    for f in fields {
        if f.number == 1
            && let ProtoValue::Fixed32(bits) = f.value
        {
            let v = f32::from_le_bytes(bits) as f64;
            if v.is_finite() {
                return Some(v);
            }
        }
    }
    None
}

fn read_param_varint(val_bytes: &[u8]) -> Option<u64> {
    let fields = decode_protobuf(val_bytes).ok()?;
    for f in fields {
        if f.number == 2
            && let ProtoValue::Varint(v) = f.value
        {
            return Some(v);
        }
    }
    None
}

fn read_param_mat3(val_bytes: &[u8]) -> Option<[f64; 9]> {
    let fields = decode_protobuf(val_bytes).ok()?;
    for f in fields {
        if f.number == 10
            && let ProtoValue::Bytes(mb) = f.value
        {
            let mfields = decode_protobuf(&mb).ok()?;
            let mut m = [0.0f64; 9];
            let mut seen: u16 = 0;
            for mf in mfields {
                if (1..=9).contains(&mf.number)
                    && let ProtoValue::Fixed32(bits) = mf.value
                {
                    let v = f32::from_le_bytes(bits) as f64;
                    if !v.is_finite() {
                        return None;
                    }
                    m[(mf.number - 1) as usize] = v;
                    seen |= 1u16 << (mf.number - 1);
                }
            }
            if seen == 0x1FF {
                return Some(m);
            }
        }
    }
    None
}

fn read_param_points(val_bytes: &[u8]) -> Option<Vec<(f64, f64)>> {
    let fields = decode_protobuf(val_bytes).ok()?;
    for f in fields {
        if f.number == 9
            && let ProtoValue::Bytes(pb) = f.value
        {
            let pfields = decode_protobuf(&pb).ok()?;
            let mut pts = Vec::new();
            for pf in pfields {
                if pf.number == 1
                    && let ProtoValue::Bytes(ptb) = pf.value
                {
                    let coords = decode_protobuf(&ptb).ok()?;
                    let mut x = 0.0;
                    let mut y = 0.0;
                    for cf in coords {
                        if let ProtoValue::Fixed32(bits) = cf.value {
                            if cf.number == 1 {
                                x = f32::from_le_bytes(bits) as f64;
                            } else if cf.number == 2 {
                                y = f32::from_le_bytes(bits) as f64;
                            }
                        }
                    }
                    if x.is_finite() && y.is_finite() {
                        pts.push((x, y));
                    }
                }
            }
            if !pts.is_empty() {
                return Some(pts);
            }
        }
    }
    None
}

struct ParsedWindowSnapshot {
    floats: BTreeMap<u64, f64>,
    varints: BTreeMap<u64, u64>,
    points: Option<Vec<(f64, f64)>>,
}

fn parse_f2_snapshot(f2_bytes: &[u8]) -> (ParsedWindowSnapshot, Vec<(i64, [f64; 9])>) {
    let mut snap = ParsedWindowSnapshot {
        floats: BTreeMap::new(),
        varints: BTreeMap::new(),
        points: None,
    };
    let mut homographies = Vec::new();
    let Ok(fields) = decode_protobuf(f2_bytes) else {
        return (snap, homographies);
    };
    for f in fields {
        match (f.number, f.value) {
            (3, ProtoValue::Bytes(pbytes)) => {
                if let Ok(pf) = decode_protobuf(&pbytes) {
                    let pid = pf.iter().find_map(|x| match (&x.number, &x.value) {
                        (1, ProtoValue::Varint(v)) => Some(*v),
                        _ => None,
                    });
                    let pval = pf.iter().find_map(|x| match (&x.number, &x.value) {
                        (2, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                        _ => None,
                    });
                    if let (Some(pid), Some(pval)) = (pid, pval) {
                        if pid == LIN_POINTS || pid == POLY_POINTS || pid == CURVE_POINTS {
                            if let Some(pts) = read_param_points(pval) {
                                snap.points = Some(pts);
                            }
                        } else if let Some(fv) = read_param_f32(pval) {
                            snap.floats.insert(pid, fv);
                        } else if let Some(vv) = read_param_varint(pval) {
                            snap.varints.insert(pid, vv);
                        }
                    }
                }
            }
            (4, ProtoValue::Bytes(f4bytes)) => {
                // Cloud Tracker per-frame entries: repeated f1 { f1: frame*2, f2: { f1: 0x8600_004F, f2: mat3 } }
                if let Ok(entries) = decode_protobuf(&f4bytes) {
                    for ent in entries {
                        if ent.number != 1 {
                            continue;
                        }
                        let ProtoValue::Bytes(eb) = ent.value else {
                            continue;
                        };
                        let Ok(ef) = decode_protobuf(&eb) else {
                            continue;
                        };
                        let frame = ef.iter().find_map(|x| match (&x.number, &x.value) {
                            (1, ProtoValue::Varint(v)) => Some((*v / 2) as i64),
                            _ => None,
                        });
                        let Some(frame) = frame else {
                            continue;
                        };
                        for sub in &ef {
                            if sub.number != 2 {
                                continue;
                            }
                            let ProtoValue::Bytes(sb) = &sub.value else {
                                continue;
                            };
                            let Ok(pf) = decode_protobuf(sb) else {
                                continue;
                            };
                            let pid = pf.iter().find_map(|x| match (&x.number, &x.value) {
                                (1, ProtoValue::Varint(v)) => Some(*v),
                                _ => None,
                            });
                            let pval = pf.iter().find_map(|x| match (&x.number, &x.value) {
                                (2, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                                _ => None,
                            });
                            if pid == Some(TRACKER_HOMOGRAPHY_ID)
                                && let Some(m) = pval.and_then(read_param_mat3)
                            {
                                homographies.push((frame, m));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    (snap, homographies)
}

fn parse_magic_mask_prompts(
    corr_fields: &[ProtoField],
    clip_in_frame: i64,
    clip_fps: f64,
) -> Vec<AiMaskPrompt> {
    let mut prompts = Vec::new();
    for f in corr_fields {
        if f.number != 6 {
            continue;
        }
        let ProtoValue::Bytes(f6b) = &f.value else {
            continue;
        };
        let Ok(f6f) = decode_protobuf(f6b) else {
            continue;
        };
        let Some(f2b) = f6f.iter().find_map(|x| match (&x.number, &x.value) {
            (2, ProtoValue::Bytes(b)) => Some(b.as_slice()),
            _ => None,
        }) else {
            continue;
        };
        let Ok(f2f) = decode_protobuf(f2b) else {
            continue;
        };
        for ent_container in f2f {
            if ent_container.number != 4 {
                continue;
            }
            let ProtoValue::Bytes(f4b) = ent_container.value else {
                continue;
            };
            let Ok(entries) = decode_protobuf(&f4b) else {
                continue;
            };
            for ent in entries {
                if ent.number != 1 {
                    continue;
                }
                let ProtoValue::Bytes(eb) = ent.value else {
                    continue;
                };
                let Ok(ef) = decode_protobuf(&eb) else {
                    continue;
                };
                let frame = ef
                    .iter()
                    .find_map(|x| match (&x.number, &x.value) {
                        (1, ProtoValue::Varint(v)) => Some((*v / 2) as i64),
                        _ => None,
                    })
                    .unwrap_or(clip_in_frame);
                let time_sec =
                    (frame.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0)).max(0.0);
                for sub in ef {
                    if sub.number != 2 {
                        continue;
                    }
                    let ProtoValue::Bytes(sb) = sub.value else {
                        continue;
                    };
                    let Ok(pf) = decode_protobuf(&sb) else {
                        continue;
                    };
                    let pid = pf.iter().find_map(|x| match (&x.number, &x.value) {
                        (1, ProtoValue::Varint(v)) => Some(*v),
                        _ => None,
                    });
                    if pid != Some(MAGIC_MASK_STROKES_ID) {
                        continue;
                    }
                    let Some(pval) = pf.iter().find_map(|x| match (&x.number, &x.value) {
                        (2, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                        _ => None,
                    }) else {
                        continue;
                    };
                    let Ok(vf) = decode_protobuf(pval) else {
                        continue;
                    };
                    for v23 in vf {
                        if v23.number != 23 {
                            continue;
                        }
                        let ProtoValue::Bytes(b23) = v23.value else {
                            continue;
                        };
                        let Ok(s1s) = decode_protobuf(&b23) else {
                            continue;
                        };
                        for s1 in s1s {
                            if s1.number != 1 {
                                continue;
                            }
                            let ProtoValue::Bytes(b1) = s1.value else {
                                continue;
                            };
                            let Ok(strokes) = decode_protobuf(&b1) else {
                                continue;
                            };
                            for st in strokes {
                                if st.number != 2 {
                                    continue;
                                }
                                let ProtoValue::Bytes(stb) = st.value else {
                                    continue;
                                };
                                let Ok(stf) = decode_protobuf(&stb) else {
                                    continue;
                                };
                                for pt in stf {
                                    if pt.number != 3 {
                                        continue;
                                    }
                                    let ProtoValue::Bytes(ptb) = pt.value else {
                                        continue;
                                    };
                                    let Ok(coords) = decode_protobuf(&ptb) else {
                                        continue;
                                    };
                                    let mut cx = None;
                                    let mut cy = None;
                                    for cf in coords {
                                        if let ProtoValue::Fixed32(bits) = cf.value {
                                            if cf.number == 1 {
                                                cx = Some(f32::from_le_bytes(bits) as f64);
                                            } else if cf.number == 2 {
                                                cy = Some(f32::from_le_bytes(bits) as f64);
                                            }
                                        }
                                    }
                                    if let (Some(x), Some(y)) = (cx, cy)
                                        && x.is_finite()
                                        && y.is_finite()
                                    {
                                        prompts.push(AiMaskPrompt {
                                            time_sec,
                                            x: (0.5 + x).clamp(0.0, 1.0),
                                            y: (0.5 - y).clamp(0.0, 1.0),
                                            positive: true,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    prompts
}

struct RawResolveWindow {
    layer: MaskLayer,
    is_mask_flag: bool,
    is_invert_flag: bool,
}

pub(crate) fn parse_node_windows(
    f9_bytes: &[u8],
    clip_in_frame: i64,
    clip_fps: f64,
    frame_w: f64,
    frame_h: f64,
) -> Vec<MaskLayer> {
    let Ok(f9_fields) = decode_protobuf(f9_bytes) else {
        return Vec::new();
    };
    let mut raw_windows: Vec<RawResolveWindow> = Vec::new();
    let mut ai_masks: Vec<MaskLayer> = Vec::new();

    for f in f9_fields {
        if f.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(corr_bytes) = f.value else {
            continue;
        };
        let Ok(cf) = decode_protobuf(&corr_bytes) else {
            continue;
        };
        let cid = cf.iter().find_map(|x| match (&x.number, &x.value) {
            (1, ProtoValue::Varint(v)) => Some(*v),
            _ => None,
        });
        let Some(cid) = cid else {
            continue;
        };

        if cid == DRX_MAGIC_MASK_CORRECTOR_ID {
            let prompts = parse_magic_mask_prompts(&cf, clip_in_frame, clip_fps);
            if !prompts.is_empty() {
                ai_masks.push(MaskLayer {
                    name: "Magic Mask".to_string(),
                    blend_mode: MaskBlendMode::Add,
                    inverted: false,
                    enabled: true,
                    opacity: 100.0,
                    feather: 0.0,
                    expansion: 0.0,
                    geometry: MaskGeometry::AiMask {
                        ai_kind: AiMaskKind::MagicMask,
                        prompts,
                        subject_hint: None,
                    },
                    keyframes: Vec::new(),
                });
            }
            continue;
        }

        if cid != DRX_LINEAR_WINDOW_CORRECTOR_ID
            && cid != DRX_CIRCLE_WINDOW_CORRECTOR_ID
            && cid != DRX_POLYGON_WINDOW_CORRECTOR_ID
            && cid != DRX_CURVE_WINDOW_CORRECTOR_ID
            && cid != DRX_GRADIENT_WINDOW_CORRECTOR_ID
        {
            continue;
        }

        // Collect all f6 entries (static base + optional dynamic keyframes)
        let mut static_snap: Option<ParsedWindowSnapshot> = None;
        let mut cloud_homographies: Vec<(i64, [f64; 9])> = Vec::new();
        let mut keyframe_snaps: Vec<(i64, ParsedWindowSnapshot)> = Vec::new();

        for sub in &cf {
            if sub.number != 6 {
                continue;
            }
            let ProtoValue::Bytes(f6b) = &sub.value else {
                continue;
            };
            let Ok(f6f) = decode_protobuf(f6b) else {
                continue;
            };
            let frame = f6f.iter().find_map(|x| match (&x.number, &x.value) {
                (1, ProtoValue::Varint(v)) => Some((*v / 2) as i64),
                _ => None,
            });
            let Some(f2b) = f6f.iter().find_map(|x| match (&x.number, &x.value) {
                (2, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            }) else {
                continue;
            };
            let (snap, homos) = parse_f2_snapshot(f2b);
            if let Some(fr) = frame {
                keyframe_snaps.push((fr, snap));
            } else {
                static_snap = Some(snap);
                if !homos.is_empty() {
                    cloud_homographies = homos;
                }
            }
        }

        let Some(base) = static_snap else {
            continue;
        };

        if cid == DRX_CIRCLE_WINDOW_CORRECTOR_ID {
            let enabled = base.varints.get(&CIR_ENABLED).copied().unwrap_or(0) != 0;
            if !enabled {
                continue;
            }
            let is_invert = base.varints.get(&CIR_INVERT).copied().unwrap_or(0) != 0;
            let is_mask = base.varints.get(&CIR_MASK).copied().unwrap_or(0) != 0;

            let extract_circle = |s: &ParsedWindowSnapshot| -> (f64, f64, f64, f64, f64, f64) {
                let pan = s.floats.get(&CIR_PAN).copied().unwrap_or(0.0);
                let tilt = s.floats.get(&CIR_TILT).copied().unwrap_or(0.0);
                let (cx, cy) = px_to_norm(pan, tilt, frame_w, frame_h);
                let radius_px = s.floats.get(&CIR_RADIUS).copied().unwrap_or(288.0).max(1.0);
                let size_mult = s.floats.get(&CIR_SIZE).copied().unwrap_or(1.0).max(0.01);
                let aspect_delta = s.floats.get(&CIR_ASPECT).copied().unwrap_or(0.0);
                let ry_px = (radius_px * size_mult).max(1.0);
                let rx_px = (ry_px * (1.0 + aspect_delta).max(0.05)).max(1.0);
                let rot_deg = -s.floats.get(&CIR_ROTATE).copied().unwrap_or(0.0) * 180.0;
                let feather =
                    resolve_soft_wire_to_norm(s.floats.get(&CIR_SOFT1).copied().unwrap_or(0.0));
                (cx, cy, rx_px / frame_w, ry_px / frame_h, rot_deg, feather)
            };

            let (cx0, cy0, rx0, ry0, rot0, feather0) = extract_circle(&base);
            let mut keyframes = Vec::new();
            if !cloud_homographies.is_empty() {
                cloud_homographies.sort_by_key(|(fr, _)| *fr);
                for (fr, h_px) in &cloud_homographies {
                    let h_norm = homography_resolve_px_to_norm(h_px, frame_w, frame_h);
                    let (cx, cy, rx, ry, rot_deg) = decompose_homography_for_ellipse(
                        &h_norm, cx0, cy0, rx0, ry0, rot0, frame_w, frame_h,
                    );
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx,
                        radius_y: ry,
                        rotation_deg: rot_deg,
                        feather: Some(feather0),
                        homography: Some(h_norm),
                    });
                }
            } else if keyframe_snaps.len() > 1 {
                keyframe_snaps.sort_by_key(|(fr, _)| *fr);
                for (fr, snap) in &keyframe_snaps {
                    let (cx, cy, rx, ry, rot_deg, feather) = extract_circle(snap);
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx,
                        radius_y: ry,
                        rotation_deg: rot_deg,
                        feather: Some(feather),
                        homography: None,
                    });
                }
            }

            // If we have manual keyframes, use the first keyframe as initial geometry so static
            // preview matches frame 0 of the clip.
            let (init_cx, init_cy, init_rx, init_ry, init_rot, init_feather) =
                if cloud_homographies.is_empty() && !keyframes.is_empty() {
                    let k0 = &keyframes[0];
                    (
                        k0.center_x,
                        k0.center_y,
                        k0.radius_x,
                        k0.radius_y,
                        k0.rotation_deg,
                        k0.feather.unwrap_or(feather0),
                    )
                } else {
                    (cx0, cy0, rx0, ry0, rot0, feather0)
                };

            raw_windows.push(RawResolveWindow {
                layer: MaskLayer {
                    name: "Circle Window".to_string(),
                    blend_mode: if is_mask {
                        MaskBlendMode::Subtract
                    } else {
                        MaskBlendMode::Add
                    },
                    inverted: is_invert,
                    enabled: true,
                    opacity: 100.0,
                    feather: init_feather,
                    expansion: 0.0,
                    geometry: MaskGeometry::Ellipse {
                        center_x: init_cx,
                        center_y: init_cy,
                        radius_x: init_rx,
                        radius_y: init_ry,
                        rotation_deg: init_rot,
                    },
                    keyframes,
                },
                is_mask_flag: is_mask,
                is_invert_flag: is_invert,
            });
        } else if cid == DRX_LINEAR_WINDOW_CORRECTOR_ID {
            let enabled = base.varints.get(&LIN_ENABLED).copied().unwrap_or(0) != 0;
            if !enabled {
                continue;
            }
            let is_invert = base.varints.get(&LIN_INVERT).copied().unwrap_or(0) != 0;
            let is_mask = base.varints.get(&LIN_MASK).copied().unwrap_or(0) != 0;

            let extract_quad = |s: &ParsedWindowSnapshot| -> ([(f64, f64); 4], f64) {
                let pan = s.floats.get(&LIN_PAN).copied().unwrap_or(0.0);
                let tilt = s.floats.get(&LIN_TILT).copied().unwrap_or(0.0);
                let size = s.floats.get(&LIN_SIZE).copied().unwrap_or(1.0);
                let aspect = s.floats.get(&LIN_ASPECT).copied().unwrap_or(1.0);
                let rot_rad =
                    (-s.floats.get(&LIN_ROTATE).copied().unwrap_or(0.0) * 180.0).to_radians();
                let (sin_r, cos_r) = rot_rad.sin_cos();

                let raw_pts = s.points.clone().unwrap_or_else(|| {
                    vec![
                        (-200.0, -200.0),
                        (-200.0, 200.0),
                        (200.0, 200.0),
                        (200.0, -200.0),
                    ]
                });
                let mut corners = [(0.5, 0.5); 4];
                for (i, corner) in corners.iter_mut().enumerate() {
                    let (dx, dy) = raw_pts.get(i).copied().unwrap_or((0.0, 0.0));
                    let sx = dx * size * aspect;
                    let sy = dy * size;
                    let rx = sx * cos_r + sy * sin_r;
                    let ry = -sx * sin_r + sy * cos_r;
                    *corner = px_to_norm(pan + rx, tilt + ry, frame_w, frame_h);
                }
                // Resolve's Linear window stores corners [BL, TL, TR, BR]; reorder to [TL, TR, BR, BL]
                let ordered = [corners[1], corners[2], corners[3], corners[0]];
                let soft_avg = [LIN_SOFT1, LIN_SOFT2, LIN_SOFT3, LIN_SOFT4]
                    .iter()
                    .filter_map(|pid| s.floats.get(pid).copied())
                    .sum::<f64>()
                    / 4.0;
                (ordered, resolve_soft_wire_to_norm(soft_avg))
            };

            let (corners0, feather0) = extract_quad(&base);
            let geom0 = MaskGeometry::Quad { corners: corners0 };
            let (cx0, cy0, rx0, ry0, rot0) =
                geom0.bounding_center_and_radii_in_frame(frame_w, frame_h);

            let mut keyframes = Vec::new();
            if !cloud_homographies.is_empty() {
                cloud_homographies.sort_by_key(|(fr, _)| *fr);
                for (fr, h_px) in &cloud_homographies {
                    let h_norm = homography_resolve_px_to_norm(h_px, frame_w, frame_h);
                    let (cx, cy, rx, ry, rot_deg) = decompose_homography_for_ellipse(
                        &h_norm, cx0, cy0, rx0, ry0, rot0, frame_w, frame_h,
                    );
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx,
                        radius_y: ry,
                        rotation_deg: rot_deg,
                        feather: Some(feather0),
                        homography: Some(h_norm),
                    });
                }
            } else if keyframe_snaps.len() > 1 {
                keyframe_snaps.sort_by_key(|(fr, _)| *fr);
                for (fr, snap) in &keyframe_snaps {
                    let (c, fe) = extract_quad(snap);
                    let (cx, cy, rx, ry, rot_deg) = MaskGeometry::Quad { corners: c }
                        .bounding_center_and_radii_in_frame(frame_w, frame_h);
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx,
                        radius_y: ry,
                        rotation_deg: rot_deg,
                        feather: Some(fe),
                        homography: None,
                    });
                }
            }

            raw_windows.push(RawResolveWindow {
                layer: MaskLayer {
                    name: "Linear Window".to_string(),
                    blend_mode: if is_mask {
                        MaskBlendMode::Subtract
                    } else {
                        MaskBlendMode::Add
                    },
                    inverted: is_invert,
                    enabled: true,
                    opacity: 100.0,
                    feather: feather0,
                    expansion: 0.0,
                    geometry: geom0,
                    keyframes,
                },
                is_mask_flag: is_mask,
                is_invert_flag: is_invert,
            });
        } else if cid == DRX_POLYGON_WINDOW_CORRECTOR_ID || cid == DRX_CURVE_WINDOW_CORRECTOR_ID {
            let is_curve = cid == DRX_CURVE_WINDOW_CORRECTOR_ID;
            let (en_id, inv_id, mask_id, pan_id, tilt_id, size_id, asp_id, rot_id) = if is_curve {
                (
                    CURVE_ENABLED,
                    CURVE_INVERT,
                    CURVE_MASK,
                    CURVE_PAN,
                    CURVE_TILT,
                    CURVE_SIZE,
                    CURVE_ASPECT,
                    CURVE_ROTATE,
                )
            } else {
                (
                    POLY_ENABLED,
                    POLY_INVERT,
                    POLY_MASK,
                    POLY_PAN,
                    POLY_TILT,
                    POLY_SIZE,
                    POLY_ASPECT,
                    POLY_ROTATE,
                )
            };
            let enabled = base.varints.get(&en_id).copied().unwrap_or(0) != 0;
            if !enabled {
                continue;
            }
            let Some(raw_pts) = base.points.as_ref().filter(|p| p.len() >= 3) else {
                continue;
            };
            let is_invert = base.varints.get(&inv_id).copied().unwrap_or(0) != 0;
            let is_mask = base.varints.get(&mask_id).copied().unwrap_or(0) != 0;
            let pan = base.floats.get(&pan_id).copied().unwrap_or(0.0);
            let tilt = base.floats.get(&tilt_id).copied().unwrap_or(0.0);
            let size = base.floats.get(&size_id).copied().unwrap_or(1.0).max(0.01);
            let asp = base.floats.get(&asp_id).copied().unwrap_or(1.0).max(0.01);
            let rot_rad = base.floats.get(&rot_id).copied().unwrap_or(0.0) * std::f64::consts::PI;
            let (sin_r, cos_r) = rot_rad.sin_cos();

            let xform_pt = |px: f64, py: f64| -> (f64, f64) {
                let sx = px * size * asp;
                let sy = py * size;
                let rx = sx * cos_r - sy * sin_r + pan;
                let ry = sx * sin_r + sy * cos_r + tilt;
                px_to_norm(rx, ry, frame_w, frame_h)
            };

            let geom = if is_curve && raw_pts.len() >= 4 && (raw_pts.len() - 1).is_multiple_of(3) {
                let n = (raw_pts.len() - 1) / 3;
                let mut verts = Vec::with_capacity(n);
                for i in 0..n {
                    let a = xform_pt(raw_pts[i * 3].0, raw_pts[i * 3].1);
                    let out_h = xform_pt(raw_pts[i * 3 + 1].0, raw_pts[i * 3 + 1].1);
                    let in_idx = if i == 0 {
                        raw_pts.len() - 2
                    } else {
                        i * 3 - 1
                    };
                    let in_h = xform_pt(raw_pts[in_idx].0, raw_pts[in_idx].1);
                    verts.push(nle_core::BezierVertex {
                        x: a.0,
                        y: a.1,
                        in_x: in_h.0 - a.0,
                        in_y: in_h.1 - a.1,
                        out_x: out_h.0 - a.0,
                        out_y: out_h.1 - a.1,
                        smooth: true,
                    });
                }
                MaskGeometry::Bezier {
                    vertices: verts,
                    closed: true,
                }
            } else {
                let vertices: Vec<nle_core::BezierVertex> = raw_pts
                    .iter()
                    .map(|&(x, y)| {
                        let (nx, ny) = xform_pt(x, y);
                        nle_core::BezierVertex {
                            x: nx,
                            y: ny,
                            in_x: 0.0,
                            in_y: 0.0,
                            out_x: 0.0,
                            out_y: 0.0,
                            smooth: false,
                        }
                    })
                    .collect();
                MaskGeometry::Bezier {
                    vertices,
                    closed: true,
                }
            };

            let (cx0, cy0, rx0, ry0, rot0) =
                geom.bounding_center_and_radii_in_frame(frame_w, frame_h);
            let mut keyframes = Vec::new();
            if !cloud_homographies.is_empty() {
                cloud_homographies.sort_by_key(|(fr, _)| *fr);
                for (fr, h_px) in &cloud_homographies {
                    let h_norm = homography_resolve_px_to_norm(h_px, frame_w, frame_h);
                    let (cx, cy, rx, ry, rot_deg) = decompose_homography_for_ellipse(
                        &h_norm, cx0, cy0, rx0, ry0, rot0, frame_w, frame_h,
                    );
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx,
                        radius_y: ry,
                        rotation_deg: rot_deg,
                        feather: Some(0.0),
                        homography: Some(h_norm),
                    });
                }
            } else if keyframe_snaps.len() > 1 {
                keyframe_snaps.sort_by_key(|(fr, _)| *fr);
                for (fr, snap) in &keyframe_snaps {
                    let s_pan = snap.floats.get(&pan_id).copied().unwrap_or(pan);
                    let s_tilt = snap.floats.get(&tilt_id).copied().unwrap_or(tilt);
                    let s_size = snap
                        .floats
                        .get(&size_id)
                        .copied()
                        .unwrap_or(size)
                        .max(1e-4);
                    let s_rot_rad =
                        snap.floats.get(&rot_id).copied().unwrap_or(rot_rad / std::f64::consts::PI)
                            * std::f64::consts::PI;
                    let (d_sin, d_cos) = (s_rot_rad - rot_rad).sin_cos();
                    let d_scale = s_size / size.max(1e-4);
                    let (nx, ny) = px_to_norm(s_pan, s_tilt, frame_w, frame_h);
                    let (nx0, ny0) = px_to_norm(pan, tilt, frame_w, frame_h);
                    let cx = cx0 + (nx - nx0);
                    let cy = cy0 + (ny - ny0);
                    let _ = (d_sin, d_cos);
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx0 * d_scale,
                        radius_y: ry0 * d_scale,
                        rotation_deg: rot0 - (s_rot_rad - rot_rad).to_degrees(),
                        feather: Some(0.0),
                        homography: None,
                    });
                }
            }

            raw_windows.push(RawResolveWindow {
                layer: MaskLayer {
                    name: if is_curve {
                        "Curve Window".to_string()
                    } else {
                        "Polygon Window".to_string()
                    },
                    blend_mode: if is_mask {
                        MaskBlendMode::Subtract
                    } else {
                        MaskBlendMode::Add
                    },
                    inverted: is_invert,
                    enabled: true,
                    opacity: 100.0,
                    feather: 0.0,
                    expansion: 0.0,
                    geometry: geom,
                    keyframes,
                },
                is_mask_flag: is_mask,
                is_invert_flag: is_invert,
            });
        } else if cid == DRX_GRADIENT_WINDOW_CORRECTOR_ID {
            // Gradient Power Window (Corrector 18): half-plane gradient centered at (Pan, Tilt)
            // with angle `GRAD_ROTATE` (`-deg/180` -> `rad = val * PI`) and softness `GRAD_SOFTNESS` (px).
            let enabled = base.varints.get(&GRAD_ENABLED).copied().unwrap_or(0) != 0;
            if !enabled {
                continue;
            }
            let is_invert = base.varints.get(&GRAD_INVERT).copied().unwrap_or(0) != 0;
            let is_mask = base.varints.get(&GRAD_MASK).copied().unwrap_or(0) != 0;
            let pan = base.floats.get(&GRAD_PAN).copied().unwrap_or(0.0);
            let tilt = base.floats.get(&GRAD_TILT).copied().unwrap_or(0.0);
            let rot_rad = base.floats.get(&GRAD_ROTATE).copied().unwrap_or(0.0) * std::f64::consts::PI;
            let soft_px = base.floats.get(&GRAD_SOFTNESS).copied().unwrap_or(0.0).abs();

            // Approximate the infinite half-plane as a large oriented quad whose bottom edge
            // passes through `(pan, tilt)` at `rot_rad`, feathered by `soft_px`.
            let (sin_r, cos_r) = rot_rad.sin_cos();
            let span = (frame_w.max(frame_h) * 1.5).max(100.0);
            let local_corners = [
                (-span, span),
                (span, span),
                (span, 0.0),
                (-span, 0.0),
            ];
            let mut corners = [(0.0, 0.0); 4];
            for (i, (lx, ly)) in local_corners.into_iter().enumerate() {
                let rx = lx * cos_r - ly * sin_r + pan;
                let ry = lx * sin_r + ly * cos_r + tilt;
                let (nx, ny) = px_to_norm(rx, ry, frame_w, frame_h);
                corners[i] = (
                    if nx.is_finite() {
                        nx.clamp(-10.0, 10.0)
                    } else {
                        0.0
                    },
                    if ny.is_finite() {
                        ny.clamp(-10.0, 10.0)
                    } else {
                        0.0
                    },
                );
            }
            let geom0 = MaskGeometry::Quad { corners };
            let feather0 = resolve_soft_wire_to_norm(soft_px);
            let (cx0, cy0, rx0, ry0, rot0) =
                geom0.bounding_center_and_radii_in_frame(frame_w, frame_h);
            let mut keyframes = Vec::new();
            if !cloud_homographies.is_empty() {
                cloud_homographies.sort_by_key(|(fr, _)| *fr);
                for (fr, h_px) in &cloud_homographies {
                    let h_norm = homography_resolve_px_to_norm(h_px, frame_w, frame_h);
                    let (cx, cy, rx, ry, rot_deg) = decompose_homography_for_ellipse(
                        &h_norm, cx0, cy0, rx0, ry0, rot0, frame_w, frame_h,
                    );
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx,
                        radius_y: ry,
                        rotation_deg: rot_deg,
                        feather: Some(feather0),
                        homography: Some(h_norm),
                    });
                }
            } else if keyframe_snaps.len() > 1 {
                keyframe_snaps.sort_by_key(|(fr, _)| *fr);
                for (fr, snap) in &keyframe_snaps {
                    let s_pan = snap.floats.get(&GRAD_PAN).copied().unwrap_or(pan);
                    let s_tilt = snap.floats.get(&GRAD_TILT).copied().unwrap_or(tilt);
                    let s_rot = snap
                        .floats
                        .get(&GRAD_ROTATE)
                        .copied()
                        .unwrap_or(rot_rad / std::f64::consts::PI)
                        * std::f64::consts::PI;
                    let s_soft = snap
                        .floats
                        .get(&GRAD_SOFTNESS)
                        .copied()
                        .unwrap_or(soft_px)
                        .abs();
                    let (nx, ny) = px_to_norm(s_pan, s_tilt, frame_w, frame_h);
                    let (nx0, ny0) = px_to_norm(pan, tilt, frame_w, frame_h);
                    keyframes.push(MaskKeyframe {
                        time_sec: (fr.saturating_sub(clip_in_frame) as f64 / clip_fps.max(1.0))
                            .max(0.0),
                        center_x: cx0 + (nx - nx0),
                        center_y: cy0 + (ny - ny0),
                        radius_x: rx0,
                        radius_y: ry0,
                        rotation_deg: rot0 - (s_rot - rot_rad).to_degrees(),
                        feather: Some(resolve_soft_wire_to_norm(s_soft)),
                        homography: None,
                    });
                }
            }
            raw_windows.push(RawResolveWindow {
                layer: MaskLayer {
                    name: "Gradient Window".to_string(),
                    blend_mode: if is_mask {
                        MaskBlendMode::Subtract
                    } else {
                        MaskBlendMode::Add
                    },
                    inverted: is_invert,
                    enabled: true,
                    opacity: 100.0,
                    feather: feather0,
                    expansion: 0.0,
                    geometry: geom0,
                    keyframes,
                },
                is_mask_flag: is_mask,
                is_invert_flag: is_invert,
            });
        }
    }

    // Normalize Resolve De Morgan pattern (MaskAndTrack_Sample_v1):
    // When every normal (Mask=0) window is inverted AND every Mask=2 window is inverted,
    // (!A) \ (!B) == B \ A, so swap them to clean Add(B) + Subtract(A) with inverted=false!
    let has_normal = raw_windows.iter().any(|w| !w.is_mask_flag);
    let has_mask = raw_windows.iter().any(|w| w.is_mask_flag);
    if has_normal && has_mask && raw_windows.iter().all(|w| w.is_invert_flag) {
        for w in &mut raw_windows {
            w.layer.inverted = false;
            w.layer.blend_mode = if w.is_mask_flag {
                MaskBlendMode::Add
            } else {
                MaskBlendMode::Subtract
            };
        }
    }

    // Sort so positive (Add) masks come before negative (Subtract) masks (required by Premiere & FCP).
    raw_windows.sort_by_key(|w| match w.layer.blend_mode {
        MaskBlendMode::Add => 0u8,
        MaskBlendMode::Intersect => 1u8,
        MaskBlendMode::Subtract => 2u8,
    });

    let mut out: Vec<MaskLayer> = raw_windows.into_iter().map(|w| w.layer).collect();
    out.extend(ai_masks);
    out
}

/// Parse an OpenFX plugin attachment from a Resolve Color node's `f10` message.
fn parse_node_ofx(f10_bytes: &[u8]) -> Option<(String, Vec<EffectParameter>)> {
    let fields = decode_protobuf(f10_bytes).ok()?;
    let mut plugin_id: Option<String> = None;
    let mut params = Vec::new();

    for f in fields {
        if f.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(eb) = f.value else {
            continue;
        };
        let Ok(ef) = decode_protobuf(&eb) else {
            continue;
        };
        let pid = ef.iter().find_map(|x| match (&x.number, &x.value) {
            (1, ProtoValue::Varint(v)) => Some(*v),
            _ => None,
        });
        let pval = ef.iter().find_map(|x| match (&x.number, &x.value) {
            (2, ProtoValue::Bytes(b)) => Some(b.as_slice()),
            _ => None,
        });
        let (Some(pid), Some(pval)) = (pid, pval) else {
            continue;
        };
        if pid == OFX_PLUGIN_ID {
            if let Ok(sf) = decode_protobuf(pval) {
                for s in sf {
                    if s.number == 5
                        && let ProtoValue::Bytes(b) = s.value
                        && let Ok(text) = String::from_utf8(b)
                        && !text.is_empty()
                    {
                        plugin_id = Some(text);
                    }
                }
            }
        } else if pid == OFX_PARAMS_ID
            && let Ok(vf) = decode_protobuf(pval)
        {
            for v in vf {
                if v.number != 21 {
                    continue;
                }
                let ProtoValue::Bytes(b21) = v.value else {
                    continue;
                };
                let Ok(ofxf) = decode_protobuf(&b21) else {
                    continue;
                };
                for of in ofxf {
                    match (of.number, of.value) {
                        (2, ProtoValue::Bytes(b)) if plugin_id.is_none() => {
                            if let Ok(text) = String::from_utf8(b)
                                && !text.is_empty()
                            {
                                plugin_id = Some(text);
                            }
                        }
                        (5, ProtoValue::Bytes(pb)) => {
                            if let Ok(pentry) = decode_protobuf(&pb) {
                                let pname =
                                    pentry.iter().find_map(|x| match (&x.number, &x.value) {
                                        (1, ProtoValue::Bytes(b)) => {
                                            String::from_utf8(b.clone()).ok()
                                        }
                                        _ => None,
                                    });
                                let val_str =
                                    pentry.iter().find_map(|x| match (&x.number, &x.value) {
                                        (2, ProtoValue::Bytes(vb)) => {
                                            let vfs = decode_protobuf(vb).ok()?;
                                            for vf in vfs {
                                                match (vf.number, vf.value) {
                                                    (1, ProtoValue::Varint(i)) => {
                                                        return Some(i.to_string());
                                                    }
                                                    (2, ProtoValue::Fixed64(bits)) => {
                                                        let d = f64::from_le_bytes(bits);
                                                        return d
                                                            .is_finite()
                                                            .then(|| format!("{d:.6}"));
                                                    }
                                                    (3, ProtoValue::Varint(b)) => {
                                                        return Some(
                                                            if b != 0 { "true" } else { "false" }
                                                                .to_string(),
                                                        );
                                                    }
                                                    (5, ProtoValue::Bytes(sb)) => {
                                                        return String::from_utf8(sb).ok();
                                                    }
                                                    _ => {}
                                                }
                                            }
                                            None
                                        }
                                        _ => None,
                                    });
                                if let (Some(name), Some(value)) = (pname, val_str)
                                    && !matches!(
                                        name.as_str(),
                                        "dstProcessingAlphaMode"
                                            | "srcProcessingAlphaMode"
                                            | "resolvefxVersion"
                                    )
                                {
                                    params.push(EffectParameter {
                                        id: name.clone(),
                                        name,
                                        value,
                                        is_animated: false,
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    plugin_id.map(|id| (id, params))
}

fn friendly_ofx_display_and_category(plugin_id: &str) -> (String, EffectCategory) {
    let lower = plugin_id.to_ascii_lowercase();
    if lower.contains("gaussianblur") {
        ("Gaussian Blur".to_string(), EffectCategory::Blur)
    } else if lower.contains("mosaicblur") {
        ("Mosaic Blur".to_string(), EffectCategory::Stylize)
    } else if lower.contains("multilayeranonymizer") {
        ("Redact Anonymizer".to_string(), EffectCategory::Plugin)
    } else if lower.contains("blur") {
        (
            plugin_id
                .rsplit('.')
                .next()
                .unwrap_or(plugin_id)
                .to_string(),
            EffectCategory::Blur,
        )
    } else {
        (
            plugin_id
                .rsplit('.')
                .next()
                .unwrap_or(plugin_id)
                .to_string(),
            EffectCategory::Plugin,
        )
    }
}

/// Parse Resolve Color Page OpenFX plugins, Power Windows (Linear / Circle + tracking),
/// and Magic Mask nodes from a clip's DRX `Body` hex string into `EffectInstance`s.
pub fn parse_resolve_ofx_and_windows(
    body_hex: &str,
    clip_in_frame: i64,
    clip_fps: f64,
    fallback_w: u32,
    fallback_h: u32,
) -> Vec<EffectInstance> {
    let Some(top) = crate::grade::decode_drx_body_top(body_hex) else {
        return Vec::new();
    };
    parse_resolve_ofx_and_windows_from_top(&top, clip_in_frame, clip_fps, fallback_w, fallback_h)
}

/// Extract timeline frame `(width, height)` from a DRX grade graph's `f1.f3` resolution header.
pub(crate) fn extract_drx_frame_dims(
    f1_fields: &[ProtoField],
    fallback_w: u32,
    fallback_h: u32,
) -> (f64, f64) {
    let mut frame_w = fallback_w.max(1) as f64;
    let mut frame_h = fallback_h.max(1) as f64;
    if let Some(f3_bytes) = f1_fields.iter().find_map(|f| match (&f.number, &f.value) {
        (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    }) && let Ok(rf) = decode_protobuf(f3_bytes)
    {
        for r in rf {
            if let ProtoValue::Varint(v) = r.value {
                if r.number == 1 && v > 0 {
                    frame_w = v as f64;
                } else if r.number == 2 && v > 0 {
                    frame_h = v as f64;
                }
            }
        }
    }
    (frame_w, frame_h)
}

/// Parse Color Page OpenFX, Power Windows, and Magic Mask nodes from pre-decoded top-level DRX fields.
pub fn parse_resolve_ofx_and_windows_from_top(
    top: &[ProtoField],
    clip_in_frame: i64,
    clip_fps: f64,
    fallback_w: u32,
    fallback_h: u32,
) -> Vec<EffectInstance> {
    let Some(f1_bytes) = top.iter().find_map(|f| match (&f.number, &f.value) {
        (1, ProtoValue::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    }) else {
        return Vec::new();
    };
    let Ok(f1_fields) = decode_protobuf(f1_bytes) else {
        return Vec::new();
    };

    let (frame_w, frame_h) = extract_drx_frame_dims(&f1_fields, fallback_w, fallback_h);

    let mut out = Vec::new();
    for (node_idx, f) in f1_fields.iter().enumerate() {
        if f.number != 7 {
            continue;
        }
        let ProtoValue::Bytes(node_bytes) = &f.value else {
            continue;
        };
        let Ok(nf) = decode_protobuf(node_bytes) else {
            continue;
        };
        let masks = nf
            .iter()
            .find_map(|x| match (&x.number, &x.value) {
                (9, ProtoValue::Bytes(b)) => Some(parse_node_windows(
                    b,
                    clip_in_frame,
                    clip_fps,
                    frame_w,
                    frame_h,
                )),
                _ => None,
            })
            .unwrap_or_default();

        let ofx = nf.iter().find_map(|x| match (&x.number, &x.value) {
            (10, ProtoValue::Bytes(b)) => parse_node_ofx(b),
            _ => None,
        });

        let is_animated = masks.iter().any(|m| m.is_tracked());
        if let Some((plugin_id, parameters)) = ofx {
            let (display_name, category) = friendly_ofx_display_and_category(&plugin_id);
            out.push(EffectInstance {
                id: format!("resolve-ofx-{}", node_idx + 1),
                match_name: plugin_id,
                display_name,
                category,
                media_kind: TrackKind::Video,
                enabled: true,
                is_intrinsic: false,
                is_animated,
                parameters,
                masks,
            });
        } else if !masks.is_empty() && !crate::grade::drx_node_has_primary_grade(node_bytes) {
            out.push(EffectInstance {
                id: format!("resolve-pw-{}", node_idx + 1),
                match_name: "resolve.color.power_window".to_string(),
                display_name: "Power Window".to_string(),
                category: EffectCategory::Color,
                media_kind: TrackKind::Video,
                enabled: true,
                is_intrinsic: false,
                is_animated,
                parameters: Vec::new(),
                masks,
            });
        }
    }

    out
}

// ── Writing Resolve Color Page Power Windows & OpenFX Nodes ──────────

/// Determine whether an `EffectInstance` can be written natively as a Resolve Color Page
/// OFX and/or Power Window serial node, returning `(plugin_id_opt, is_builtin_resolvefx)`.
pub fn resolve_native_ofx_target(eff: &EffectInstance) -> Option<(Option<String>, bool)> {
    if !eff.enabled || eff.media_kind != TrackKind::Video {
        return None;
    }
    let lower = eff.match_name.to_ascii_lowercase();
    let dlower = eff.display_name.to_ascii_lowercase();

    if lower.contains("resolvefx.gaussianblur")
        || lower == "resolve.ofx.gaussian_blur"
        || lower.contains("impact_blur_fx")
        || lower.contains("adbe gaussian")
        || lower.ends_with("gaussian.moef")
        || dlower == "gaussian blur"
        || dlower == "gaussian"
    {
        return Some((
            Some("com.blackmagicdesign.resolvefx.gaussianblur".to_string()),
            true,
        ));
    }

    if lower.contains("resolvefx.mosaicblur")
        || lower == "resolve.ofx.mosaic_blur"
        || lower.contains("impact_mosaic_fx")
        || lower.contains("adbe mosaic")
        || lower.ends_with("pixellate.moef")
        || dlower == "mosaic"
        || dlower == "mosaic blur"
        || dlower == "pixellate"
    {
        return Some((
            Some("com.blackmagicdesign.resolvefx.mosaicblur".to_string()),
            true,
        ));
    }

    if lower == "resolve.color.power_window" {
        return Some((None, false));
    }

    // Third-party OpenFX plugin ID (e.g. "me.aagedal.ofx.multilayeranonymizer",
    // rewritten by `apply_effect_decisions` or read directly from Resolve).
    if eff.match_name.contains('.')
        && !lower.starts_with("ae.")
        && !lower.starts_with("premiere.")
        && !lower.starts_with("fcp.")
        && !lower.starts_with("resolve.")
        && !lower.contains(".moef")
        && !lower.starts_with("fxplug:")
    {
        return Some((Some(eff.match_name.clone()), false));
    }

    None
}

#[allow(clippy::too_many_arguments)]
fn encode_circle_snapshot(
    cx: f64,
    cy: f64,
    rx: f64,
    ry: f64,
    rot_deg: f64,
    feather: f64,
    is_invert: bool,
    is_mask: bool,
    frame_w: f64,
    frame_h: f64,
    is_keyframe: bool,
    homography_entries: Option<&[(i64, [f64; 9])]>,
) -> Vec<u8> {
    let (pan, tilt) = norm_to_px(cx, cy, frame_w, frame_h);
    let rx_px = (rx * frame_w).max(1.0);
    let ry_px = (ry * frame_h).max(1.0);
    // In Resolve Corrector 4 (Circle), CIR_SIZE (0x0850_0006) is a uniform Size multiplier
    // (neutral = 1.0) and CIR_ASPECT (0x0850_0004) is the Aspect delta (neutral = 0.0, UI 50.00)
    // where ry_px = CIR_RADIUS * CIR_SIZE and rx_px = ry_px * (1.0 + CIR_ASPECT)
    // (positive CIR_ASPECT > 0 / UI > 50 stretches horizontally wider; negative makes taller/narrower).
    let aspect_delta = ((rx_px / ry_px) - 1.0).clamp(-0.95, 19.0);
    let rot_wire = (-rot_deg / 180.0) as f32;
    let soft_wire = norm_feather_to_resolve_soft_wire(feather);

    let mut f2_fields = Vec::new();
    if is_keyframe {
        f2_fields.push(ProtoField::varint(1, 2));
        f2_fields.push(ProtoField::varint(2, 1));
    } else {
        f2_fields.push(ProtoField::varint(1, 1));
    }
    f2_fields.push(f32_param(CIR_ROTATE, rot_wire));
    f2_fields.push(f32_param(CIR_ASPECT, aspect_delta as f32));
    f2_fields.push(f32_param(CIR_SOFT1, soft_wire));
    f2_fields.push(f32_param(CIR_SIZE, 1.0));
    f2_fields.push(f32_param(CIR_PAN, pan as f32));
    f2_fields.push(f32_param(CIR_TILT, tilt as f32));
    f2_fields.push(varint_param(CIR_ENABLED, 2));
    f2_fields.push(varint_param(CIR_INVERT, if is_invert { 2 } else { 0 }));
    f2_fields.push(varint_param(CIR_MASK, if is_mask { 2 } else { 0 }));
    f2_fields.push(f32_param(CIR_RADIUS, ry_px as f32));
    f2_fields.push(f32_param(CIR_SOFT_IN, 0.0));
    f2_fields.push(f32_param(CIR_SOFT_OUT, 0.0));
    f2_fields.push(mat3_param(CIR_MATRIX, &identity_mat3_f32()));

    if let Some(homos) = homography_entries
        && !homos.is_empty()
    {
        let mut f4_entries = Vec::with_capacity(homos.len());
        for (src_frame, h_norm) in homos {
            let h_px = homography_norm_to_resolve_px(h_norm, frame_w, frame_h);
            let m_f32 = [
                h_px[0] as f32,
                h_px[1] as f32,
                h_px[2] as f32,
                h_px[3] as f32,
                h_px[4] as f32,
                h_px[5] as f32,
                h_px[6] as f32,
                h_px[7] as f32,
                h_px[8] as f32,
            ];
            let m_fields: Vec<ProtoField> = m_f32
                .iter()
                .enumerate()
                .map(|(i, &v)| ProtoField::f32_le((i + 1) as u32, v))
                .collect();
            let p_entry = encode_protobuf(&[
                ProtoField::varint(1, TRACKER_HOMOGRAPHY_ID),
                ProtoField::bytes(
                    2,
                    encode_protobuf(&[ProtoField::bytes(10, encode_protobuf(&m_fields))]),
                ),
            ]);
            f4_entries.push(ProtoField::bytes(
                1,
                encode_protobuf(&[
                    ProtoField::varint(1, ((*src_frame).max(0) as u64) * 2),
                    ProtoField::bytes(2, p_entry),
                ]),
            ));
        }
        f2_fields.push(ProtoField::bytes(4, encode_protobuf(&f4_entries)));
    }

    encode_protobuf(&f2_fields)
}

#[allow(clippy::too_many_arguments)]
fn encode_linear_snapshot(
    corners: &[(f64, f64); 4],
    feather: f64,
    is_invert: bool,
    is_mask: bool,
    frame_w: f64,
    frame_h: f64,
    is_keyframe: bool,
    homography_entries: Option<&[(i64, [f64; 9])]>,
) -> Vec<u8> {
    // Convert canonical [TL, TR, BR, BL] -> Resolve [BL, TL, TR, BR] in centered timeline pixels
    let resolve_order = [corners[3], corners[0], corners[1], corners[2]];
    let px_pts: Vec<(f64, f64)> = resolve_order
        .iter()
        .map(|&(nx, ny)| norm_to_px(nx, ny, frame_w, frame_h))
        .collect();
    let pan = px_pts.iter().map(|p| p.0).sum::<f64>() * 0.25;
    let tilt = px_pts.iter().map(|p| p.1).sum::<f64>() * 0.25;
    let rel_pts: Vec<(f64, f64)> = px_pts.iter().map(|p| (p.0 - pan, p.1 - tilt)).collect();
    let cx = rel_pts.iter().map(|p| p.0).sum::<f64>() * 0.25;
    let cy = rel_pts.iter().map(|p| p.1).sum::<f64>() * 0.25;
    let soft_wire = norm_feather_to_resolve_soft_wire(feather);

    let pt_fields: Vec<ProtoField> = rel_pts
        .iter()
        .map(|&(x, y)| {
            ProtoField::bytes(
                1,
                encode_protobuf(&[
                    ProtoField::f32_le(1, x as f32),
                    ProtoField::f32_le(2, y as f32),
                ]),
            )
        })
        .collect();
    let pts_param = ProtoField::bytes(
        3,
        encode_protobuf(&[
            ProtoField::varint(1, LIN_POINTS),
            ProtoField::bytes(
                2,
                encode_protobuf(&[ProtoField::bytes(9, encode_protobuf(&pt_fields))]),
            ),
        ]),
    );

    let mut f2_fields = Vec::new();
    if is_keyframe {
        f2_fields.push(ProtoField::varint(1, 2));
        f2_fields.push(ProtoField::varint(2, 1));
    } else {
        f2_fields.push(ProtoField::varint(1, 1));
    }
    f2_fields.push(f32_param(LIN_SOFT1, soft_wire));
    f2_fields.push(f32_param(LIN_SOFT2, soft_wire));
    f2_fields.push(f32_param(LIN_SOFT3, soft_wire));
    f2_fields.push(f32_param(LIN_SOFT4, soft_wire));
    f2_fields.push(pts_param);
    f2_fields.push(f32_param(LIN_PAN, pan as f32));
    f2_fields.push(f32_param(LIN_TILT, tilt as f32));
    f2_fields.push(f32_param(LIN_SIZE, 1.0));
    f2_fields.push(f32_param(LIN_ASPECT, 1.0));
    f2_fields.push(f32_param(LIN_CENTROID_X, cx as f32));
    f2_fields.push(f32_param(LIN_CENTROID_Y, cy as f32));
    f2_fields.push(varint_param(LIN_ENABLED, 2));
    f2_fields.push(varint_param(LIN_INVERT, if is_invert { 2 } else { 0 }));
    f2_fields.push(f32_param(LIN_ROTATE, 0.0));
    f2_fields.push(varint_param(LIN_MASK, if is_mask { 2 } else { 0 }));
    f2_fields.push(mat3_param(LIN_MATRIX, &identity_mat3_f32()));

    if let Some(homos) = homography_entries
        && !homos.is_empty()
    {
        let mut f4_entries = Vec::with_capacity(homos.len());
        for (src_frame, h_norm) in homos {
            let h_px = homography_norm_to_resolve_px(h_norm, frame_w, frame_h);
            let m_fields: Vec<ProtoField> = h_px
                .iter()
                .enumerate()
                .map(|(i, &v)| ProtoField::f32_le((i + 1) as u32, v as f32))
                .collect();
            let p_entry = encode_protobuf(&[
                ProtoField::varint(1, TRACKER_HOMOGRAPHY_ID),
                ProtoField::bytes(
                    2,
                    encode_protobuf(&[ProtoField::bytes(10, encode_protobuf(&m_fields))]),
                ),
            ]);
            f4_entries.push(ProtoField::bytes(
                1,
                encode_protobuf(&[
                    ProtoField::varint(1, ((*src_frame).max(0) as u64) * 2),
                    ProtoField::bytes(2, p_entry),
                ]),
            ));
        }
        f2_fields.push(ProtoField::bytes(4, encode_protobuf(&f4_entries)));
    }

    encode_protobuf(&f2_fields)
}

/// Encode non-AI enabled `MaskLayer`s into DRX `f9` repeated `f1` Power Window corrector fields
/// (`Corrector 3` Linear / `Corrector 4` Circle, with manual keyframes or Cloud Tracker homographies).
pub(crate) fn encode_window_corrector_fields(
    masks: &[MaskLayer],
    clip_in_frame: i64,
    clip_fps: f64,
    frame_w: f64,
    frame_h: f64,
) -> Vec<ProtoField> {
    let mut correctors = Vec::new();
    let fps = clip_fps.max(1.0);

    for mask in masks {
        if !mask.enabled || mask.is_ai_mask() {
            continue;
        }
        let (blend_mode, is_invert) = mask.normalized_blend_and_invert();
        let is_mask = blend_mode == MaskBlendMode::Subtract;

        let homos: Vec<(i64, [f64; 9])> = mask
            .keyframes
            .iter()
            .filter_map(|kf| {
                kf.homography.map(|h| {
                    let src_fr = clip_in_frame + (kf.time_sec * fps).round() as i64;
                    (src_fr, h)
                })
            })
            .collect();

        match &mask.geometry {
            MaskGeometry::Ellipse {
                center_x,
                center_y,
                radius_x,
                radius_y,
                rotation_deg,
            } => {
                let f2_base = encode_circle_snapshot(
                    *center_x,
                    *center_y,
                    *radius_x,
                    *radius_y,
                    *rotation_deg,
                    mask.feather,
                    is_invert,
                    is_mask,
                    frame_w,
                    frame_h,
                    false,
                    if homos.is_empty() { None } else { Some(&homos) },
                );
                let mut c_fields = vec![
                    ProtoField::varint(1, DRX_CIRCLE_WINDOW_CORRECTOR_ID),
                    ProtoField::varint(3, 1),
                    ProtoField::bytes(6, encode_protobuf(&[ProtoField::bytes(2, f2_base)])),
                ];
                if homos.is_empty() && mask.keyframes.len() > 1 {
                    for kf in &mask.keyframes {
                        let src_fr = (clip_in_frame + (kf.time_sec * fps).round() as i64).max(0);
                        let f2_kf = encode_circle_snapshot(
                            kf.center_x,
                            kf.center_y,
                            kf.radius_x,
                            kf.radius_y,
                            kf.rotation_deg,
                            kf.feather.unwrap_or(mask.feather),
                            is_invert,
                            is_mask,
                            frame_w,
                            frame_h,
                            true,
                            None,
                        );
                        c_fields.push(ProtoField::bytes(
                            6,
                            encode_protobuf(&[
                                ProtoField::varint(1, (src_fr as u64) * 2),
                                ProtoField::bytes(2, f2_kf),
                            ]),
                        ));
                    }
                }
                correctors.push(ProtoField::bytes(1, encode_protobuf(&c_fields)));
            }
            MaskGeometry::Quad { corners } => {
                let f2_base = encode_linear_snapshot(
                    corners,
                    mask.feather,
                    is_invert,
                    is_mask,
                    frame_w,
                    frame_h,
                    false,
                    if homos.is_empty() { None } else { Some(&homos) },
                );
                let mut c_fields = vec![
                    ProtoField::varint(1, DRX_LINEAR_WINDOW_CORRECTOR_ID),
                    ProtoField::varint(3, 1),
                    ProtoField::bytes(6, encode_protobuf(&[ProtoField::bytes(2, f2_base)])),
                ];
                if homos.is_empty() && mask.keyframes.len() > 1 {
                    let (cx0, cy0, rx0, ry0, rot0) =
                        mask.geometry.bounding_center_and_radii_in_frame(frame_w, frame_h);
                    for kf in &mask.keyframes {
                        let src_fr = (clip_in_frame + (kf.time_sec * fps).round() as i64).max(0);
                        let sx = if rx0 > 1e-6 { kf.radius_x / rx0 } else { 1.0 };
                        let sy = if ry0 > 1e-6 { kf.radius_y / ry0 } else { 1.0 };
                        let d_rot = (kf.rotation_deg - rot0).to_radians();
                        let (sin_r, cos_r) = d_rot.sin_cos();
                        let mut k_corners = [(0.5, 0.5); 4];
                        for (i, &(x, y)) in corners.iter().enumerate() {
                            let dx_px = (x - cx0) * sx * frame_w;
                            let dy_px = (y - cy0) * sy * frame_h;
                            let rx_px = dx_px * cos_r - dy_px * sin_r;
                            let ry_px = dx_px * sin_r + dy_px * cos_r;
                            k_corners[i] = (
                                kf.center_x + rx_px / frame_w.max(1.0),
                                kf.center_y + ry_px / frame_h.max(1.0),
                            );
                        }
                        let f2_kf = encode_linear_snapshot(
                            &k_corners,
                            kf.feather.unwrap_or(mask.feather),
                            is_invert,
                            is_mask,
                            frame_w,
                            frame_h,
                            true,
                            None,
                        );
                        c_fields.push(ProtoField::bytes(
                            6,
                            encode_protobuf(&[
                                ProtoField::varint(1, (src_fr as u64) * 2),
                                ProtoField::bytes(2, f2_kf),
                            ]),
                        ));
                    }
                }
                correctors.push(ProtoField::bytes(1, encode_protobuf(&c_fields)));
            }
            MaskGeometry::Bezier { vertices, .. } if !vertices.is_empty() => {
                if vertices.len() == 4 && vertices.iter().all(|v| !v.smooth) {
                    let corners = [
                        (vertices[0].x, vertices[0].y),
                        (vertices[1].x, vertices[1].y),
                        (vertices[2].x, vertices[2].y),
                        (vertices[3].x, vertices[3].y),
                    ];
                    let f2_base = encode_linear_snapshot(
                        &corners,
                        mask.feather,
                        is_invert,
                        is_mask,
                        frame_w,
                        frame_h,
                        false,
                        if homos.is_empty() { None } else { Some(&homos) },
                    );
                    let mut c_fields = vec![
                        ProtoField::varint(1, DRX_LINEAR_WINDOW_CORRECTOR_ID),
                        ProtoField::varint(3, 1),
                        ProtoField::bytes(6, encode_protobuf(&[ProtoField::bytes(2, f2_base)])),
                    ];
                    if homos.is_empty() && mask.keyframes.len() > 1 {
                        let (cx0, cy0, rx0, ry0, rot0) =
                            mask.geometry.bounding_center_and_radii_in_frame(frame_w, frame_h);
                        for kf in &mask.keyframes {
                            let src_fr =
                                (clip_in_frame + (kf.time_sec * fps).round() as i64).max(0);
                            let sx = if rx0 > 1e-6 { kf.radius_x / rx0 } else { 1.0 };
                            let sy = if ry0 > 1e-6 { kf.radius_y / ry0 } else { 1.0 };
                            let d_rot = (kf.rotation_deg - rot0).to_radians();
                            let (sin_r, cos_r) = d_rot.sin_cos();
                            let mut k_corners = [(0.5, 0.5); 4];
                            for (i, &(x, y)) in corners.iter().enumerate() {
                                let dx_px = (x - cx0) * sx * frame_w;
                                let dy_px = (y - cy0) * sy * frame_h;
                                let rx_px = dx_px * cos_r - dy_px * sin_r;
                                let ry_px = dx_px * sin_r + dy_px * cos_r;
                                k_corners[i] = (
                                    kf.center_x + rx_px / frame_w.max(1.0),
                                    kf.center_y + ry_px / frame_h.max(1.0),
                                );
                            }
                            let f2_kf = encode_linear_snapshot(
                                &k_corners,
                                kf.feather.unwrap_or(mask.feather),
                                is_invert,
                                is_mask,
                                frame_w,
                                frame_h,
                                true,
                                None,
                            );
                            c_fields.push(ProtoField::bytes(
                                6,
                                encode_protobuf(&[
                                    ProtoField::varint(1, (src_fr as u64) * 2),
                                    ProtoField::bytes(2, f2_kf),
                                ]),
                            ));
                        }
                    }
                    correctors.push(ProtoField::bytes(1, encode_protobuf(&c_fields)));
                } else {
                    let (cx, cy, rx, ry, rot_deg) =
                        mask.geometry.bounding_center_and_radii_in_frame(frame_w, frame_h);
                    let f2_base = encode_circle_snapshot(
                        cx,
                        cy,
                        rx,
                        ry,
                        rot_deg,
                        mask.feather,
                        is_invert,
                        is_mask,
                        frame_w,
                        frame_h,
                        false,
                        if homos.is_empty() { None } else { Some(&homos) },
                    );
                    let mut c_fields = vec![
                        ProtoField::varint(1, DRX_CIRCLE_WINDOW_CORRECTOR_ID),
                        ProtoField::varint(3, 1),
                        ProtoField::bytes(6, encode_protobuf(&[ProtoField::bytes(2, f2_base)])),
                    ];
                    if homos.is_empty() && mask.keyframes.len() > 1 {
                        for kf in &mask.keyframes {
                            let src_fr =
                                (clip_in_frame + (kf.time_sec * fps).round() as i64).max(0);
                            let f2_kf = encode_circle_snapshot(
                                kf.center_x,
                                kf.center_y,
                                kf.radius_x,
                                kf.radius_y,
                                kf.rotation_deg,
                                kf.feather.unwrap_or(mask.feather),
                                is_invert,
                                is_mask,
                                frame_w,
                                frame_h,
                                true,
                                None,
                            );
                            c_fields.push(ProtoField::bytes(
                                6,
                                encode_protobuf(&[
                                    ProtoField::varint(1, (src_fr as u64) * 2),
                                    ProtoField::bytes(2, f2_kf),
                                ]),
                            ));
                        }
                    }
                    correctors.push(ProtoField::bytes(1, encode_protobuf(&c_fields)));
                }
            }
            _ => {}
        }
    }

    correctors
}

fn encode_windows_f9(
    masks: &[MaskLayer],
    clip_in_frame: i64,
    clip_fps: f64,
    frame_w: f64,
    frame_h: f64,
) -> Option<Vec<u8>> {
    let mut correctors =
        encode_window_corrector_fields(masks, clip_in_frame, clip_fps, frame_w, frame_h);
    if correctors.is_empty() {
        return None;
    }
    correctors.push(ProtoField::bytes(2, vec![3, 4, 5, 6, 18]));
    Some(encode_protobuf(&correctors))
}

fn translate_param_to_ofx(plugin_id: &str, p: &EffectParameter) -> Option<(String, OfxParamVal)> {
    let lower_plugin = plugin_id.to_ascii_lowercase();
    let pname = p.name.trim();
    let plower = pname.to_ascii_lowercase();
    let vtrim = p.value.trim();
    if vtrim.is_empty() {
        return None;
    }

    if lower_plugin.contains("resolvefx.gaussianblur") {
        if plower == "hstrength" {
            let v: f64 = vtrim.parse().ok()?;
            if !v.is_finite() {
                return None;
            }
            return Some(("HStrength".to_string(), OfxParamVal::F64(v.clamp(0.0, 1.0))));
        }
        if plower == "amount" || plower == "blurriness" {
            let v: f64 = vtrim.parse().ok()?;
            if !v.is_finite() {
                return None;
            }
            // FCP Amount is 0..1, Premiere Amount/Blurriness is 0..100+
            let strength = if v <= 1.0 {
                v.clamp(0.0, 1.0)
            } else {
                (v / 60.0).clamp(0.05, 1.0)
            };
            return Some(("HStrength".to_string(), OfxParamVal::F64(strength)));
        }
        return None;
    }

    if lower_plugin.contains("resolvefx.mosaicblur") {
        if (plower == "pixelfrequency" || plower == "num. tiles")
            && let Ok(v) = vtrim.parse::<f64>()
            && v.is_finite()
        {
            return Some((
                "pixelFrequency".to_string(),
                OfxParamVal::F64(v.clamp(2.0, 200.0)),
            ));
        }
        return None;
    }

    // Third-party OFX (including Redact / Multi-Layer Anonymizer cross-NLE parameter mapping!)
    let mapped_name = match plower.as_str() {
        "distortion amount" | "distortamount" => "distortAmount",
        "distortion scale" | "distortscale" => "distortScale",
        "blur radius" | "blurradius" => "blurRadius",
        "mosaic block size" | "mosaicblocksize" => "mosaicBlockSize",
        "random seed" | "randomseed" => "randomSeed",
        "temporal jitter" | "temporaljitter" => "temporalJitter",
        "blackout" => "blackout",
        "mosaic shape" | "mosaicshape" => "mosaicShape",
        "blur after mosaic" | "bluraftermosaic" => "blurAfterMosaic",
        "desaturate" => "desaturate",
        "cell noise" | "cellnoise" => "cellNoise",
        "colour noise" | "color noise" | "colournoise" => "colourNoise",
        "enable distortion" | "enabledistortion" => "enableDistortion",
        "enable blur" | "enableblur" => "enableBlur",
        "enable mosaic" | "enablemosaic" => "enableMosaic",
        "smooth jitter" | "smoothjitter" => "smoothJitter",
        "frosted glass" | "frostedglass" => "frostedGlass",
        "frost amount" | "frostamount" => "frostAmount",
        _ => {
            // Pass through native OFX camelCase / identifier names directly
            if !pname.is_empty() && !pname.contains(' ') {
                pname
            } else {
                return None;
            }
        }
    };

    if vtrim.eq_ignore_ascii_case("true") {
        return Some((mapped_name.to_string(), OfxParamVal::Bool(true)));
    }
    if vtrim.eq_ignore_ascii_case("false") {
        return Some((mapped_name.to_string(), OfxParamVal::Bool(false)));
    }
    // Preserve integer wire type (`f1` varint) for explicit integer/choice parameters
    if !vtrim.contains('.')
        && !vtrim.contains('e')
        && !vtrim.contains('E')
        && let Ok(iv) = vtrim.parse::<u64>()
        && !matches!(
            mapped_name,
            "horiStrength"
                | "vertStrength"
                | "pixelFrequency"
                | "aspectRatio"
                | "sharpness"
                | "cellRoundness"
                | "borderSize"
                | "frostAmount"
        )
    {
        return Some((mapped_name.to_string(), OfxParamVal::Int(iv)));
    }
    if let Ok(f) = vtrim.parse::<f64>()
        && f.is_finite()
    {
        return Some((mapped_name.to_string(), OfxParamVal::F64(f)));
    }
    if !vtrim.is_empty() {
        return Some((mapped_name.to_string(), OfxParamVal::Str(vtrim.to_string())));
    }
    None
}

enum OfxParamVal {
    Int(u64),
    F64(f64),
    Bool(bool),
    Str(String),
}

fn encode_ofx_f10(
    node_id: u64,
    plugin_id: &str,
    is_builtin_resolvefx: bool,
    eff: &EffectInstance,
) -> Vec<u8> {
    let plugin_id_wire = plugin_id.to_ascii_lowercase();
    let context = if is_builtin_resolvefx {
        "OfxImageEffectContextFilter"
    } else {
        "OfxImageEffectContextGeneral"
    };
    let inst_id = format!("{context}_{}_{node_id}", Uuid::new_v4());

    let mut ofx_param_fields = vec![
        ProtoField::varint(1, OFX_MAGIC_OFY),
        ProtoField::bytes(2, plugin_id_wire.as_bytes().to_vec()),
        ProtoField::bytes(3, context.as_bytes().to_vec()),
        ProtoField::varint(4, 1),
    ];

    let mut seen = BTreeMap::new();
    for p in &eff.parameters {
        if let Some((k, v)) = translate_param_to_ofx(&plugin_id_wire, p) {
            seen.insert(k, v);
        }
    }
    if is_builtin_resolvefx {
        seen.entry("dstProcessingAlphaMode".to_string())
            .or_insert(OfxParamVal::Int(0));
        seen.entry("srcProcessingAlphaMode".to_string())
            .or_insert(OfxParamVal::Int(0));
        if plugin_id_wire.contains("gaussianblur") {
            seen.entry("HStrength".to_string())
                .or_insert(OfxParamVal::F64(0.333333));
            seen.entry("resolvefxVersion".to_string())
                .or_insert(OfxParamVal::Str("3.2".to_string()));
        } else if plugin_id_wire.contains("mosaicblur") {
            seen.entry("resolvefxVersion".to_string())
                .or_insert(OfxParamVal::Str("4.1".to_string()));
        }
    }

    for (name, val) in seen {
        let v_bytes = match val {
            OfxParamVal::Int(i) => encode_protobuf(&[ProtoField::varint(1, i)]),
            OfxParamVal::F64(d) => encode_protobuf(&[ProtoField::f64_le(2, d)]),
            OfxParamVal::Bool(b) => {
                encode_protobuf(&[ProtoField::varint(3, if b { 1 } else { 0 })])
            }
            OfxParamVal::Str(s) => encode_protobuf(&[ProtoField::bytes(5, s.into_bytes())]),
        };
        ofx_param_fields.push(ProtoField::bytes(
            5,
            encode_protobuf(&[
                ProtoField::bytes(1, name.into_bytes()),
                ProtoField::bytes(2, v_bytes),
            ]),
        ));
    }

    let f21 = encode_protobuf(&[ProtoField::bytes(21, encode_protobuf(&ofx_param_fields))]);

    let entries = vec![
        ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, OFX_ENABLE_ID),
                ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(2, 2)])),
            ]),
        ),
        ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, OFX_PLUGIN_ID),
                ProtoField::bytes(
                    2,
                    encode_protobuf(&[ProtoField::bytes(5, plugin_id_wire.as_bytes().to_vec())]),
                ),
            ]),
        ),
        ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, OFX_INSTANCE_ID),
                ProtoField::bytes(
                    2,
                    encode_protobuf(&[ProtoField::bytes(5, inst_id.into_bytes())]),
                ),
            ]),
        ),
        ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, OFX_FLAG_63),
                ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(4, 1)])),
            ]),
        ),
        ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, OFX_PARAMS_ID),
                ProtoField::bytes(2, f21),
            ]),
        ),
        ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, OFX_FLAG_D2),
                ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(4, 1)])),
            ]),
        ),
    ];

    encode_protobuf(&entries)
}

/// Build a Resolve DRX serial node (`f7`) carrying an OpenFX plugin and/or Power Windows.
#[allow(clippy::too_many_arguments)]
pub fn build_ofx_and_window_drx_node(
    node_id: u64,
    index: u64,
    eff: &EffectInstance,
    clip_in_frame: i64,
    clip_fps: f64,
    width: u32,
    height: u32,
    ts: u64,
) -> Option<ProtoField> {
    let (plugin_id_opt, is_builtin) = resolve_native_ofx_target(eff)?;
    let frame_w = width.max(1) as f64;
    let frame_h = height.max(1) as f64;

    let label = if eff.display_name.is_empty() {
        plugin_id_opt
            .as_deref()
            .unwrap_or("Power Window")
            .to_string()
    } else {
        eff.display_name.clone()
    };

    let mut fields = vec![
        ProtoField::varint(1, node_id),
        ProtoField::varint(2, index),
        ProtoField::varint(4, 190 + (index - 1) * 270),
        ProtoField::varint(5, 180),
        ProtoField::bytes(6, label.into_bytes()),
        ProtoField::varint(7, 1),
        ProtoField::varint(8, 44),
    ];

    if let Some(f9) = encode_windows_f9(&eff.masks, clip_in_frame, clip_fps, frame_w, frame_h) {
        fields.push(ProtoField::bytes(9, f9));
    }

    let f10 = if let Some(ref pid) = plugin_id_opt {
        encode_ofx_f10(node_id, pid, is_builtin, eff)
    } else {
        encode_protobuf(&[ProtoField::bytes(
            1,
            encode_protobuf(&[
                ProtoField::varint(1, OFX_ENABLE_ID),
                ProtoField::bytes(2, encode_protobuf(&[ProtoField::varint(2, 2)])),
            ]),
        )])
    };
    fields.push(ProtoField::bytes(10, f10));
    fields.push(ProtoField::varint(12, ts));

    Some(ProtoField::bytes(7, encode_protobuf(&fields)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_param_mat3_rejects_duplicates_and_non_finite() {
        let dup_mfields: Vec<ProtoField> = (0..9)
            .map(|_| ProtoField::f32_le(1, 1.0f32))
            .collect();
        let dup_blob = encode_protobuf(&[ProtoField::bytes(10, encode_protobuf(&dup_mfields))]);
        assert!(read_param_mat3(&dup_blob).is_none());

        let nan_mfields: Vec<ProtoField> = (1..=9)
            .map(|i| {
                let v = if i == 5 { f32::NAN } else { 1.0f32 };
                ProtoField::f32_le(i, v)
            })
            .collect();
        let nan_blob = encode_protobuf(&[ProtoField::bytes(10, encode_protobuf(&nan_mfields))]);
        assert!(read_param_mat3(&nan_blob).is_none());

        let valid_mfields: Vec<ProtoField> = (1..=9)
            .map(|i| ProtoField::f32_le(i, i as f32))
            .collect();
        let valid_blob =
            encode_protobuf(&[ProtoField::bytes(10, encode_protobuf(&valid_mfields))]);
        assert!(read_param_mat3(&valid_blob).is_some());
    }
}
