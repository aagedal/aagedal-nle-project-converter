use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn decodes_resolve21_zstd_0x81_envelope() {
    // Minimal valid zstd frame (uncompressed block) containing "Camera 3" (8 bytes):
    // magic: 28 b5 2f fd, fhd: 20 (single segment, 1B fcs), fcs: 08, block header: 01 00 00 -> raw block len 8, last=1: (8<<3)|1 = 0x41 00 00
    let mut zstd_frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x08, 0x41, 0x00, 0x00];
    zstd_frame.extend_from_slice(b"Camera 3");
    let mut envelope = Vec::new();
    envelope.extend_from_slice(&2u32.to_be_bytes());
    envelope.extend_from_slice(&((zstd_frame.len() + 1) as u32).to_be_bytes());
    envelope.push(0x81);
    envelope.extend_from_slice(&zstd_frame);

    let decoded = binary::decode_wrapper_hex(&binary::hex_encode(&envelope))
        .expect("decode 0x81 zstd envelope");
    assert_eq!(decoded, b"Camera 3");
}


#[test]
fn decodes_0x81_zstd_keyframes_ba_and_roundtrips_mode2_bezier_ease_handles() {
    use nle_core::SpeedKeyframe;

    // 1. Round-trip asymmetric Bezier ease handles through build_speed_ramp_timemap -> decode_media_timemap_full
    let curve = vec![
        SpeedKeyframe::linear(0.0, 0.0),
        SpeedKeyframe::eased(8.0, 2.0, 2.0, 1.1),
        SpeedKeyframe::eased(20.0, 8.0, 0.6, 1.2),
        SpeedKeyframe::linear(26.0, 16.0),
    ];
    let hex = timemap::build_speed_ramp_timemap(&curve).expect("build eased ramp");
    let (avg, rev, hold, decoded) =
        timemap::decode_media_timemap_full(&hex).expect("decode eased ramp");
    assert!(!rev);
    assert!(hold.is_none());
    assert!((avg - (16.0 / 26.0 * 100.0)).abs() < 1e-3);
    assert_eq!(decoded.len(), 4);
    assert!((decoded[1].ease_in_sec - 2.0).abs() < 1e-6);
    assert!((decoded[1].ease_out_sec - 1.1).abs() < 1e-6);
    assert!((decoded[2].ease_in_sec - 0.6).abs() < 1e-6);
    assert!((decoded[2].ease_out_sec - 1.2).abs() < 1e-6);

    // 2. Verify 0x81 zstd-compressed KeyframesBA (Resolve 21.2 multi-keyframe format) decodes cleanly.
    // Build a valid zstd single-block raw frame wrapping the exact 0x80 protobuf payload from above.
    let raw_map = binary::hex_decode(&hex).expect("hex");
    let mut fields = binary::decode_keyed_fields(&raw_map).expect("keyed fields");
    for (k, _, v) in &mut fields {
        if k == "KeyframesBA" {
            let pb = &v[1..];
            let mut zstd_frame = vec![0x81, 0x28, 0xB5, 0x2F, 0xFD, 0x20, pb.len() as u8];
            // Raw zstd block header: last_block=1 (bit 0), block_type=0 (raw, bits 1..2), size=pb.len()<<3
            let hdr: u32 = 1 | ((pb.len() as u32) << 3);
            zstd_frame.push((hdr & 0xFF) as u8);
            zstd_frame.push(((hdr >> 8) & 0xFF) as u8);
            zstd_frame.push(((hdr >> 16) & 0xFF) as u8);
            zstd_frame.extend_from_slice(pb);
            *v = zstd_frame;
        }
    }
    let zstd_hex = binary::hex_encode(&binary::encode_keyed_fields(&fields));
    let (avg_z, rev_z, hold_z, decoded_z) =
        timemap::decode_media_timemap_full(&zstd_hex).expect("decode 0x81 zstd timemap");
    assert!(!rev_z);
    assert!(hold_z.is_none());
    assert!((avg_z - avg).abs() < 1e-6);
    assert_eq!(decoded_z.len(), 4);
    assert!((decoded_z[1].ease_in_sec - 2.0).abs() < 1e-6);
    assert!((decoded_z[1].ease_out_sec - 1.1).abs() < 1e-6);
}


#[test]
fn roundtrips_audio_volume_keyframes_motion_opacity_anchor_and_native_fade_handles() {
    use nle_core::{PointKeyframe, ScalarKeyframe};

    let project = Project {
        name: "AudioVolumeFades".into(),
        source_format: NleFormat::FinalCutPro,
        media_assets: vec![
            MediaAsset {
                id: "m0".into(),
                name: "Shot.mov".into(),
                path: "/Media/Shot.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 300,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: Some("apcn".into()),
                audio_codec: Some("Linear PCM".into()),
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
            },
            MediaAsset {
                id: "m1".into(),
                name: "Voice.wav".into(),
                path: "/Media/Voice.wav".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 300,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: Some("Linear PCM".into()),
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
            },
        ],
        sequences: vec![Sequence {
            id: "seq-av".into(),
            name: "AudioVolSeq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 150,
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
                clips: vec![Clip {
                    id: "v1".into(),
                    name: "Shot.mov".into(),
                    media_id: "m0".into(),
                    media_path: "/Media/Shot.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 150,
                    source_in_frame: 25,
                    source_out_frame: 175,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    motion: MotionTransform {
                        position_x: -0.1,
                        position_y: 0.05,
                        scale: 100.0,
                        rotation: 0.0,
                        anchor_x: 0.05,
                        anchor_y: -0.04,
                        has_keyframes: true,
                        position_keyframes: vec![
                            PointKeyframe {
                                time_sec: 0.0,
                                x: -0.1,
                                y: 0.05,
                                interpolation: Default::default(),
                            },
                            PointKeyframe {
                                time_sec: 3.0,
                                x: 0.15,
                                y: -0.05,
                                interpolation: Default::default(),
                            },
                            PointKeyframe {
                                time_sec: 6.0,
                                x: 0.0,
                                y: 0.0,
                                interpolation: Default::default(),
                            },
                        ],
                        scale_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 100.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 6.0,
                                value: 145.0,
                                interpolation: Default::default(),
                            },
                        ],
                        rotation_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 3.0,
                                value: -8.5,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 6.0,
                                value: 12.0,
                                interpolation: Default::default(),
                            },
                        ],
                        anchor_keyframes: vec![
                            PointKeyframe {
                                time_sec: 0.0,
                                x: 0.05,
                                y: -0.04,
                                interpolation: Default::default(),
                            },
                            PointKeyframe {
                                time_sec: 6.0,
                                x: -0.02,
                                y: 0.08,
                                interpolation: Default::default(),
                            },
                        ],
                        ..Default::default()
                    },
                    opacity: 100.0,
                    opacity_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: 100.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 2.0,
                            value: 35.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 6.0,
                            value: 85.0,
                            interpolation: Default::default(),
                        },
                    ],
                    fade_in_frames: 25,
                    fade_out_frames: 30,
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "Dialogue".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 2,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "a1".into(),
                    name: "Voice.wav".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/Voice.wav".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 150,
                    source_in_frame: 10,
                    source_out_frame: 160,
                    source_fps: Rational::FPS_25,
                    audio_channel: 1,
                    volume_db: -6.5,
                    volume_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: -6.5,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 2.0,
                            value: 1.5,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 6.0,
                            value: -18.0,
                            interpolation: Default::default(),
                        },
                    ],
                    fade_in_frames: 15,
                    fade_out_frames: 25,
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_audio_vol_fades.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

    let reread = read_drp_file(&out_path).expect("re-read .drp");
    let vclip = &reread.sequences[0].video_tracks[0].clips[0];
    assert_eq!(vclip.motion.position_keyframes.len(), 3);
    assert!((vclip.motion.position_keyframes[1].time_sec - 3.0).abs() < 1e-3);
    assert!((vclip.motion.position_keyframes[1].x - 0.15).abs() < 1e-4);
    assert!((vclip.motion.position_keyframes[1].y - (-0.05)).abs() < 1e-4);
    assert_eq!(vclip.motion.scale_keyframes.len(), 2);
    assert!((vclip.motion.scale_keyframes[1].value - 145.0).abs() < 1e-3);
    assert_eq!(vclip.motion.rotation_keyframes.len(), 3);
    assert!((vclip.motion.rotation_keyframes[1].value - (-8.5)).abs() < 1e-3);
    assert!((vclip.motion.rotation_keyframes[2].value - 12.0).abs() < 1e-3);
    assert_eq!(vclip.motion.anchor_keyframes.len(), 2);
    assert!((vclip.motion.anchor_keyframes[0].x - 0.05).abs() < 1e-4);
    assert!((vclip.motion.anchor_keyframes[0].y - (-0.04)).abs() < 1e-4);
    assert!((vclip.motion.anchor_keyframes[1].y - 0.08).abs() < 1e-4);
    assert_eq!(vclip.opacity_keyframes.len(), 3);
    assert!((vclip.opacity_keyframes[1].value - 35.0).abs() < 1e-3);
    assert_eq!(vclip.fade_in_frames, 25);
    assert_eq!(vclip.fade_out_frames, 30);

    let aclip = &reread.sequences[0].audio_tracks[0].clips[0];
    assert!((aclip.volume_db - (-6.5)).abs() < 1e-4);
    assert_eq!(aclip.volume_keyframes.len(), 3);
    assert!((aclip.volume_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((aclip.volume_keyframes[1].value - 1.5).abs() < 1e-4);
    assert!((aclip.volume_keyframes[2].value - (-18.0)).abs() < 1e-4);
    assert_eq!(aclip.fade_in_frames, 15);
    assert_eq!(aclip.fade_out_frames, 25);

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn roundtrips_media_rotation_radiometry_transposed_geometry_and_circle_aspect() {
    let mut wide_grade = nle_core::LumetriData {
        exposure: Some(0.5),
        ..Default::default()
    };
    wide_grade.masks.push(nle_core::MaskLayer {
        name: "WideOval".into(),
        enabled: true,
        geometry: nle_core::MaskGeometry::Ellipse {
            center_x: 0.5,
            center_y: 0.5,
            // 384px wide x 216px tall on 1920x1080 -> rx_px/ry_px = 1.778 (wider than tall)
            radius_x: 0.20,
            radius_y: 0.20,
            rotation_deg: 0.0,
        },
        feather: 0.02,
        expansion: 0.0,
        opacity: 1.0,
        inverted: false,
        blend_mode: nle_core::MaskBlendMode::Add,
        keyframes: Vec::new(),
    });

    let proj = Project {
        name: "ResolveRotationTest".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            MediaAsset {
                id: "m180".into(),
                name: "FaceTrack_Sample.MOV".into(),
                path: "/Media/FaceTrack_Sample.MOV".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_60,
                duration_frames: 300,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                color_space: Some("BT.2100 HLG,10-bit,Display-Referred".into()),
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::None,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: Some(180),
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            MediaAsset {
                id: "m90".into(),
                name: "IMG_0151.MOV".into(),
                path: "/Media/IMG_0151.MOV".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 2160,
                height: 3840,
                frame_rate: Rational::FPS_60,
                duration_frames: 150,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                color_space: Some("BT.2100 HLG,10-bit,Display-Referred".into()),
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::None,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: Some(90),
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "RotSeq".into(),
            kind: SequenceKind::Timeline,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_60,
            duration_frames: 200,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 0,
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
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "m180".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_60,
                        source_width: 3840,
                        source_height: 2160,
                        lumetri_effects: vec![wide_grade],
                        ..Default::default()
                    },
                    Clip {
                        id: "c2".into(),
                        name: "IMG_0151.MOV".into(),
                        media_id: "m90".into(),
                        media_path: "/Media/IMG_0151.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_60,
                        source_width: 2160,
                        source_height: 3840,
                        motion: MotionTransform {
                            scale: 56.25, // Premiere fit of 2160x3840 into 3840x2160 -> Resolve Zoom 1.0
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                ],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("nle_test_resolve_rotation_aspect.drp");
    write_drp_file(&proj, &out_path, &ConversionOptions::default()).expect("write drp");

    // Verify IsResolutionTransposed is written in Geometry for 90° clip and Radiometry f19/f27
    {
        let file = std::fs::File::open(&out_path).expect("open drp");
        let mut archive = zip::ZipArchive::new(file).expect("zip");
        let mut mp_xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("MediaPool/Master/MpFolder.xml").unwrap(),
            &mut mp_xml,
        )
        .unwrap();
        // UTF-16BE hex for "IsResolutionTransposed"
        assert!(
            mp_xml.contains("00490073005200650073006f006c007500740069006f006e005400720061006e00730070006f007300650064"),
            "90° rotated clip must set IsResolutionTransposed in BtVideoInfo/Geometry"
        );
        // f19=180 (9801b401) & f19=360 (9801e802)
        assert!(mp_xml.contains("9801b401d801b401"));
        assert!(mp_xml.contains("9801e802d801e802"));
    }

    let back = read_drp_file(&out_path).expect("read back drp");
    let _ = std::fs::remove_file(&out_path);

    let a180 = back
        .media_assets
        .iter()
        .find(|a| a.name == "FaceTrack_Sample.MOV")
        .expect("180 asset");
    assert_eq!(a180.rotation_deg, Some(180));
    assert_eq!((a180.width, a180.height), (3840, 2160));

    let a90 = back
        .media_assets
        .iter()
        .find(|a| a.name == "IMG_0151.MOV")
        .expect("90 asset");
    assert_eq!(a90.rotation_deg, Some(90));
    assert_eq!((a90.width, a90.height), (2160, 3840));

    // 2160x3840 at Premiere 56.25% -> Resolve Zoom 1.0 -> back to 56.25%!
    let c2_back = &back.sequences[0].video_tracks[0].clips[1];
    assert!(
        (c2_back.motion.scale - 56.25).abs() < 1e-2,
        "expected 56.25%, got {}",
        c2_back.motion.scale
    );

    // Wide oval round-trip preserves rx/ry orientation!
    let c1_back = &back.sequences[0].video_tracks[0].clips[0];
    match c1_back.lumetri_effects[0].masks[0].geometry {
        nle_core::MaskGeometry::Ellipse {
            radius_x, radius_y, ..
        } => {
            assert!((radius_x - 0.20).abs() < 1e-3, "rx={radius_x}");
            assert!((radius_y - 0.20).abs() < 1e-3, "ry={radius_y}");
        }
        ref other => panic!("expected Ellipse, got {other:?}"),
    }
}


#[test]
fn resolve_guards_nan_blur_control_char_bins_and_zoomy_only() {
    let project = Project {
        name: "EdgeGuards".into(),
        bins: vec![
            ProjectBin {
                id: "b1".into(),
                name: "Bin\x01One".into(),
                parent_id: Some("b2".into()),
                media_paths: vec!["/Media/Clip.mov".into()],
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            ProjectBin {
                id: "b2".into(),
                name: "Bin\x07Two".into(),
                parent_id: Some("b1".into()),
                media_paths: Vec::new(),
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Clip.mov".into(),
            path: "/Media/Clip.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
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
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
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
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "Clip.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/Clip.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    motion: MotionTransform {
                        scale: 100.0,
                        scale_y: Some(150.0),
                        ..Default::default()
                    },
                    effects: vec![EffectInstance {
                        id: "fx-blur".into(),
                        match_name: "com.blackmagicdesign.resolvefx.gaussianblur".into(),
                        display_name: "Gaussian Blur".into(),
                        category: EffectCategory::Blur,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![EffectParameter {
                            id: "1".into(),
                            name: "Blurriness".into(),
                            value: "NaN".into(),
                            is_animated: false,
                        }],
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_resolve_zoomy_nan_bins.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write drp");

    // Verify no control characters in zip entry names and ZoomY-only roundtrip works
    {
        let file = std::fs::File::open(&out_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        for i in 0..archive.len() {
            let entry = archive.by_index(i).unwrap();
            assert!(
                !entry.name().chars().any(|c| c.is_control()),
                "zip entry name '{}' must not contain control chars",
                entry.name()
            );
        }
    }

    let back = read_drp_file(&out_path).expect("read back drp");
    let _ = std::fs::remove_file(&out_path);
    let c = &back.sequences[0].video_tracks[0].clips[0];
    assert!((c.motion.scale - 100.0).abs() < 1e-2);
    assert!(
        c.motion.scale_y.is_some_and(|sy| (sy - 150.0).abs() < 1e-2),
        "expected scale_y ~150%, got {:?}",
        c.motion.scale_y
    );
}


#[test]
fn resolve_crop_softness_pitch_yaw_and_audio_fade_curves_round_trip() {
    let proj = Project {
        name: "Section4ResolveRT".into(),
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
            audio_channels: 2,
            audio_sample_rate: 48000,
            audio_stream_channels: vec![2],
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
                clips: vec![Clip {
                    id: "vc1".into(),
                    name: "clip.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/tmp/clip.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 200,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    motion: MotionTransform {
                        crop_top: 10.0,
                        crop_softness: -14.5,
                        pitch: 0.126,
                        yaw: -0.057,
                        ..Default::default()
                    },
                    ..Default::default()
                }],
                ..Default::default()
            }],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
                audio_channels: 2,
                clips: vec![Clip {
                    id: "ac1".into(),
                    name: "clip.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/tmp/clip.mov".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 200,
                    source_fps: Rational::FPS_25,
                    fade_in_frames: 25,
                    fade_out_frames: 30,
                    fade_in_curve: Some([50.4, -120.0]),
                    fade_out_curve: Some([58.5, -37.0]),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Project::default()
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_s4_rt_{}.drp",
        std::process::id()
    ));
    write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write s4 drp");
    let reread = read_drp_file(&out).expect("read s4 drp");
    let _ = std::fs::remove_file(&out);

    let vc = &reread.sequences[0].video_tracks[0].clips[0];
    assert!((vc.motion.crop_softness - (-14.5)).abs() < 1e-4);
    assert!((vc.motion.pitch - 0.126).abs() < 1e-4);
    assert!((vc.motion.yaw - (-0.057)).abs() < 1e-4);

    let ac = &reread.sequences[0].audio_tracks[0].clips[0];
    let fi = ac.fade_in_curve.expect("fade_in_curve round-tripped");
    let fo = ac.fade_out_curve.expect("fade_out_curve round-tripped");
    assert!((fi[0] - 50.4).abs() < 1e-4 && (fi[1] - (-120.0)).abs() < 1e-4);
    assert!((fo[0] - 58.5).abs() < 1e-4 && (fo[1] - (-37.0)).abs() < 1e-4);
}

