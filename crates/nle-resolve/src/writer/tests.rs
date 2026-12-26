use super::effects::build_video_effects_payload;
use super::transitions::{build_resolve_transition_xml, resolve_transition_position};
use crate::binary::{ProtoValue, decode_protobuf, decode_wrapper_hex};
use nle_core::{Clip, MotionTransform, Transition};

fn make_clip(start: i64, end: i64) -> Clip {
    Clip {
        start_frame: start,
        end_frame: end,
        ..Default::default()
    }
}

#[test]
fn resolve_transition_position_handles_short_clips_and_one_frame_gaps() {
    // End-on-Edit transition [0, 25] on short clip [0, 25] adjacent to [25, 100] -> Position 2 (cut)
    let short_clips = vec![make_clip(0, 25), make_clip(25, 100)];
    let end_on_edit = Transition {
        name: "Cross Dissolve".into(),
        effect_id: "Cross Dissolve".into(),
        start_frame: 0,
        end_frame: 25,
        alignment: "end".into(),
        ..Default::default()
    };
    assert_eq!(resolve_transition_position(&end_on_edit, &short_clips, 3), 2);

    // Tail fade-out [75, 100] on [0, 100] next to 1-frame gap [100, 101] + [101, 200] -> Position 3 (tail)
    let gap_clips = vec![make_clip(0, 100), make_clip(101, 200)];
    let tail_fade = Transition {
        name: "Cross Dissolve".into(),
        effect_id: "Cross Dissolve".into(),
        start_frame: 75,
        end_frame: 100,
        alignment: "end".into(),
        ..Default::default()
    };
    assert_eq!(resolve_transition_position(&tail_fade, &gap_clips, 3), 3);

    // Centered odd-duration cut transition [87, 112] on cut 100 between [0, 100] and [100, 200] -> Position 2
    let adj_clips = vec![make_clip(0, 100), make_clip(100, 200)];
    let odd_center = Transition {
        name: "Cross Dissolve".into(),
        effect_id: "Cross Dissolve".into(),
        start_frame: 87,
        end_frame: 112,
        alignment: "center".into(),
        ..Default::default()
    };
    assert_eq!(resolve_transition_position(&odd_center, &adj_clips, 2), 2);
}

#[test]
fn resolve_transition_push_slide_direction_blur_and_blur_dissolve_zoom_blur() {
    let clips = vec![make_clip(0, 100), make_clip(100, 200)];

    // 1. Explicit "left" parameter must NOT be overridden by "Right" in the name
    let mut tr_left = Transition {
        name: "Push Right".into(),
        effect_id: "Push Right".into(),
        start_frame: 88,
        end_frame: 112,
        alignment: "center".into(),
        ..Default::default()
    };
    tr_left
        .parameters
        .insert("direction".into(), "left".into());
    let (xml_left, approx) = build_resolve_transition_xml(&tr_left, &clips, 0, false).unwrap();
    assert!(!approx);
    assert!(xml_left.contains("<PrettyType>Push</PrettyType>"));
    assert!(
        xml_left.contains("<EffectFiltersBA/>"),
        "explicit left direction without blur must emit empty EffectFiltersBA, got: {xml_left}"
    );

    // 2. Premiere degree angles ("90", "180", "270") must be rejected as Resolve direction enums
    for deg in ["90", "180", "270"] {
        let mut tr_deg = Transition {
            name: "Push".into(),
            effect_id: "Push".into(),
            start_frame: 88,
            end_frame: 112,
            alignment: "center".into(),
            ..Default::default()
        };
        tr_deg.parameters.insert("direction".into(), deg.into());
        let (xml_deg, _) = build_resolve_transition_xml(&tr_deg, &clips, 0, false).unwrap();
        assert!(
            xml_deg.contains("<EffectFiltersBA/>"),
            "degree angle {deg} must not emit EffectFiltersBA, got: {xml_deg}"
        );
    }

    // 3. 0% motion blur in name must NOT emit EffectFiltersBA
    let tr_zero_blur = Transition {
        name: "Push (Motion Blur 0%)".into(),
        effect_id: "Push (Motion Blur 0%)".into(),
        start_frame: 88,
        end_frame: 112,
        alignment: "center".into(),
        ..Default::default()
    };
    let (xml_zb, _) = build_resolve_transition_xml(&tr_zero_blur, &clips, 0, false).unwrap();
    assert!(
        xml_zb.contains("<EffectFiltersBA/>"),
        "0% motion blur must not emit EffectFiltersBA, got: {xml_zb}"
    );

    // 4. "Slide Up" falls back to direction enum 2 when no explicit parameter is set
    let tr_up = Transition {
        name: "Slide Up".into(),
        effect_id: "Slide Up".into(),
        start_frame: 88,
        end_frame: 112,
        alignment: "center".into(),
        ..Default::default()
    };
    let (xml_up, _) = build_resolve_transition_xml(&tr_up, &clips, 0, false).unwrap();
    assert!(xml_up.contains("<PrettyType>Slide</PrettyType>"));
    assert!(!xml_up.contains("<EffectFiltersBA/>"));

    // 5. Blur Dissolve maps natively without falling through to Cross Dissolve
    let tr_bd = Transition {
        name: "Blur Dissolve".into(),
        effect_id: "resolve.transition.blur_dissolve".into(),
        start_frame: 88,
        end_frame: 112,
        alignment: "center".into(),
        ..Default::default()
    };
    let (xml_bd, approx_bd) = build_resolve_transition_xml(&tr_bd, &clips, 0, false).unwrap();
    assert!(!approx_bd);
    assert!(xml_bd.contains("<PrettyType>Blur Dissolve</PrettyType>"));

    // 6. Zoom Blur maps to Fusion Transition with Templates/Edit/Transitions/Zoom Blur FieldsBlob
    let tr_zoom = Transition {
        name: "Zoom Blur".into(),
        effect_id: "resolve.transition.zoom_blur".into(),
        start_frame: 88,
        end_frame: 112,
        alignment: "center".into(),
        ..Default::default()
    };
    let (xml_zoom, approx_zoom) =
        build_resolve_transition_xml(&tr_zoom, &clips, 0, false).unwrap();
    assert!(!approx_zoom);
    assert!(xml_zoom.contains("<PrettyType>Fusion Transition</PrettyType>"));
    assert!(xml_zoom.contains("<Name>Zoom Blur</Name>"));
    let doc = roxmltree::Document::parse(&xml_zoom).unwrap();
    let fb_hex = doc
        .descendants()
        .find(|n| n.has_tag_name("FieldsBlob"))
        .and_then(|n| n.text())
        .expect("Fusion Transition FieldsBlob");
    let raw = decode_wrapper_hex(fb_hex).expect("decode wrapper");
    let outer = decode_protobuf(&raw).expect("decode outer");
    let f1_bytes = outer
        .iter()
        .find_map(|f| match (f.number, &f.value) {
            (1, ProtoValue::Bytes(b)) => Some(b.as_slice()),
            _ => None,
        })
        .expect("f1");
    let inner = decode_protobuf(f1_bytes).expect("decode inner");
    let tpl = inner
        .iter()
        .find_map(|f| match (f.number, &f.value) {
            (4, ProtoValue::Bytes(b)) => std::str::from_utf8(b).ok(),
            _ => None,
        })
        .expect("f1.f4 template path");
    assert_eq!(tpl, "Templates/Edit/Transitions/Zoom Blur");
}

#[test]
fn video_effects_payload_guards_nonfinite_pitch_yaw_crop_softness_and_clamps_softness() {
    let nonfinite_clip = Clip {
        motion: MotionTransform {
            pitch: f64::NAN,
            yaw: f64::INFINITY,
            crop_softness: f64::NEG_INFINITY,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(
        build_video_effects_payload(&nonfinite_clip, 0, 25.0, (1920, 1080), 1.0, (1920, 1080))
            .is_none(),
        "non-finite pitch/yaw/crop_softness must not trigger Filter 4 / Filter 6"
    );

    let extreme_soft_clip = Clip {
        motion: MotionTransform {
            crop_softness: -250.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let hex = build_video_effects_payload(
        &extreme_soft_clip,
        0,
        25.0,
        (1920, 1080),
        1.0,
        (1920, 1080),
    )
    .expect("payload for extreme crop_softness");
    let raw = decode_wrapper_hex(&hex).unwrap();
    let outer = decode_protobuf(&raw).unwrap();
    let f6_bytes = outer
        .iter()
        .find_map(|f| match (f.number, &f.value) {
            (1, ProtoValue::Bytes(b)) => Some(b.as_slice()),
            _ => None,
        })
        .unwrap();
    let f6 = decode_protobuf(f6_bytes).unwrap();
    let param58_val = f6
        .iter()
        .filter(|f| f.number == 9)
        .find_map(|f| {
            let ProtoValue::Bytes(pb) = &f.value else {
                return None;
            };
            let pf = decode_protobuf(pb).ok()?;
            let pid = pf.iter().find_map(|x| match (x.number, &x.value) {
                (1, ProtoValue::Varint(v)) => Some(*v),
                _ => None,
            })?;
            if pid != 58 {
                return None;
            }
            let curve = pf.iter().find_map(|x| match (x.number, &x.value) {
                (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            })?;
            let cf = decode_protobuf(curve).ok()?;
            let kf = cf.iter().find_map(|x| match (x.number, &x.value) {
                (1, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            })?;
            let kff = decode_protobuf(kf).ok()?;
            kff.iter().find_map(|x| match (x.number, &x.value) {
                (2, ProtoValue::Fixed64(arr)) => Some(f64::from_le_bytes(*arr)),
                _ => None,
            })
        })
        .expect("Param 58");
    assert!((param58_val - (-100.0)).abs() < 1e-6);
}
