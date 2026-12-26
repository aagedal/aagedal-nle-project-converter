use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn roundtrips_start_tc_offset_and_transitions() {
    let project = Project {
        name: "TC & Transitions".into(),
        source_format: NleFormat::DaVinciResolve,
        sequences: vec![Sequence {
            id: "seq-tc".into(),
            name: "Timeline 1".into(),
            kind: SequenceKind::Timeline,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_24,
            duration_frames: 200,
            start_tc_frame: 86_400, // 01:00:00:00 @ 24fps
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "v1".into(),
                    name: "ShotA.mp4".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/ShotA.mp4".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 10,
                    source_out_frame: 210,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: Rational::FPS_24,
                    source_width: 3840,
                    source_height: 2160,
                    speed_percent: 100.0,
                    reversed: false,
                    speed_keyframes: vec![],
                    retime_interpolation: RetimeInterpolation::OpticalFlow,
                    enabled: true,
                    audio_channel: 1,
                    link_group_id: None,
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    lumetri_effects: vec![],
                    effects: vec![],
                    markers: vec![],
                    ..Default::default()
                }],
                transitions: vec![Transition {
                    name: "Cross Dissolve".into(),
                    effect_id: "Cross Dissolve".into(),
                    start_frame: 88,
                    end_frame: 112,
                    alignment: "center".into(),
                    ..Default::default()
                }],
                markers: vec![],
            }],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 1,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![],
                transitions: vec![Transition {
                    name: "Constant Power".into(),
                    effect_id: "Constant Power".into(),
                    start_frame: 0,
                    end_frame: 12,
                    alignment: "start".into(),
                    ..Default::default()
                }],
                markers: vec![],
            }],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_tc_trans_test.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

    let reread = read_drp_file(&out_path).expect("re-read .drp");
    let seq = &reread.sequences[0];
    assert_eq!(seq.start_tc_frame, 86_400);
    assert_eq!(seq.computed_duration_frames(), 200);
    assert_eq!(seq.video_tracks[0].clips[0].start_frame, 0);
    assert_eq!(seq.video_tracks[0].transitions.len(), 1);
    assert_eq!(seq.video_tracks[0].transitions[0].name, "Cross Dissolve");
    assert_eq!(seq.video_tracks[0].transitions[0].start_frame, 88);
    assert_eq!(seq.video_tracks[0].transitions[0].end_frame, 112);
    assert_eq!(seq.audio_tracks[0].transitions.len(), 1);
    assert_eq!(seq.audio_tracks[0].transitions[0].name, "Cross Fade +3DB");
    assert_eq!(seq.audio_tracks[0].transitions[0].alignment, "start");

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn writes_distinct_transition_position_and_reads_fusion_transition_template() {
    use std::io::Read;

    let asset_id = "asset-tr".to_string();
    let make_clip = |start: i64, end: i64| Clip {
        id: format!("c-{start}-{end}"),
        name: "Shot.mov".into(),
        media_id: asset_id.clone(),
        media_path: "/tmp/Shot.mov".into(),
        media_kind: MediaKind::Video,
        start_frame: start,
        end_frame: end,
        source_in_frame: 0,
        source_out_frame: end - start,
        source_fps: Rational::new(50, 1),
        source_width: 1920,
        source_height: 1080,
        ..Default::default()
    };

    let project = Project {
        name: "TransitionPos".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: asset_id.clone(),
            name: "Shot.mov".into(),
            path: "/tmp/Shot.mov".into(),
            proxy_path: None,
            audio_stream_channels: vec![2],
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            frame_rate: Rational::new(50, 1),
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            width: 1920,
            height: 1080,
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq-tr".into(),
            name: "Timeline 1".into(),
            kind: SequenceKind::Timeline,
            frame_rate: Rational::new(50, 1),
            width: 1920,
            height: 1080,
            duration_frames: 300,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![make_clip(0, 100), make_clip(100, 200), make_clip(200, 300)],
                transitions: vec![
                    // Head of first clip: AlignmentType=1, Position=1
                    Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "Cross Dissolve".into(),
                        start_frame: 0,
                        end_frame: 25,
                        alignment: "start".into(),
                        ..Default::default()
                    },
                    // End-on-edit between clip 0 & clip 1: AlignmentType=3, Position=2
                    Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "Cross Dissolve".into(),
                        start_frame: 75,
                        end_frame: 100,
                        alignment: "end".into(),
                        ..Default::default()
                    },
                    // Start-on-edit between clip 1 & clip 2: AlignmentType=1, Position=2
                    Transition {
                        name: "Push".into(),
                        effect_id: "Push".into(),
                        start_frame: 200,
                        end_frame: 240,
                        alignment: "start".into(),
                        ..Default::default()
                    },
                    // Tail of last clip: AlignmentType=3, Position=3
                    Transition {
                        name: "Slide".into(),
                        effect_id: "Slide".into(),
                        start_frame: 260,
                        end_frame: 300,
                        alignment: "end".into(),
                        ..Default::default()
                    },
                ],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_tr_pos_{}.drp",
        std::process::id()
    ));
    write_drp_file(&project, &out, &ConversionOptions::default()).expect("write drp");

    // Verify raw <AlignmentType> and <Position> tags in SeqContainer XML
    let file = std::fs::File::open(&out).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let seq_name = (0..archive.len())
        .filter_map(|i| {
            let n = archive.by_index(i).ok()?.name().to_string();
            n.starts_with("SeqContainer/").then_some(n)
        })
        .next()
        .expect("SeqContainer entry");
    let mut seq_xml = String::new();
    archive
        .by_name(&seq_name)
        .unwrap()
        .read_to_string(&mut seq_xml)
        .unwrap();

    let doc = roxmltree::Document::parse(&seq_xml).unwrap();
    let mut rows: Vec<(String, i64, String, String)> = doc
        .descendants()
        .filter(|n| n.has_tag_name("Sm2TiTransition"))
        .map(|n| {
            let pt = n
                .children()
                .find(|c| c.has_tag_name("PrettyType"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .to_string();
            let st: i64 = n
                .children()
                .find(|c| c.has_tag_name("Start"))
                .and_then(|c| c.text())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let al = n
                .children()
                .find(|c| c.has_tag_name("AlignmentType"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .to_string();
            let po = n
                .children()
                .find(|c| c.has_tag_name("Position"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .to_string();
            (pt, st, al, po)
        })
        .collect();
    rows.sort_by_key(|r| r.1);
    assert_eq!(
        rows,
        vec![
            ("Cross Dissolve".into(), 0, "1".into(), "1".into()),
            ("Cross Dissolve".into(), 75, "3".into(), "2".into()),
            ("Push".into(), 200, "1".into(), "2".into()),
            ("Slide".into(), 260, "3".into(), "3".into()),
        ]
    );

    // Now patch the Slide transition into a Resolve 21.2 Fusion Transition ("Slide Right")
    // with real zstd-compressed FieldsBlob carrying "Templates/Edit/Transitions/Slide Right".
    let fusion_blob = "000000020000004e8128b52ffd20442102000a28222654656d706c617465732f456469742f5472616e736974696f6e732f536c69646520526967687412180000002c789c636660640001e1f9130d1808000032b50178";
    let patched_xml = seq_xml.replace(
        "<FieldsBlob/><PrettyType>Slide</PrettyType><Name>Transition</Name>",
        &format!(
            "<FieldsBlob>{fusion_blob}</FieldsBlob><PrettyType>Fusion Transition</PrettyType><Name>Slide Right</Name>"
        ),
    );
    assert_ne!(patched_xml, seq_xml);

    let patched_path = std::env::temp_dir().join(format!(
        "nle_resolve_fusion_tr_{}.drp",
        std::process::id()
    ));
    {
        let in_file = std::fs::File::open(&out).unwrap();
        let mut in_zip = zip::ZipArchive::new(in_file).unwrap();
        let out_file = std::fs::File::create(&patched_path).unwrap();
        let mut out_zip = zip::ZipWriter::new(out_file);
        for i in 0..in_zip.len() {
            let mut entry = in_zip.by_index(i).unwrap();
            let name = entry.name().to_string();
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            out_zip.start_file(&name, opts).unwrap();
            if name == seq_name {
                use std::io::Write;
                out_zip.write_all(patched_xml.as_bytes()).unwrap();
            } else {
                std::io::copy(&mut entry, &mut out_zip).unwrap();
            }
        }
        out_zip.finish().unwrap();
    }
    let _ = std::fs::remove_file(&out);

    let reread = read_drp_file(&patched_path).expect("read patched drp");
    let _ = std::fs::remove_file(&patched_path);
    let fusion_tr = reread.sequences[0].video_tracks[0]
        .transitions
        .iter()
        .find(|t| t.start_frame == 260)
        .expect("fusion transition");
    assert_eq!(fusion_tr.name, "Slide Right");
    assert_eq!(
        fusion_tr.effect_id,
        "Templates/Edit/Transitions/Slide Right"
    );
}


#[test]
fn encodes_and_reads_push_right_with_motion_blur_byte_exact() {
    use std::io::Read;

    let asset_id = "asset-push".to_string();
    let make_clip = |start: i64, end: i64| Clip {
        id: format!("c-{start}-{end}"),
        name: "Shot.mov".into(),
        media_id: asset_id.clone(),
        media_path: "/tmp/Shot.mov".into(),
        media_kind: MediaKind::Video,
        start_frame: start,
        end_frame: end,
        source_in_frame: 0,
        source_out_frame: end - start,
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        ..Default::default()
    };

    let project = Project {
        name: "PushMotionBlur".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: asset_id.clone(),
            name: "Shot.mov".into(),
            path: "/tmp/Shot.mov".into(),
            proxy_path: None,
            audio_stream_channels: vec![],
            audio_track_mappings: vec![],
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 600,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 0,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq-push".into(),
            name: "Timeline 1".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![make_clip(0, 268), make_clip(268, 500)],
                transitions: vec![Transition {
                    name: "Push Right (Motion Blur)".into(),
                    effect_id: "Push Right (Motion Blur)".into(),
                    start_frame: 260,
                    end_frame: 277, // dur = 17 (0x11)
                    alignment: "center".into(),
                    ..Default::default()
                }],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_push_mb_{}.drp",
        std::process::id()
    ));
    write_drp_file(&project, &out, &ConversionOptions::default()).expect("write drp");

    // Verify the decompressed protobuf payload matches Resolve Studio 21.2.1 byte-for-byte!
    let file = std::fs::File::open(&out).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let seq_name = (0..archive.len())
        .filter_map(|i| {
            let n = archive.by_index(i).ok()?.name().to_string();
            n.starts_with("SeqContainer/").then_some(n)
        })
        .next()
        .expect("SeqContainer");
    let mut seq_xml = String::new();
    archive
        .by_name(&seq_name)
        .unwrap()
        .read_to_string(&mut seq_xml)
        .unwrap();
    let doc = roxmltree::Document::parse(&seq_xml).unwrap();
    let tr_node = doc
        .descendants()
        .find(|n| n.has_tag_name("Sm2TiTransition"))
        .expect("Sm2TiTransition");
    let ef_hex = tr_node
        .children()
        .find(|n| n.has_tag_name("EffectFiltersBA"))
        .and_then(|n| n.text())
        .expect("EffectFiltersBA hex");
    let raw_pb = binary::decode_wrapper_hex(ef_hex).expect("decode wrapper");
    let expected_hex = "0a53086438024a0808551a040a0220014a004a004a004a100896011a0b0a0911000000000000f03f4a004a29088b015224ffffffe00000000000000c0000000000000000001100000000000c00000000000000f03f";
    assert_eq!(binary::hex_encode(&raw_pb), expected_hex);

    // Verify roundtrip back through read_drp_file preserves Push Right + Motion Blur
    let reread = read_drp_file(&out).expect("read drp");
    let _ = std::fs::remove_file(&out);
    let tr = &reread.sequences[0].video_tracks[0].transitions[0];
    assert_eq!(tr.name, "Push Right (Motion Blur)");
    assert_eq!(tr.effect_id, "Push Right (Motion Blur)");
}


#[test]
fn resolve_transition_params_and_sat_vs_luma_round_trip() {
    let mut tr_params = BTreeMap::new();
    tr_params.insert("direction".into(), "up".into());
    tr_params.insert("motion_blur".into(), "0.75".into());

    let proj = Project {
        name: "Section2ResolveRT".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "clip.mov".into(),
            path: "/tmp/clip.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 0,
            audio_sample_rate: 48000,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq1".into(),
            name: "Seq1".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            start_tc_frame: 0,
            duration_frames: 200,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![
                    Clip {
                        id: "c1".into(),
                        name: "clip.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/tmp/clip.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        lumetri_effects: vec![LumetriData {
                            display_name: "SatLum".into(),
                            hue_sat_curves: Some(HueSatCurves {
                                sat_vs_luma: vec![
                                    ColorCurvePoint { x: 0.0, y: 0.2 },
                                    ColorCurvePoint { x: 0.5, y: -0.15 },
                                    ColorCurvePoint { x: 1.0, y: 0.1 },
                                ],
                                ..Default::default()
                            }),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c2".into(),
                        name: "clip.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/tmp/clip.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 100,
                        source_out_frame: 200,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        ..Default::default()
                    },
                ],
                transitions: vec![Transition {
                    name: "Push".into(),
                    effect_id: "Push".into(),
                    start_frame: 90,
                    end_frame: 110,
                    alignment: "center".into(),
                    parameters: tr_params,
                }],
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Project::default()
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_s2_rt_{}.drp",
        std::process::id()
    ));
    write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write s2 drp");
    let reread = read_drp_file(&out).expect("read s2 drp");
    let _ = std::fs::remove_file(&out);

    let tr = &reread.sequences[0].video_tracks[0].transitions[0];
    assert_eq!(tr.parameters.get("direction").map(String::as_str), Some("up"));
    assert_eq!(tr.parameters.get("motion_blur").map(String::as_str), Some("0.7500"));

    let hsl = reread.sequences[0].video_tracks[0].clips[0]
        .lumetri_effects
        .iter()
        .find_map(|l| l.hue_sat_curves.as_ref())
        .expect("sat_vs_luma curve round-tripped");
    assert_eq!(hsl.sat_vs_luma.len(), 3);
    assert!((hsl.sat_vs_luma[0].y - 0.2).abs() < 0.02);
    assert!((hsl.sat_vs_luma[1].y - (-0.15)).abs() < 0.02);
}

