use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn write_and_read_drp_roundtrip() {
    let project = Project {
        name: "Roundtrip Test".into(),
        source_format: NleFormat::PremierePro,
        source_path: None,
        color_config: ColorConfig {
            working_space: Some("Rec. 709".into()),
            output_space: Some("Rec. 709".into()),
        },
        scale_to_frame_size: true,
        bins: vec![ProjectBin {
            id: "b1".into(),
            name: "01_Rushes".into(),
            parent_id: None,
            media_paths: vec!["/Media/A001.mov".into()],
            sequence_ids: vec!["seq-1".into()],
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "A001.mov".into(),
            path: "/Media/A001.mov".into(),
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
            video_codec: Some("apch".into()),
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
            metadata: BTreeMap::from([
                ("Description".into(), "Studio interview A-cam".into()),
                ("Comments".into(), "Best take".into()),
                ("Scene".into(), "12A".into()),
            ]),
            custom_metadata: BTreeMap::from([
                (
                    "External.Item.Id".into(),
                    "11111111-2222-3333-4444-555555555555".into(),
                ),
                (
                    "External.Artifact".into(),
                    r#"{"type":"Segment","id":"abc"}"#.into(),
                ),
            ]),
        }],
        sequences: vec![Sequence {
            id: "seq-1".into(),
            name: "Edit_01".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 150,
            start_tc_frame: 0,
            mark_in: Some(10),
            mark_out: Some(100),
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
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "A001.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/A001.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 150,
                    source_in_frame: 25,
                    source_out_frame: 175,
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
                    retime_interpolation: RetimeInterpolation::OpticalFlow,
                    enabled: true,
                    audio_channel: 1,
                    link_group_id: None,
                    label_name: Some("BE.Prefs.LabelColors.8".into()),
                    label_preset_index: Some(8),
                    motion: MotionTransform {
                        scale: 50.0,
                        rotation: 2.5,
                        ..Default::default()
                    },
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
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
                }],
                transitions: vec![],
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
                    id: "a1".into(),
                    name: "A001.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/A001.mov".into(),
                    media_kind: MediaKind::Audio,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 150,
                    source_in_frame: 25,
                    source_out_frame: 175,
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
                transitions: vec![],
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
                AudioBus {
                    id: "bus-2".into(),
                    name: "MUSIC".into(),
                    channels: 2,
                    is_main: false,
                    parent_bus_id: Some("bus-0".into()),
                },
            ],
            markers: vec![Marker {
                frame: 50,
                duration_frames: 25,
                name: "Check Grade".into(),
                comment: "Lumetri translated".into(),
                color: "Purple".into(),
                scope: MarkerScope::Sequence,
                ..Default::default()
            }],
            metadata: BTreeMap::new(),
        }],
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_roundtrip_test.drp");
    let report = write_drp_file(&project, &out_path, &ConversionOptions::default())
        .expect("write native .drp");
    assert_eq!(report.sequences_converted, 1);
    assert_eq!(report.video_clips_converted, 1);
    assert_eq!(report.audio_clips_converted, 1);
    assert_eq!(report.grades_attached, 1);
    assert_eq!(report.markers_written, 1);
    assert_eq!(report.bins_created, 1);

    let reread = read_drp_file(&out_path).expect("read back generated .drp");
    assert_eq!(reread.name, "Roundtrip Test");
    assert_eq!(reread.sequences.len(), 1);
    assert_eq!(reread.sequences[0].name, "Edit_01");
    assert_eq!(reread.sequences[0].width, 1920);
    assert_eq!(reread.sequences[0].height, 1080);
    assert_eq!(reread.sequences[0].frame_rate, Rational::FPS_25);
    assert_eq!(reread.sequences[0].video_tracks[0].clips.len(), 1);
    assert_eq!(
        reread.sequences[0].video_tracks[0].clips[0].name,
        "A001.mov"
    );
    assert_eq!(
        reread.sequences[0].video_tracks[0].clips[0].label_preset_index,
        Some(8)
    );
    assert_eq!(reread.sequences[0].markers.len(), 1);
    assert_eq!(reread.sequences[0].markers[0].name, "Check Grade");
    assert_eq!(reread.sequences[0].markers[0].color, "Purple");
    assert!(reread.sequences[0].audio_tracks[0].locked);
    assert_eq!(reread.sequences[0].audio_tracks[0].audio_channels, 1);
    assert_eq!(reread.sequences[0].audio_buses.len(), 3);
    assert_eq!(reread.sequences[0].audio_buses[0].name, "MAIN MIX");
    assert_eq!(reread.sequences[0].audio_buses[1].name, "DIALOGUE");
    assert_eq!(reread.sequences[0].audio_buses[2].name, "MUSIC");
    assert_eq!(
        reread.sequences[0].audio_tracks[0].output_bus_id.as_deref(),
        Some("bus-1")
    );
    assert_eq!(reread.media_assets.len(), 1);
    assert_eq!(reread.media_assets[0].video_codec.as_deref(), Some("apch"));
    assert_eq!(
        reread.media_assets[0].audio_codec.as_deref(),
        Some("Linear PCM")
    );
    assert_eq!(
        reread.sequences[0].video_tracks[0].clips[0].retime_interpolation,
        RetimeInterpolation::OpticalFlow
    );
    assert_eq!(
        reread.media_assets[0]
            .metadata
            .get("Description")
            .map(String::as_str),
        Some("Studio interview A-cam")
    );
    assert_eq!(
        reread.media_assets[0]
            .metadata
            .get("Scene")
            .map(String::as_str),
        Some("12A")
    );
    assert_eq!(
        reread.media_assets[0]
            .custom_metadata
            .get("External.Item.Id")
            .map(String::as_str),
        Some("11111111-2222-3333-4444-555555555555")
    );
    assert_eq!(
        reread.media_assets[0]
            .custom_metadata
            .get("External.Artifact")
            .map(String::as_str),
        Some(r#"{"type":"Segment","id":"abc"}"#)
    );

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn merges_same_frame_markers_and_builds_sequence_setup() {
    let markers = vec![
        Marker {
            frame: 10,
            duration_frames: 20,
            name: "FX A".into(),
            comment: "Detail A".into(),
            color: "Purple".into(),
            scope: MarkerScope::Sequence,
            ..Default::default()
        },
        Marker {
            frame: 10,
            duration_frames: 50,
            name: "FX B".into(),
            comment: "Detail B".into(),
            color: "Purple".into(),
            scope: MarkerScope::Sequence,
            ..Default::default()
        },
    ];
    let hex = state::encode_timeline_markers(&markers);
    let bytes = binary::hex_decode(&hex).expect("valid hex");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("FX A + FX B"));
    assert!(text.contains("Detail A\nDetail B"));

    let setup = state::build_sequence_setup_blob(1080, 1920, Rational::FPS_25, None, false);
    assert_eq!(setup.len(), 422);
    assert_eq!(u64::from_be_bytes(setup[40..48].try_into().unwrap()), 1080);
    assert_eq!(u64::from_be_bytes(setup[48..56].try_into().unwrap()), 1920);
    assert_eq!(u64::from_be_bytes(setup[76..84].try_into().unwrap()), 25);
    assert_eq!(u64::from_be_bytes(setup[228..236].try_into().unwrap()), 1080);
    assert_eq!(u64::from_be_bytes(setup[236..244].try_into().unwrap()), 1920);

    let setup_uhd =
        state::build_sequence_setup_blob(3840, 2160, Rational::FPS_24, None, false);
    assert_eq!(u64::from_be_bytes(setup_uhd[40..48].try_into().unwrap()), 3840);
    assert_eq!(u64::from_be_bytes(setup_uhd[48..56].try_into().unwrap()), 2160);
    assert_eq!(u64::from_be_bytes(setup_uhd[76..84].try_into().unwrap()), 24);
    assert_eq!(u64::from_be_bytes(setup_uhd[228..236].try_into().unwrap()), 3840);
    assert_eq!(u64::from_be_bytes(setup_uhd[236..244].try_into().unwrap()), 2160);
    assert_eq!(u64::from_be_bytes(setup_uhd[244..252].try_into().unwrap()), 0);
    assert_eq!(u64::from_be_bytes(setup_uhd[252..260].try_into().unwrap()), 0);

    let setup_ntsc_df_i =
        state::build_sequence_setup_blob(1920, 1080, Rational::FPS_59_94, Some(true), true);
    assert_eq!(
        u64::from_be_bytes(setup_ntsc_df_i[76..84].try_into().unwrap()),
        59
    );
    assert_eq!(
        u64::from_be_bytes(setup_ntsc_df_i[84..92].try_into().unwrap()),
        1
    );
    assert_eq!(
        u64::from_be_bytes(setup_ntsc_df_i[100..108].try_into().unwrap()),
        2
    );
    assert_eq!(
        u64::from_be_bytes(setup_ntsc_df_i[148..156].try_into().unwrap()),
        37
    );
}


#[test]
fn dollar_signs_4k_punch_in_freeze_offset_marks_and_cyclic_bins_roundtrip_safely() {
    let project = Project {
        name: "Promo_$100 & Cut_$1".into(),
        source_format: NleFormat::PremierePro,
        bins: vec![
            ProjectBin {
                id: "bin-a".into(),
                name: "Bin_$1".into(),
                parent_id: Some("bin-b".into()),
                media_paths: vec!["/Volumes/Share$/Shot_$100.mov".into()],
                sequence_ids: vec![],
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            ProjectBin {
                id: "bin-b".into(),
                name: "Bin_$2".into(),
                parent_id: Some("bin-a".into()), // cycle A <-> B must not stack overflow
                media_paths: vec![],
                sequence_ids: vec![],
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        media_assets: vec![MediaAsset {
            id: "m-4k".into(),
            name: "Shot_$100.mov".into(),
            path: "/Volumes/Share$/Shot_$100.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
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
        }],
        sequences: vec![Sequence {
            id: "seq-edge".into(),
            name: "Cut_$2_Master".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
            start_tc_frame: 90_000, // 01:00:00:00 @ 25fps
            mark_in: Some(15),
            mark_out: Some(180),
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1_$1".into(),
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
                    // 4K clip on 1080p timeline at native 100% scale (= Zoom 2.0 in Resolve)
                    Clip {
                        id: "c-4k".into(),
                        name: "Shot_$100.mov".into(),
                        media_id: "m-4k".into(),
                        media_path: "/Volumes/Share$/Shot_$100.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 20,
                        source_out_frame: 120,
                        source_fps: Rational::FPS_25,
                        source_width: 3840,
                        source_height: 2160,
                        motion: MotionTransform {
                            scale: 100.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    // Freeze frame at source frame 75 (3.0s @ 25fps) — must NOT freeze at frame 0
                    Clip {
                        id: "c-freeze".into(),
                        name: "Freeze_$50".into(),
                        media_id: "m-4k".into(),
                        media_path: "/Volumes/Share$/Shot_$100.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 175,
                        source_in_frame: 75,
                        source_out_frame: 75,
                        source_fps: Rational::FPS_25,
                        source_width: 3840,
                        source_height: 2160,
                        speed_percent: 0.0,
                        ..Default::default()
                    },
                ],
                transitions: vec![],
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

    let out_path = std::env::temp_dir().join("aagedal_nle_resolve_edge_fixes.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

    let reread = read_drp_file(&out_path).expect("re-read .drp");
    assert_eq!(reread.name, "Promo_$100 & Cut_$1");
    assert_eq!(reread.sequences[0].name, "Cut_$2_Master");
    assert_eq!(reread.sequences[0].start_tc_frame, 90_000);
    assert_eq!(reread.sequences[0].mark_in, Some(15));
    assert_eq!(reread.sequences[0].mark_out, Some(180));

    let c_4k = &reread.sequences[0].video_tracks[0].clips[0];
    assert_eq!(c_4k.name, "Shot_$100.mov");
    assert_eq!(c_4k.media_path, "/Volumes/Share$/Shot_$100.mov");
    assert!(
        (c_4k.motion.scale - 100.0).abs() < 1e-3,
        "4K clip at 100% scale on 1080p must round-trip at 100% (Zoom=2.0), got {}",
        c_4k.motion.scale
    );

    let c_freeze = &reread.sequences[0].video_tracks[0].clips[1];
    assert!(c_freeze.speed_percent.abs() < 1e-4);
    assert_eq!(c_freeze.source_in_frame, 75);

    // Malformed binary blobs with absurd counts must return Err instead of panicking/OOMing
    let mut bogus_keyed = Vec::new();
    bogus_keyed.extend_from_slice(&1u32.to_be_bytes());
    bogus_keyed.extend_from_slice(&u32::MAX.to_be_bytes());
    assert!(crate::binary::decode_keyed_fields(&bogus_keyed).is_err());

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn round_trips_custom_clip_names_for_video_and_standalone_audio() {
    let project = Project {
        name: "CustomClipNames".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            MediaAsset {
                id: "m-vid".into(),
                name: "Host Interview Wide".into(),
                path: "/Media/Cards/C0001.MP4".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: nle_core::AlphaMode::Default,
                data_levels: nle_core::DataLevels::Auto,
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
                id: "m-aud".into(),
                name: "Boom Dialogue Take 3".into(),
                path: "/Media/Audio/T003.WAV".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: nle_core::AlphaMode::Default,
                data_levels: nle_core::DataLevels::Auto,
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
            id: "s1".into(),
            name: "Edit".into(),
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
                    id: "cv1".into(),
                    name: "Host Interview Wide".into(),
                    media_id: "m-vid".into(),
                    media_path: "/Media/Cards/C0001.MP4".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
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
                clips: vec![Clip {
                    id: "ca1".into(),
                    name: "Boom Dialogue Take 3".into(),
                    media_id: "m-aud".into(),
                    media_path: "/Media/Audio/T003.WAV".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    audio_channel: 1,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out = std::env::temp_dir().join(format!(
        "aagedal_nle_resolve_custom_clip_names_{}.drp",
        uuid::Uuid::new_v4()
    ));
    write_drp_file(&project, &out, &ConversionOptions::default()).expect("write drp");
    let back = read_drp_file(&out).expect("read drp");
    let _ = std::fs::remove_file(&out);

    let vid = back
        .media_assets
        .iter()
        .find(|a| a.path.ends_with("C0001.MP4"))
        .expect("video asset back");
    assert_eq!(vid.name, "Host Interview Wide");
    assert_eq!(vid.path, "/Media/Cards/C0001.MP4");

    let aud = back
        .media_assets
        .iter()
        .find(|a| a.path.ends_with("T003.WAV"))
        .expect("audio asset back");
    assert_eq!(aud.name, "Boom Dialogue Take 3");
    assert_eq!(aud.path, "/Media/Audio/T003.WAV");
}


#[test]
fn transfers_active_sequence_to_current_timeline_index() {
    use std::io::Read;

    let make_seq = |id: &str, name: &str| Sequence {
        id: id.into(),
        name: name.into(),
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
                id: format!("{id}-c1"),
                name: "Shot.mov".into(),
                media_id: "m1".into(),
                media_path: "/tmp/Shot.mov".into(),
                media_kind: MediaKind::Video,
                start_frame: 0,
                end_frame: 100,
                source_in_frame: 0,
                source_out_frame: 100,
                source_fps: Rational::FPS_25,
                source_width: 1920,
                source_height: 1080,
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
    };

    let mut project = Project {
        name: "ActiveTimeline".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Shot.mov".into(),
            path: "/tmp/Shot.mov".into(),
            proxy_path: None,
            audio_stream_channels: vec![],
            audio_track_mappings: vec![],
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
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
            make_seq("seq-1", "Old Cut"),
            make_seq("seq-2", "Main Open Cut"),
            make_seq("seq-3", "Alt Cut"),
        ],
        ..Default::default()
    };
    project.set_active_sequence_id(Some("seq-2"));
    project.set_open_sequence_ids(&["seq-2".to_string(), "seq-3".to_string()]);

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_active_tl_{}.drp",
        std::process::id()
    ));
    write_drp_file(&project, &out, &ConversionOptions::default()).expect("write drp");

    // Verify project.xml sets <CurrentTimelineIndex>1</CurrentTimelineIndex>
    let file = std::fs::File::open(&out).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let mut proj_xml = String::new();
    archive
        .by_name("project.xml")
        .unwrap()
        .read_to_string(&mut proj_xml)
        .unwrap();
    assert!(
        proj_xml.contains("<CurrentTimelineIndex>1</CurrentTimelineIndex>"),
        "Expected CurrentTimelineIndex=1 for second timeline, got:\n{}",
        &proj_xml[..proj_xml.len().min(1200)]
    );

    // Verify roundtrip back through Resolve reader preserves active timeline
    let reread = read_drp_file(&out).expect("read drp");
    let _ = std::fs::remove_file(&out);
    let active_seq = reread
        .sequences
        .iter()
        .find(|s| Some(s.id.as_str()) == reread.active_sequence_id())
        .expect("active sequence on reread");
    assert_eq!(active_seq.name, "Main Open Cut");
}

