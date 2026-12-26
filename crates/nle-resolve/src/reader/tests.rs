use super::effects::decode_effect_filters;
use crate::binary::{ProtoField, ProtoValue, encode_protobuf, encode_wrapper_hex};
use nle_core::Rational;

#[test]
fn decodes_static_anchor_point_filter4_param48_qpointf() {
    // Resolve 21.2 stores static AnchorPoint (Filter 4, Param 48) as p.f3 -> c.f1 -> k.f7
    // containing 16 bytes of two big-endian f64 values (QPointF: x right, y up).
    let mut qpoint = Vec::with_capacity(16);
    qpoint.extend_from_slice(&(-0.014583333333333332_f64).to_be_bytes());
    qpoint.extend_from_slice(&0.025_f64.to_be_bytes());

    let kf = encode_protobuf(&[ProtoField::bytes(7, qpoint)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    let param = encode_protobuf(&[ProtoField::varint(1, 48), ProtoField::bytes(3, curve)]);
    let filter = encode_protobuf(&[ProtoField::varint(1, 4), ProtoField::bytes(9, param)]);
    let outer = encode_protobuf(&[ProtoField::bytes(1, filter)]);
    let hex = encode_wrapper_hex(&outer);

    let parsed = decode_effect_filters(&hex, 0, 100, Rational::FPS_50);
    assert!((parsed.motion.anchor_x - (-0.014583333333333332)).abs() < 1e-12);
    assert!((parsed.motion.anchor_y - (-0.025)).abs() < 1e-12);
}

#[test]
fn decodes_f10_bezier_ai_reframe_and_audio_tension_keyframes() {
    // Build Filter 4 Param 40 (Pan) with `flags = 0x000D` (64 B/entry = 16 B scalar + 48 B Bezier handles)
    let mut pan_body = Vec::new();
    for &(frame, val) in &[(0i32, -0.25f64), (50i32, 0.125f64), (100i32, 0.30f64)] {
        pan_body.extend_from_slice(&frame.to_le_bytes());
        pan_body.extend_from_slice(&0u16.to_le_bytes());
        pan_body.extend_from_slice(&0x000Du16.to_le_bytes());
        pan_body.extend_from_slice(&val.to_le_bytes());
        pan_body.extend_from_slice(&[0u8; 48]); // 6 × f64le Bezier handles
    }
    let mut pan_f10 = (-(pan_body.len() as i32) as u32).to_be_bytes().to_vec();
    pan_f10.extend_from_slice(&pan_body);

    // Build Filter 4 Param 48 (Anchor) with `flags = 0x0035` (72 B/entry = 24 B point + 48 B Bezier handles)
    let mut anc_body = Vec::new();
    for &(frame, x, y) in &[(0i32, 0.1f64, 0.2f64), (100i32, -0.15f64, 0.05f64)] {
        anc_body.extend_from_slice(&frame.to_le_bytes());
        anc_body.extend_from_slice(&0u16.to_le_bytes());
        anc_body.extend_from_slice(&0x0035u16.to_le_bytes());
        anc_body.extend_from_slice(&x.to_le_bytes());
        anc_body.extend_from_slice(&y.to_le_bytes());
        anc_body.extend_from_slice(&[0u8; 48]);
    }
    let mut anc_f10 = (-(anc_body.len() as i32) as u32).to_be_bytes().to_vec();
    anc_f10.extend_from_slice(&anc_body);

    // Build Filter 124 Param 95 (Audio Volume) with `flags = 0x020C` (24 B/entry = 16 B scalar + 8 B tension)
    let mut vol_body = Vec::new();
    for &(frame, db) in &[(10i32, -3.5f64), (80i32, -12.0f64)] {
        vol_body.extend_from_slice(&frame.to_le_bytes());
        vol_body.extend_from_slice(&0u16.to_le_bytes());
        vol_body.extend_from_slice(&0x020Cu16.to_le_bytes());
        vol_body.extend_from_slice(&db.to_le_bytes());
        vol_body.extend_from_slice(&0.333333_f64.to_le_bytes());
    }
    let mut vol_f10 = (-(vol_body.len() as i32) as u32).to_be_bytes().to_vec();
    vol_f10.extend_from_slice(&vol_body);

    let pan_param = encode_protobuf(&[ProtoField::varint(1, 40), ProtoField::bytes(10, pan_f10)]);
    let anc_param = encode_protobuf(&[ProtoField::varint(1, 48), ProtoField::bytes(10, anc_f10)]);
    let f4 = encode_protobuf(&[
        ProtoField::varint(1, 4),
        ProtoField::bytes(9, pan_param),
        ProtoField::bytes(9, anc_param),
    ]);
    let vol_param = encode_protobuf(&[ProtoField::varint(1, 95), ProtoField::bytes(10, vol_f10)]);
    let f124 = encode_protobuf(&[ProtoField::varint(1, 124), ProtoField::bytes(9, vol_param)]);
    let outer = encode_protobuf(&[ProtoField::bytes(1, f4), ProtoField::bytes(1, f124)]);
    let hex = encode_wrapper_hex(&outer);

    let parsed = decode_effect_filters(&hex, 0, 100, Rational::FPS_25);
    assert_eq!(parsed.motion.position_keyframes.len(), 3);
    assert!((parsed.motion.position_keyframes[0].x - (-0.25)).abs() < 1e-6);
    assert!((parsed.motion.position_keyframes[1].x - 0.125).abs() < 1e-6);
    assert!((parsed.motion.position_keyframes[2].x - 0.30).abs() < 1e-6);
    assert_eq!(parsed.motion.anchor_keyframes.len(), 2);
    assert!((parsed.motion.anchor_keyframes[0].x - 0.1).abs() < 1e-6);
    assert!((parsed.motion.anchor_keyframes[0].y - (-0.2)).abs() < 1e-6);
    assert_eq!(parsed.volume_keyframes.len(), 2);
    assert!((parsed.volume_keyframes[0].value - (-3.5)).abs() < 1e-6);
    assert!((parsed.volume_keyframes[1].value - (-12.0)).abs() < 1e-6);
}

fn encode_test_f10_scalar(pts: &[(i32, f64)]) -> Vec<u8> {
    let mut body = Vec::new();
    for &(frame, val) in pts {
        body.extend_from_slice(&frame.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&0x000Cu16.to_le_bytes());
        body.extend_from_slice(&val.to_le_bytes());
    }
    let mut out = (-(body.len() as i32) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

fn encode_test_f10_point(pts: &[(i32, f64, f64)]) -> Vec<u8> {
    let mut body = Vec::new();
    for &(frame, x, y) in pts {
        body.extend_from_slice(&frame.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&0x0034u16.to_le_bytes());
        body.extend_from_slice(&x.to_le_bytes());
        body.extend_from_slice(&y.to_le_bytes());
    }
    let mut out = (-(body.len() as i32) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

fn encode_test_static_f64_param(pid: u64, val: f64) -> Vec<u8> {
    let kf = encode_protobuf(&[ProtoField {
        number: 2,
        value: ProtoValue::Fixed64(val.to_le_bytes()),
    }]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

#[test]
fn dynamic_zoom_does_not_clobber_manual_filter4_transform() {
    // Filter 118 (Dynamic Zoom): size 1.0 -> 0.5 (100% -> 200%), center (0,0) -> (0.2, 0.1)
    let dz_center = encode_protobuf(&[
        ProtoField::varint(1, 60),
        ProtoField::bytes(10, encode_test_f10_point(&[(0, 0.0, 0.0), (100, 0.2, 0.1)])),
    ]);
    let dz_size = encode_protobuf(&[
        ProtoField::varint(1, 61),
        ProtoField::bytes(10, encode_test_f10_scalar(&[(0, 1.0), (100, 0.5)])),
    ]);
    let f118 = encode_protobuf(&[
        ProtoField::varint(1, 118),
        ProtoField::bytes(9, dz_center),
        ProtoField::bytes(9, dz_size),
    ]);

    // Case A: Manual Filter 4 animated ZoomX & Pan
    let f4_anim = encode_protobuf(&[
        ProtoField::varint(1, 4),
        ProtoField::bytes(
            9,
            encode_protobuf(&[
                ProtoField::varint(1, 42),
                ProtoField::bytes(10, encode_test_f10_scalar(&[(0, 1.25), (100, 1.5)])),
            ]),
        ),
        ProtoField::bytes(
            9,
            encode_protobuf(&[
                ProtoField::varint(1, 40),
                ProtoField::bytes(10, encode_test_f10_scalar(&[(0, -0.1), (100, 0.1)])),
            ]),
        ),
    ]);
    let hex_anim = encode_wrapper_hex(&encode_protobuf(&[
        ProtoField::bytes(1, f4_anim),
        ProtoField::bytes(1, f118.clone()),
    ]));
    let parsed_anim = decode_effect_filters(&hex_anim, 0, 100, Rational::FPS_25);
    assert!((parsed_anim.motion.scale - 125.0).abs() < 1e-3);
    assert_eq!(parsed_anim.motion.scale_keyframes.len(), 2);
    assert!((parsed_anim.motion.scale_keyframes[1].value - 150.0).abs() < 1e-3);
    assert_eq!(parsed_anim.motion.position_keyframes.len(), 2);
    assert!((parsed_anim.motion.position_keyframes[0].x - (-0.1)).abs() < 1e-4);
    assert!((parsed_anim.motion.position_keyframes[1].x - 0.1).abs() < 1e-4);

    // Case B: Manual Filter 4 static ZoomX (1.4 -> 140%) & Pan (0.25)
    let f4_static = encode_protobuf(&[
        ProtoField::varint(1, 4),
        ProtoField::bytes(9, encode_test_static_f64_param(42, 1.4)),
        ProtoField::bytes(9, encode_test_static_f64_param(40, 0.25)),
    ]);
    let hex_static = encode_wrapper_hex(&encode_protobuf(&[
        ProtoField::bytes(1, f4_static),
        ProtoField::bytes(1, f118),
    ]));
    let parsed_static = decode_effect_filters(&hex_static, 0, 100, Rational::FPS_25);
    assert!((parsed_static.motion.scale - 140.0).abs() < 1e-3);
    assert!(parsed_static.motion.scale_keyframes.is_empty());
    assert!((parsed_static.motion.position_x - 0.25).abs() < 1e-4);
    assert!(parsed_static.motion.position_keyframes.is_empty());
}

#[test]
fn dynamic_zoom_pan_only_constant_zoom_preserves_scale() {
    // Pan-only Dynamic Zoom at constant s0 == s1 == 0.5 (200% zoom)
    let dz_center = encode_protobuf(&[
        ProtoField::varint(1, 60),
        ProtoField::bytes(
            10,
            encode_test_f10_point(&[(0, -0.1, 0.0), (100, 0.1, 0.0)]),
        ),
    ]);
    let dz_size = encode_protobuf(&[
        ProtoField::varint(1, 61),
        ProtoField::bytes(10, encode_test_f10_scalar(&[(0, 0.5), (100, 0.5)])),
    ]);
    let f118 = encode_protobuf(&[
        ProtoField::varint(1, 118),
        ProtoField::bytes(9, dz_center),
        ProtoField::bytes(9, dz_size),
    ]);
    let hex = encode_wrapper_hex(&encode_protobuf(&[ProtoField::bytes(1, f118)]));

    let parsed = decode_effect_filters(&hex, 0, 100, Rational::FPS_25);
    assert!((parsed.motion.scale - 200.0).abs() < 1e-3);
    assert!(parsed.motion.scale_keyframes.is_empty());
    assert_eq!(parsed.motion.position_keyframes.len(), 2);
    assert!((parsed.motion.position_keyframes[0].x - 0.2).abs() < 1e-4);
    assert!((parsed.motion.position_keyframes[1].x - (-0.2)).abs() < 1e-4);
}
