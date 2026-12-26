use crate::*;

#[test]
fn writes_and_rereads_native_prproj_with_multicam_nested_markers_transitions_and_fx() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let project = Project {
        name: "Resolve To Premiere RT".into(),
        source_format: NleFormat::DaVinciResolve,
        source_path: None,
        color_config: ColorConfig::default(),
        scale_to_frame_size: true,
        bins: vec![
            ProjectBin {
                id: "bin-media".into(),
                name: "01_Media".into(),
                parent_id: None,
                media_paths: vec!["/Media/ÖgonKrålærepø.mov".into()],
                sequence_ids: vec![],
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::from([(
                    "External.Folder.Id".into(),
                    "folder-01".into(),
                )]),
            },
            ProjectBin {
                id: "bin-seqs".into(),
                name: "02_Sequences".into(),
                parent_id: None,
                media_paths: vec![],
                sequence_ids: vec!["seq-main".into(), "seq-mc".into()],
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "ÖgonKrålærepø.mov".into(),
            path: "/Media/ÖgonKrålærepø.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            source_tc_frame: 90_000,
            source_tc_string: "01:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Straight,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: Some(1.3333),
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::from([
                ("Description".into(), "Field interview".into()),
                ("Comments".into(), "Keep audio".into()),
                ("Scene".into(), "4B".into()),
                ("Tape Name".into(), "CARD_A01".into()),
            ]),
            custom_metadata: BTreeMap::from([
                (
                    "External.Item.Id".into(),
                    "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
                ),
                (
                    "External.Artifact".into(),
                    r#"{"type":"Segment","id":"seg-1"}"#.into(),
                ),
            ]),
        }],
        sequences: vec![
            Sequence {
                id: "seq-mc".into(),
                name: "MC_3Cam".into(),
                kind: SequenceKind::MulticamClip,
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
                        name: "ÖgonKrålærepø.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/ÖgonKrålærepø.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 200,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 3840,
                        source_height: 2160,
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
                id: "seq-main".into(),
                name: "Main_Timeline".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                start_tc_frame: 90_000, // 01:00:00:00 @ 25fps
                mark_in: Some(10),
                mark_out: Some(200),
                video_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Video,
                    name: "Main V1".into(),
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
                            id: "c-v1".into(),
                            name: "ÖgonKrålærepø.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/ÖgonKrålærepø.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 25,
                            source_out_frame: 75,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 3840,
                            source_height: 2160,
                            speed_percent: 50.0,
                            reversed: false,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::OpticalFlow,
                            enabled: true,
                            audio_channel: 1,
                            link_group_id: Some("grp-1".into()),
                            label_name: Some("BE.Prefs.LabelColors.8".into()),
                            label_preset_index: Some(8),
                            motion: MotionTransform {
                                scale: 125.0,
                                position_x: 0.1,
                                position_y: -0.05,
                                rotation: 4.5,
                                crop_left: 5.0,
                                ..Default::default()
                            },
                            opacity: 80.0,
                            blend_mode: BlendMode::Screen,
                            lumetri_effects: vec![LumetriData {
                                order: 0,
                                display_name: "Lumetri Color".into(),
                                exposure: Some(0.5),
                                contrast: Some(15.0),
                                saturation: Some(110.0),
                                ..Default::default()
                            }],
                            effects: vec![],
                            markers: vec![],
                            ..Default::default()
                        },
                        Clip {
                            id: "c-mc".into(),
                            name: "MC_3Cam".into(),
                            media_id: "seq-mc".into(),
                            media_path: String::new(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::MulticamClip,
                            active_angle: Some("Camera 3".into()),
                            start_frame: 100,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 100,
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
                    transitions: vec![Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "Cross Dissolve".into(),
                        start_frame: 90,
                        end_frame: 110,
                        alignment: "center".into(),
                        ..Default::default()
                    }],
                    markers: vec![],
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "Dialogue".into(),
                    enabled: true,
                    locked: true,
                    muted: false,
                    solo: false,
                    audio_channels: 1,
                    output_bus_id: Some("bus-1".into()),
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "c-a1".into(),
                        name: "ÖgonKrålærepø.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/ÖgonKrålærepø.mov".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 75,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 0,
                        source_height: 0,
                        speed_percent: 50.0,
                        reversed: false,
                        speed_keyframes: vec![],
                        retime_interpolation: RetimeInterpolation::Default,
                        enabled: true,
                        audio_channel: 1,
                        link_group_id: Some("grp-1".into()),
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
                        name: "Cross Fade +3DB".into(),
                        effect_id: "Cross Fade +3DB".into(),
                        start_frame: 0,
                        end_frame: 12,
                        alignment: "start".into(),
                        ..Default::default()
                    }],
                    markers: vec![],
                }],
                subtitle_tracks: vec![],
                audio_buses: vec![
                    AudioBus {
                        id: "bus-0".into(),
                        name: "MAIN MIX".into(),
                        channels: 2,
                        is_main: true,
                        parent_bus_id: None,
                    },
                    AudioBus {
                        id: "bus-1".into(),
                        name: "DIALOGUE".into(),
                        channels: 2,
                        is_main: false,
                        parent_bus_id: Some("bus-0".into()),
                    },
                ],
                markers: vec![Marker {
                    frame: 50,
                    duration_frames: 25,
                    name: "Review Cut".into(),
                    comment: "Check dissolve & multicam".into(),
                    color: "Purple".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            },
        ],
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::from([
            ("External.Item.Id".into(), "External Item ID".into()),
            ("External.Artifact".into(), "External Artifact".into()),
            ("External.Folder.Id".into(), "External Folder ID".into()),
        ]),
        custom_metadata_types: BTreeMap::new(),
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_prproj_writer_rt.prproj");
    let opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        ..Default::default()
    };
    let report = write_prproj_file(&project, &out_path, &opts).expect("write .prproj");
    assert_eq!(report.sequences_converted, 2);
    assert_eq!(report.video_clips_converted, 3);
    assert_eq!(report.audio_clips_converted, 1);
    assert_eq!(report.bins_created, 2);
    assert_eq!(report.markers_written, 1);
    assert_eq!(report.grades_attached, 1);

    let reread = read_prproj_file(&out_path).expect("reread generated .prproj");
    assert_eq!(reread.bins.len(), 2);
    assert_eq!(
        reread
            .bins
            .iter()
            .find(|b| b.name == "01_Media")
            .and_then(|b| b.custom_metadata.get("External.Folder.Id"))
            .map(String::as_str),
        Some("folder-01")
    );
    assert_eq!(reread.sequences.len(), 2);
    assert_eq!(reread.media_assets.len(), 1);
    assert_eq!(reread.media_assets[0].path, "/Media/ÖgonKrålærepø.mov");
    assert_eq!(
        reread.media_assets[0]
            .metadata
            .get("Description")
            .map(String::as_str),
        Some("Field interview")
    );
    assert_eq!(
        reread.media_assets[0]
            .metadata
            .get("Tape Name")
            .map(String::as_str),
        Some("CARD_A01")
    );
    assert_eq!(
        reread.media_assets[0]
            .custom_metadata
            .get("External.Item.Id")
            .map(String::as_str),
        Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
    );
    assert_eq!(
        reread.media_assets[0]
            .custom_metadata
            .get("External.Artifact")
            .map(String::as_str),
        Some(r#"{"type":"Segment","id":"seg-1"}"#)
    );
    assert_eq!(
        reread
            .custom_metadata_schema
            .get("External.Item.Id")
            .map(String::as_str),
        Some("External Item ID")
    );

    let mc_seq = reread
        .sequences
        .iter()
        .find(|s| s.name == "MC_3Cam")
        .unwrap();
    assert_eq!(mc_seq.kind, SequenceKind::MulticamClip);

    let main = reread
        .sequences
        .iter()
        .find(|s| s.name == "Main_Timeline")
        .unwrap();
    assert_eq!(main.start_tc_frame, 90_000);
    assert_eq!(main.mark_in, Some(10));
    assert_eq!(main.mark_out, Some(200));
    assert_eq!(main.audio_buses.len(), 2);
    assert_eq!(main.audio_buses[0].name, "MAIN MIX");
    assert_eq!(main.audio_buses[1].name, "DIALOGUE");
    assert_eq!(main.audio_tracks[0].audio_channels, 1);
    assert_eq!(
        main.audio_tracks[0].output_bus_id.as_deref(),
        Some(main.audio_buses[1].id.as_str())
    );
    assert_eq!(main.markers.len(), 1);
    assert_eq!(main.markers[0].name, "Review Cut");
    assert_eq!(main.markers[0].comment, "Check dissolve & multicam");
    assert_eq!(main.markers[0].color, "Purple");
    assert_eq!(main.video_tracks[0].transitions.len(), 1);
    assert_eq!(
        main.video_tracks[0].transitions[0].effect_id,
        "AE.ADBE Cross Dissolve"
    );
    assert_eq!(main.audio_tracks[0].transitions.len(), 1);
    assert_eq!(
        main.audio_tracks[0].transitions[0].effect_id,
        "Constant Power"
    );
    assert!(main.audio_tracks[0].locked);

    let v0 = &main.video_tracks[0].clips[0];
    let a0 = &main.audio_tracks[0].clips[0];
    assert!((v0.speed_percent - 50.0).abs() < 1e-3);
    assert_eq!(v0.retime_interpolation, RetimeInterpolation::OpticalFlow);
    assert_eq!(reread.media_assets[0].alpha_mode, AlphaMode::Straight);
    assert!(
        reread.media_assets[0]
            .pixel_aspect_ratio
            .is_some_and(|p| (p - 1.3333).abs() < 1e-3)
    );
    assert!((v0.motion.scale - 125.0).abs() < 1e-4);
    assert!((v0.motion.position_x - 0.1).abs() < 1e-4);
    assert!((v0.motion.position_y - (-0.05)).abs() < 1e-4);
    assert!((v0.motion.rotation - 4.5).abs() < 1e-4);
    assert!((v0.motion.crop_left - 5.0).abs() < 1e-4);
    assert!((v0.opacity - 80.0).abs() < 1e-4);
    assert_eq!(v0.blend_mode, BlendMode::Screen);
    assert_eq!(v0.label_preset_index, Some(8));
    assert_eq!(v0.lumetri_effects.len(), 1);
    assert_eq!(v0.lumetri_effects[0].exposure, Some(0.5));
    assert!(v0.link_group_id.is_some());
    assert_eq!(v0.link_group_id, a0.link_group_id);

    let v1 = &main.video_tracks[0].clips[1];
    assert_eq!(v1.source_kind, ClipSourceKind::MulticamClip);
    assert_eq!(v1.active_angle.as_deref(), Some("Camera 3"));
    assert!(v1.reversed);
    assert!((v1.speed_percent - (-100.0)).abs() < 1e-3);

    let _ = std::fs::remove_file(&out_path);
}

#[test]
fn premiere_writer_guards_duplicate_cyclic_bins_and_nonfinite_floats() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let proj = Project {
        name: "Safety".into(),
        bins: vec![
            ProjectBin {
                id: "dup-bin".into(),
                name: "Bin A".into(),
                parent_id: Some("bin-b".into()),
                media_paths: vec!["/Media/Clip.mov".into()],
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            ProjectBin {
                id: "dup-bin".into(), // duplicate bin ID
                name: "Bin A Dup".into(),
                parent_id: None,
                media_paths: Vec::new(),
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            ProjectBin {
                id: "bin-b".into(),
                name: "Bin B".into(),
                parent_id: Some("dup-bin".into()), // cycle back to dup-bin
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
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: Some(f64::NAN),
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
                    opacity: f64::NAN,
                    opacity_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: f64::NAN,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 1.0,
                            value: f64::INFINITY,
                            interpolation: Default::default(),
                        },
                    ],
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

    let (xml, _report) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
    assert!(!xml.contains("NaN"), "Premiere XML must never contain NaN");
    assert!(!xml.contains("inf"), "Premiere XML must never contain inf");
    // Verify XML parses cleanly back
    let reread = parse_prproj_xml(&xml, "SafetyRT").expect("reread");
    assert_eq!(reread.sequences.len(), 1);

    // Verify AEMask2 binary decoders reject NaN vertices and tracker frames
    let nan_path = masks::encode_aemask2_path(
        &[BezierVertex {
            x: f64::NAN,
            y: 0.5,
            in_x: 0.0,
            in_y: 0.0,
            out_x: 0.0,
            out_y: 0.0,
            smooth: false,
        }],
        true,
    );
    assert!(masks::decode_aemask2_path(&nan_path).is_none());

    let nan_mat = [f64::NAN, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let nan_tracker = masks::encode_aemask2_tracker_frame(&nan_mat, 0.5, 0.5);
    assert!(masks::decode_aemask2_tracker_frame(&nan_tracker).is_none());
}

#[test]
fn roundtrips_open_sequences_and_cut_transition_alignments() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let make_seq = |id: &str, name: &str, transitions: Vec<Transition>| Sequence {
        id: id.into(),
        name: name.into(),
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
                    id: format!("{id}-c1"),
                    name: "A.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/tmp/A.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    ..Default::default()
                },
                Clip {
                    id: format!("{id}-c2"),
                    name: "A.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/tmp/A.mov".into(),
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
            transitions,
            markers: vec![],
        }],
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    };

    let mut proj = Project {
        name: "OpenSeqAlign".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "A.mov".into(),
            path: "/tmp/A.mov".into(),
            proxy_path: None,
            audio_stream_channels: vec![],
            audio_track_mappings: vec![],
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 300,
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
        sequences: vec![
            make_seq(
                "seq-closed",
                "Archive Cut",
                vec![Transition {
                    name: "Linear Wipe".into(),
                    effect_id: "AE.AE_Impact_Linear_Wipe".into(),
                    start_frame: 100,
                    end_frame: 125,
                    alignment: "start".into(),
                    ..Default::default()
                }],
            ),
            make_seq(
                "seq-open",
                "Active Edit",
                vec![Transition {
                    name: "Push".into(),
                    effect_id: "AE.AE_Impact_Push".into(),
                    start_frame: 75,
                    end_frame: 100,
                    alignment: "end".into(),
                    ..Default::default()
                }],
            ),
        ],
        ..Default::default()
    };
    proj.set_active_sequence_id(Some("seq-open"));
    proj.set_open_sequence_ids(&["seq-open".to_string()]);

    let out = std::env::temp_dir().join(format!(
        "nle_pr_open_seq_align_{}.prproj",
        std::process::id()
    ));
    write_prproj_file(&proj, &out, &ConversionOptions::default()).expect("write prproj");
    let back = read_prproj_file(&out).expect("read prproj");
    let _ = std::fs::remove_file(&out);

    let open_ids = back.open_sequence_ids();
    assert_eq!(open_ids.len(), 1);
    let active_seq = back
        .sequences
        .iter()
        .find(|s| Some(s.id.as_str()) == back.active_sequence_id())
        .expect("active sequence restored");
    assert_eq!(active_seq.name, "Active Edit");
    assert_eq!(active_seq.video_tracks[0].transitions[0].alignment, "end");

    let closed_seq = back
        .sequences
        .iter()
        .find(|s| s.name == "Archive Cut")
        .expect("archive sequence");
    assert_eq!(
        closed_seq.video_tracks[0].transitions[0].alignment,
        "start"
    );
}

#[test]
fn writer_deduplicates_seq_bin_submix_ids_preserves_effective_ch_and_skips_synthetic_time_remap()
{
    use nle_core::*;
    use std::collections::BTreeMap;
    let fps = Rational::FPS_25;
    let asset = MediaAsset {
        id: "m-mono-src".into(),
        name: "Audio.wav".into(),
        path: "/media/Audio.wav".into(),
        proxy_path: None,
        media_kind: MediaKind::Audio,
        width: 0,
        height: 0,
        frame_rate: fps,
        duration_frames: 100,
        source_tc_frame: 0,
        source_tc_string: "00:00:00:00".into(),
        audio_channels: 1, // reports 1, but placed clip requests channel 2
        audio_sample_rate: 48_000,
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
    };

    let synth_title = Clip {
        id: "t1".into(),
        name: "Adjustment".into(),
        source_kind: ClipSourceKind::AdjustmentLayer,
        media_kind: MediaKind::Video,
        start_frame: 0,
        end_frame: 50,
        source_in_frame: 0,
        source_out_frame: 50,
        source_fps: fps,
        speed_keyframes: vec![
            SpeedKeyframe {
                timeline_sec: 0.0,
                source_sec: 0.0,
                ease_in_sec: 0.0,
                ease_out_sec: 0.0,
            },
            SpeedKeyframe {
                timeline_sec: 1.0,
                source_sec: 0.5,
                ease_in_sec: 0.0,
                ease_out_sec: 0.0,
            },
            SpeedKeyframe {
                timeline_sec: 2.0,
                source_sec: 2.0,
                ease_in_sec: 0.0,
                ease_out_sec: 0.0,
            },
        ],
        ..Default::default()
    };

    let seq1 = Sequence {
        id: "dup-seq".into(),
        name: "Seq One".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 50,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
            index: 1,
            name: "V1".into(),
            kind: TrackKind::Video,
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
            clips: vec![synth_title],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        audio_tracks: vec![Track {
            index: 1,
            name: "A1".into(),
            kind: TrackKind::Audio,
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: 2,
            output_bus_id: Some("submix-a".into()),
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips: vec![Clip {
                id: "c-aud".into(),
                name: "Audio.wav".into(),
                media_id: "m-mono-src".into(),
                media_path: "/media/Audio.wav".into(),
                media_kind: MediaKind::Audio,
                start_frame: 0,
                end_frame: 50,
                source_in_frame: 0,
                source_out_frame: 50,
                source_fps: fps,
                audio_channel: 2,
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        subtitle_tracks: Vec::new(),
        audio_buses: vec![
            // Non-main bus with parent_bus_id=None BEFORE actual main bus, plus duplicate submix ID
            AudioBus {
                id: "submix-a".into(),
                name: "SFX Submix".into(),
                channels: 2,
                is_main: false,
                parent_bus_id: None,
            },
            AudioBus {
                id: "submix-a".into(),
                name: "SFX Submix Dup".into(),
                channels: 2,
                is_main: false,
                parent_bus_id: None,
            },
            AudioBus {
                id: "main-bus".into(),
                name: "Master".into(),
                channels: 2,
                is_main: true,
                parent_bus_id: None,
            },
        ],
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    let mut seq2 = seq1.clone();
    seq2.name = "Seq Two".into();
    seq2.video_tracks[0].clips.clear();
    seq2.audio_tracks[0].clips.clear();

    let proj = Project {
        name: "DupAndEdge".into(),
        media_assets: vec![asset],
        sequences: vec![seq1, seq2],
        bins: vec![
            ProjectBin {
                id: "550e8400-e29b-41d4-a716-446655440000".into(),
                name: "BinLower".into(),
                parent_id: None,
                media_paths: Vec::new(),
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            ProjectBin {
                id: "550E8400-E29B-41D4-A716-446655440000".into(),
                name: "BinUpper".into(),
                parent_id: None,
                media_paths: Vec::new(),
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        ..Default::default()
    };

    let (xml, rep) =
        build_prproj_xml(&proj, &ConversionOptions::default()).expect("build prproj");
    // Synthetic title must not emit orphaned TimeRemapping or SPEED_RAMP_NATIVE
    assert!(!xml.contains("<TimeRemapping "));
    assert!(!rep.messages.iter().any(|m| m.code == "SPEED_RAMP_NATIVE"));

    // Every ObjectID and ObjectUID in the generated XML must be unique
    let doc = roxmltree::Document::parse(&xml).expect("valid xml");
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_uids = std::collections::HashSet::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        if let Some(id) = node.attribute("ObjectID") {
            assert!(seen_ids.insert(id), "duplicate ObjectID {id}");
        }
        if let Some(uid) = node.attribute("ObjectUID") {
            assert!(seen_uids.insert(uid), "duplicate ObjectUID {uid}");
        }
    }

    // Round-trip: both duplicate-ID sequences exist, main bus is Master, submix is SFX Submix (deduplicated)
    let rt = parse_prproj_xml(&xml, "RT").expect("parse prproj");
    assert_eq!(rt.sequences.len(), 2);
    assert_eq!(
        rt.media_assets
            .iter()
            .find(|a| a.path == "/media/Audio.wav")
            .expect("audio asset")
            .audio_channels,
        2
    );
    let submix_names: Vec<&str> = rt.sequences[0]
        .audio_buses
        .iter()
        .filter(|b| !b.is_main)
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(submix_names, vec!["SFX Submix"]);
}
