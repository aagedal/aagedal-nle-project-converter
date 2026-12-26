use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn timemap_encodes_and_decodes_forward_reverse_and_freeze() {
    let id_hex = timemap::build_media_timemap(250, 25.0, 100.0, false);
    assert_eq!(timemap::decode_media_timemap(&id_hex), Some((100.0, false)));

    let slow_hex = timemap::build_media_timemap(250, 25.0, 50.0, false);
    let (spd, rev) = timemap::decode_media_timemap(&slow_hex).expect("decode 50%");
    assert!((spd - 50.0).abs() < 1e-4);
    assert!(!rev);

    let fast_hex = timemap::build_media_timemap(250, 25.0, 200.0, true);
    let (spd, rev) = timemap::decode_media_timemap(&fast_hex).expect("decode 200%");
    assert!((spd - 200.0).abs() < 1e-4);
    assert!(!rev);

    let rev_hex = timemap::build_media_timemap(250, 25.0, -100.0, false);
    let (spd, rev) = timemap::decode_media_timemap(&rev_hex).expect("decode -100%");
    assert!((spd - (-100.0)).abs() < 1e-4);
    assert!(rev);

    let freeze_hex = timemap::build_media_timemap(250, 25.0, 0.0, false);
    let (spd, rev) = timemap::decode_media_timemap(&freeze_hex).expect("decode 0%");
    assert!(spd.abs() < 1e-6);
    assert!(!rev);
}


#[test]
fn roundtrips_nested_multicam_linked_clips_opacity_and_reverse() {
    let project = Project {
        name: "Nested & Multicam RT".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "CamA.mov".into(),
            path: "/Media/CamA.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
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
        sequences: vec![
            Sequence {
                id: "mc-src".into(),
                name: "MC_3Cam".into(),
                kind: SequenceKind::MulticamClip,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Video,
                    name: "Camera 1".into(),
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
                        id: "ang1".into(),
                        name: "CamA.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/CamA.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 250,
                        source_in_frame: 0,
                        source_out_frame: 250,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 100.0,
                        reversed: false,
                        speed_keyframes: vec![],
                        retime_interpolation: RetimeInterpolation::Default,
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
                    transitions: vec![],
                    markers: vec![],
                }],
                audio_tracks: vec![],
                subtitle_tracks: vec![],
            audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            },
            Sequence {
                id: "main-edit".into(),
                name: "Main_Edit".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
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
                    clips: vec![
                        Clip {
                            id: "v-mc".into(),
                            name: "MC_3Cam".into(),
                            media_id: "mc-src".into(),
                            media_path: String::new(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::MulticamClip,
                            active_angle: Some("Camera 2".into()),
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            speed_percent: 100.0,
                            reversed: false,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
                            enabled: true,
                            audio_channel: 1,
                            link_group_id: Some("link-0".into()),
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 85.0,
                            blend_mode: BlendMode::Normal,
                            lumetri_effects: vec![],
                            effects: vec![],
                            markers: vec![],
                            ..Default::default()
                        },
                        Clip {
                            id: "v-rev".into(),
                            name: "CamA.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/CamA.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 100,
                            end_frame: 200,
                            source_in_frame: 50,
                            source_out_frame: 150,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            speed_percent: -100.0,
                            reversed: true,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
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
                        },
                    ],
                    transitions: vec![],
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
                    audio_channels: 0,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "a-mc".into(),
                        name: "MC_3Cam".into(),
                        media_id: "mc-src".into(),
                        media_path: String::new(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::MulticamClip,
                        active_angle: Some("Camera 2".into()),
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 0,
                        source_height: 0,
                        speed_percent: 100.0,
                        reversed: false,
                        speed_keyframes: vec![],
                        retime_interpolation: RetimeInterpolation::Default,
                        enabled: true,
                        audio_channel: 1,
                        link_group_id: Some("link-0".into()),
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
                    transitions: vec![],
                    markers: vec![],
                }],
                subtitle_tracks: vec![],
            audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            },
        ],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_mc_nested_rt.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

    let reread = read_drp_file(&out_path).expect("reread .drp");
    // No ghost media created for MC_3Cam
    assert_eq!(reread.media_assets.len(), 1);
    assert_eq!(reread.media_assets[0].path, "/Media/CamA.mov");

    let mc_seq = reread
        .sequences
        .iter()
        .find(|s| s.name == "MC_3Cam")
        .expect("multicam sequence");
    assert_eq!(mc_seq.kind, SequenceKind::MulticamClip);

    let main = reread
        .sequences
        .iter()
        .find(|s| s.name == "Main_Edit")
        .expect("main edit");
    let v_mc = &main.video_tracks[0].clips[0];
    let a_mc = &main.audio_tracks[0].clips[0];
    assert_eq!(v_mc.source_kind, ClipSourceKind::MulticamClip);
    assert_eq!(v_mc.active_angle.as_deref(), Some("Camera 2"));
    assert!((v_mc.opacity - 85.0).abs() < 1e-4);
    assert!(v_mc.link_group_id.is_some());
    assert_eq!(v_mc.link_group_id, a_mc.link_group_id);

    let v_rev = &main.video_tracks[0].clips[1];
    assert!(v_rev.reversed);
    assert!((v_rev.speed_percent - (-100.0)).abs() < 1e-4);
    // Canonical source-media range must round-trip cleanly (not remain Resolve's 350 record-in).
    assert_eq!(v_rev.source_in_frame, 50);
    assert_eq!(v_rev.source_out_frame, 150);

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn roundtrips_retimed_and_reversed_source_ranges_across_multiple_hops() {
    let project = Project {
        name: "Retimed Reversed Roundtrip".into(),
        source_format: NleFormat::DaVinciResolve,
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
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            pixel_aspect_ratio: Some(1.0),
            alpha_mode: AlphaMode::default(),
            data_levels: DataLevels::default(),
            rotation_deg: Some(0),
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![
            Sequence {
                id: "nested-1".into(),
                name: "Inner_Nest".into(),
                kind: SequenceKind::CompoundClip,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 300,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    name: "V1".into(),
                    kind: TrackKind::Video,
                    index: 1,
                    enabled: true,
                    audio_channels: 0,
                    muted: false,
                    locked: false,
                    solo: false,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "nc1".into(),
                        name: "Clip.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Clip.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 300,
                        source_in_frame: 0,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_25,
                        speed_percent: 100.0,
                        enabled: true,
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
            },
            Sequence {
                id: "main-1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 300,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    name: "V1".into(),
                    kind: TrackKind::Video,
                    index: 1,
                    enabled: true,
                    audio_channels: 0,
                    muted: false,
                    locked: false,
                    solo: false,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![
                        // 200% speed: 50 timeline frames consuming source 100..200
                        Clip {
                            id: "c-fast".into(),
                            name: "Fast200".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Clip.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 100,
                            source_out_frame: 200,
                            source_fps: Rational::FPS_25,
                            speed_percent: 200.0,
                            reversed: false,
                            enabled: true,
                            ..Default::default()
                        },
                        // -200% reversed: 50 timeline frames consuming source 100..200 of 500f asset
                        Clip {
                            id: "c-rev-fast".into(),
                            name: "RevFast200".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Clip.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 50,
                            end_frame: 100,
                            source_in_frame: 100,
                            source_out_frame: 200,
                            source_fps: Rational::FPS_25,
                            speed_percent: -200.0,
                            reversed: true,
                            enabled: true,
                            ..Default::default()
                        },
                        // Reversed compound clip: 100 timeline frames consuming 40..140 of 300f nest
                        Clip {
                            id: "c-rev-nest".into(),
                            name: "RevNest".into(),
                            media_id: "nested-1".into(),
                            media_path: String::new(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::CompoundClip,
                            start_frame: 100,
                            end_frame: 200,
                            source_in_frame: 40,
                            source_out_frame: 140,
                            source_fps: Rational::FPS_25,
                            speed_percent: -100.0,
                            reversed: true,
                            enabled: true,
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
            },
        ],
        ..Default::default()
    };

    let hop1 = std::env::temp_dir().join(format!(
        "aagedal_resolve_retime_hop1_{}.drp",
        uuid::Uuid::new_v4()
    ));
    let hop2 = std::env::temp_dir().join(format!(
        "aagedal_resolve_retime_hop2_{}.drp",
        uuid::Uuid::new_v4()
    ));
    write_drp_file(&project, &hop1, &ConversionOptions::default()).expect("write hop1");
    let r1 = read_drp_file(&hop1).expect("read hop1");
    write_drp_file(&r1, &hop2, &ConversionOptions::default()).expect("write hop2");
    let r2 = read_drp_file(&hop2).expect("read hop2");

    for reread in [&r1, &r2] {
        let main = reread
            .sequences
            .iter()
            .find(|s| s.name == "Main")
            .expect("Main sequence");
        let clips = &main.video_tracks[0].clips;
        assert_eq!(clips[0].source_in_frame, 100);
        assert_eq!(clips[0].source_out_frame, 200);
        assert!((clips[0].speed_percent - 200.0).abs() < 1e-3);

        assert!(clips[1].reversed);
        assert_eq!(clips[1].source_in_frame, 100);
        assert_eq!(clips[1].source_out_frame, 200);
        assert!((clips[1].speed_percent - (-200.0)).abs() < 1e-3);

        assert!(clips[2].reversed);
        assert_eq!(clips[2].source_kind, ClipSourceKind::CompoundClip);
        assert_eq!(clips[2].source_in_frame, 40);
        assert_eq!(clips[2].source_out_frame, 140);
    }

    let _ = std::fs::remove_file(&hop1);
    let _ = std::fs::remove_file(&hop2);
}


#[test]
fn roundtrips_flip_audio_pan_keyframes_pitch_and_speed_ramp() {
    use nle_core::{ScalarKeyframe, SpeedKeyframe};

    let project = Project {
        name: "FlipPanPitchRamp".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Action.mov".into(),
            path: "/Media/Action.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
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
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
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
                clips: vec![
                    Clip {
                        id: "v1".into(),
                        name: "FlipH.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        motion: MotionTransform {
                            flip_h: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    Clip {
                        id: "v2".into(),
                        name: "FlipVAndRamp.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 50,
                        end_frame: 150,
                        source_in_frame: 50,
                        source_out_frame: 175,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 125.0,
                        speed_keyframes: vec![
                            SpeedKeyframe::linear(0.0, 2.0),
                            SpeedKeyframe::linear(2.0, 3.0),
                            SpeedKeyframe::linear(4.0, 7.0),
                        ],
                        motion: MotionTransform {
                            flip_v: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                ],
                transitions: vec![],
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
                audio_channels: 2,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![
                    Clip {
                        id: "a1".into(),
                        name: "StaticPanPitch.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        volume_db: -6.5,
                        pan: -35.0,
                        pitch_semitones: 2.0,
                        ..Default::default()
                    },
                    Clip {
                        id: "a2".into(),
                        name: "KeyframedPanPitch.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 50,
                        end_frame: 150,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        pan: -80.0,
                        pan_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: -80.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 80.0,
                                interpolation: Default::default(),
                            },
                        ],
                        pitch_semitones: -3.5,
                        ..Default::default()
                    },
                ],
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

    let out_path = std::env::temp_dir().join("aagedal_nle_resolve_flip_pan_pitch.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

    let reread = read_drp_file(&out_path).expect("re-read .drp");
    let seq = &reread.sequences[0];

    let v1 = &seq.video_tracks[0].clips[0];
    assert!(v1.motion.flip_h);
    assert!(!v1.motion.flip_v);

    let v2 = &seq.video_tracks[0].clips[1];
    assert!(!v2.motion.flip_h);
    assert!(v2.motion.flip_v);
    assert_eq!(v2.source_in_frame, 50);
    assert_eq!(v2.speed_keyframes.len(), 3);
    assert!((v2.speed_keyframes[0].source_sec - 2.0).abs() < 1e-4);
    assert!((v2.speed_keyframes[1].source_sec - 3.0).abs() < 1e-4);
    assert!((v2.speed_keyframes[2].source_sec - 7.0).abs() < 1e-4);

    let a1 = &seq.audio_tracks[0].clips[0];
    assert!((a1.volume_db - (-6.5)).abs() < 1e-3);
    assert!((a1.pan - (-35.0)).abs() < 1e-3);
    assert!(a1.pan_keyframes.is_empty());
    assert!((a1.pitch_semitones - 2.0).abs() < 1e-3);

    let a2 = &seq.audio_tracks[0].clips[1];
    assert!((a2.pan - (-80.0)).abs() < 1e-3);
    assert_eq!(a2.pan_keyframes.len(), 3);
    assert!((a2.pan_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((a2.pan_keyframes[1].value - 0.0).abs() < 1e-3);
    assert!((a2.pan_keyframes[2].value - 80.0).abs() < 1e-3);
    assert!((a2.pitch_semitones - (-3.5)).abs() < 1e-3);

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn consolidates_premiere_multicam_audio_angles_and_avoids_4k_nested_double_scale() {
    let mut mc_audio_tracks = Vec::new();
    for ch in 1..=8u32 {
        mc_audio_tracks.push(Track {
            index: ch as usize,
            kind: TrackKind::Audio,
            name: format!("A{ch}"),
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
            clips: vec![Clip {
                id: format!("mc-a{ch}"),
                name: "Cam1.MXF".into(),
                media_id: "m-cam1".into(),
                media_path: "/Media/Cam1.MXF".into(),
                media_kind: MediaKind::Audio,
                start_frame: 0,
                end_frame: 500,
                source_in_frame: 0,
                source_out_frame: 500,
                source_fps: Rational::FPS_50,
                audio_channel: ch,
                link_group_id: Some("lg-cam1".into()),
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        });
    }
    // Muted Cam 2 stereo audio on A9
    mc_audio_tracks.push(Track {
        index: 9,
        kind: TrackKind::Audio,
        name: "A9".into(),
        enabled: false,
        locked: false,
        muted: true,
        solo: false,
        audio_channels: 2,
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        clips: vec![Clip {
            id: "mc-a9".into(),
            name: "Cam2.MP4".into(),
            media_id: "m-cam2".into(),
            media_path: "/Media/Cam2.MP4".into(),
            media_kind: MediaKind::Audio,
            start_frame: 0,
            end_frame: 300,
            source_in_frame: 0,
            source_out_frame: 300,
            source_fps: Rational::FPS_50,
            audio_channel: 1,
            link_group_id: Some("lg-cam2".into()),
            ..Default::default()
        }],
        transitions: Vec::new(),
        markers: Vec::new(),
    });

    let mc_seq = Sequence {
        id: "seq-mc".into(),
        name: "TwoCam_MC".into(),
        kind: SequenceKind::MulticamClip,
        width: 3840,
        height: 2160,
        frame_rate: Rational::FPS_50,
        duration_frames: 500,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![
            Track {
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
                    id: "mc-v1".into(),
                    name: "Cam1.MXF".into(),
                    media_id: "m-cam1".into(),
                    media_path: "/Media/Cam1.MXF".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 500,
                    source_in_frame: 0,
                    source_out_frame: 500,
                    source_fps: Rational::FPS_50,
                    source_width: 3840,
                    source_height: 2160,
                    link_group_id: Some("lg-cam1".into()),
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            },
            Track {
                index: 2,
                kind: TrackKind::Video,
                name: "V2".into(),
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
                    id: "mc-v2".into(),
                    name: "Cam2.MP4".into(),
                    media_id: "m-cam2".into(),
                    media_path: "/Media/Cam2.MP4".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 300,
                    source_in_frame: 0,
                    source_out_frame: 300,
                    source_fps: Rational::FPS_50,
                    source_width: 3840,
                    source_height: 2160,
                    link_group_id: Some("lg-cam2".into()),
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            },
        ],
        audio_tracks: mc_audio_tracks,
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut mc_v_cut = Clip {
        id: "cut-v1".into(),
        name: "TwoCam_MC".into(),
        media_id: "seq-mc".into(),
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::MulticamClip,
        active_angle: Some("Camera 2".into()),
        start_frame: 0,
        end_frame: 200,
        source_in_frame: 0,
        source_out_frame: 200,
        source_fps: Rational::FPS_50,
        source_width: 3840,
        source_height: 2160,
        link_group_id: Some("lg-edit".into()),
        ..Default::default()
    };
    // Premiere 4K-fitted-to-1080p scale = 50%
    mc_v_cut.motion.scale = 50.0;

    let mc_a1 = Clip {
        id: "cut-a1".into(),
        name: "TwoCam_MC".into(),
        media_id: "seq-mc".into(),
        media_kind: MediaKind::Audio,
        source_kind: ClipSourceKind::MulticamClip,
        active_angle: None,
        start_frame: 0,
        end_frame: 200,
        source_in_frame: 0,
        source_out_frame: 200,
        source_fps: Rational::FPS_50,
        audio_channel: 1,
        link_group_id: Some("lg-edit".into()),
        ..Default::default()
    };
    let mc_a5 = Clip {
        id: "cut-a5".into(),
        audio_channel: 5,
        ..mc_a1.clone()
    };

    let main_seq = Sequence {
        id: "seq-main".into(),
        name: "Main_1080p".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_50,
        duration_frames: 200,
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
            clips: vec![mc_v_cut],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        audio_tracks: vec![
            Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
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
                clips: vec![mc_a1],
                transitions: Vec::new(),
                markers: Vec::new(),
            },
            Track {
                index: 2,
                kind: TrackKind::Audio,
                name: "A5".into(),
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
                clips: vec![mc_a5],
                transitions: Vec::new(),
                markers: Vec::new(),
            },
        ],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let proj = Project {
        name: "MC_Adaptive_Test".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            MediaAsset {
                id: "m-cam1".into(),
                name: "Cam1.MXF".into(),
                path: "/Media/Cam1.MXF".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_50,
                duration_frames: 500,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 8,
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
            },
            MediaAsset {
                id: "m-cam2".into(),
                name: "Cam2.MP4".into(),
                path: "/Media/Cam2.MP4".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_50,
                duration_frames: 300,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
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
            },
        ],
        sequences: vec![mc_seq, main_seq],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_mc_adaptive_4k_rt.drp");
    write_drp_file(&proj, &out_path, &ConversionOptions::default()).expect("write .drp");
    let back = read_drp_file(&out_path).expect("read .drp");
    let _ = std::fs::remove_file(&out_path);

    let mc_back = back
        .sequences
        .iter()
        .find(|s| s.name == "TwoCam_MC")
        .expect("multicam seq");
    assert_eq!(mc_back.audio_tracks.len(), 2);
    assert_eq!(mc_back.audio_tracks[0].audio_channels, 8);
    assert!(!mc_back.audio_tracks[0].muted);
    assert_eq!(mc_back.audio_tracks[1].audio_channels, 2);
    assert!(mc_back.audio_tracks[1].muted);

    let main_back = back
        .sequences
        .iter()
        .find(|s| s.name == "Main_1080p")
        .expect("main seq");
    let v_back = &main_back.video_tracks[0].clips[0];
    assert_eq!(v_back.active_angle.as_deref(), Some("Camera 2"));
    assert_eq!(v_back.source_width, 3840);
    // 4K fitted into 1080p round-trips cleanly back to Premiere pixel-native 50% (not 25%!)
    assert!((v_back.motion.scale - 50.0).abs() < 1e-3);

    // Parent multicam audio picks unmuted Camera 1 and preserves channels 1 and 5
    assert_eq!(
        main_back.audio_tracks[0].clips[0].active_angle.as_deref(),
        Some("Camera 1")
    );
    assert_eq!(main_back.audio_tracks[0].clips[0].audio_channel, 1);
    assert_eq!(
        main_back.audio_tracks[1].clips[0].active_angle.as_deref(),
        Some("Camera 1")
    );
    assert_eq!(main_back.audio_tracks[1].clips[0].audio_channel, 5);
}

