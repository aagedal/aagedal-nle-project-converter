pub mod audio;
pub mod binary;
pub mod grade;
pub mod reader;
pub mod state;
pub mod timemap;
pub mod titles;
pub mod windows;
pub mod writer;

pub use reader::{ResolveReader, read_drp_file};
pub use writer::{ResolveWriter, write_drp_file};

#[cfg(test)]
mod tests {
    use super::*;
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
    fn native_codec_metadata_avoids_h264_aac_placeholder_leak() {
        let project = Project {
            name: "Codec Metadata Test".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![
                MediaAsset {
                    id: "m-prores".into(),
                    name: "Interview_ProRes422HQ.mov".into(),
                    path: "/Media/Interview_ProRes422HQ.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 250,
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
                MediaAsset {
                    id: "m-mxf".into(),
                    name: "A001C002.mxf".into(),
                    path: "/Media/A001C002.mxf".into(),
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
                    audio_channels: 4,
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
                    id: "m-mp3".into(),
                    name: "Music_Bed.mp3".into(),
                    path: "/Media/Music_Bed.mp3".into(),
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
                    audio_sample_rate: 44_100,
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
                    id: "m-flac".into(),
                    name: "Score_Master.flac".into(),
                    path: "/Media/Score_Master.flac".into(),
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
                    audio_channels: 1,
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
                        name: "Interview_ProRes422HQ.mov".into(),
                        media_id: "m-prores".into(),
                        media_path: "/Media/Interview_ProRes422HQ.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 3840,
                        source_height: 2160,
                        speed_percent: 100.0,
                        reversed: false,
                        speed_keyframes: vec![
                            SpeedKeyframe::linear(0.0, 0.0),
                            SpeedKeyframe::linear(2.0, 1.0),
                            SpeedKeyframe::linear(4.0, 5.0),
                        ],
                        retime_interpolation: RetimeInterpolation::FrameBlending,
                        enabled: true,
                        audio_channel: 0,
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
                    clips: vec![Clip {
                        id: "a-ch3".into(),
                        name: "Score_Master.flac".into(),
                        media_id: "m-flac".into(),
                        media_path: "/Media/Score_Master.flac".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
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
                        audio_channel: 3,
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
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out_path = std::env::temp_dir().join("aagedal_nle_codec_ramp_test.drp");
        write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

        let reread = read_drp_file(&out_path).expect("re-read .drp");
        let prores = reread
            .media_assets
            .iter()
            .find(|a| a.name.contains("ProRes"))
            .unwrap();
        assert_eq!(prores.video_codec.as_deref(), Some("apch"));
        assert_eq!(prores.audio_codec.as_deref(), Some("Linear PCM"));

        let mxf = reread
            .media_assets
            .iter()
            .find(|a| a.name.ends_with(".mxf"))
            .unwrap();
        assert_eq!(
            mxf.video_codec, None,
            "MXF must not inherit placeholder avc1"
        );
        assert_eq!(mxf.audio_codec.as_deref(), Some("Linear PCM"));
        assert_eq!(mxf.audio_channels, 4);

        let mp3 = reread
            .media_assets
            .iter()
            .find(|a| a.name.ends_with(".mp3"))
            .unwrap();
        assert_eq!(mp3.audio_codec.as_deref(), Some("MP3"));
        assert_eq!(mp3.audio_sample_rate, 44_100);

        let flac = reread
            .media_assets
            .iter()
            .find(|a| a.name.ends_with(".flac"))
            .unwrap();
        assert_eq!(flac.audio_codec.as_deref(), Some("FLAC"));
        assert_eq!(flac.audio_channels, 1);

        // Multi-point speed ramp + FrameBlending + VirtualAudioTrackBA channel 3 roundtrip
        let vclip = &reread.sequences[0].video_tracks[0].clips[0];
        assert_eq!(vclip.speed_keyframes.len(), 3);
        assert!((vclip.speed_keyframes[1].timeline_sec - 2.0).abs() < 1e-6);
        assert!((vclip.speed_keyframes[1].source_sec - 1.0).abs() < 1e-6);
        assert_eq!(
            vclip.retime_interpolation,
            RetimeInterpolation::FrameBlending
        );

        let aclip = &reread.sequences[0].audio_tracks[0].clips[0];
        assert_eq!(aclip.audio_channel, 3);

        let _ = std::fs::remove_file(&out_path);
    }

    #[test]
    fn roundtrips_crop_clip_markers_and_disabled_clips() {
        let project = Project {
            name: "CropMarkersDisabled".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "ShotA.mov".into(),
                path: "/Media/ShotA.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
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
                id: "seq-1".into(),
                name: "Main".into(),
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
                    clips: vec![
                        Clip {
                            id: "c1".into(),
                            name: "ShotA.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/ShotA.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 0,
                            end_frame: 75,
                            source_in_frame: 0,
                            source_out_frame: 75,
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
                            audio_channel: 0,
                            link_group_id: None,
                            label_name: Some("BE.Prefs.LabelColors.8".into()),
                            label_preset_index: Some(8),
                            motion: MotionTransform {
                                crop_left: 10.0,
                                crop_right: 5.0,
                                crop_top: 12.5,
                                crop_bottom: 12.5,
                                ..Default::default()
                            },
                            opacity: 100.0,
                            blend_mode: BlendMode::Normal,
                            lumetri_effects: vec![],
                            effects: vec![],
                            markers: vec![Marker {
                                frame: 20,
                                duration_frames: 5,
                                name: "Clip Note".into(),
                                comment: "Letterbox crop check".into(),
                                color: "Green".into(),
                                scope: MarkerScope::Clip,
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        Clip {
                            id: "c2".into(),
                            name: "ShotA_Disabled.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/ShotA.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 75,
                            end_frame: 150,
                            source_in_frame: 75,
                            source_out_frame: 150,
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
                            enabled: false,
                            audio_channel: 0,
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
                audio_tracks: vec![],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out_path = std::env::temp_dir().join("aagedal_nle_crop_clip_markers_disabled.drp");
        let report =
            write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");
        assert_eq!(report.markers_written, 1);

        let reread = read_drp_file(&out_path).expect("re-read .drp");
        let clips = &reread.sequences[0].video_tracks[0].clips;
        assert_eq!(clips.len(), 2);

        // Clip 1: Crop Filter 6 + clip color + clip marker
        let c1 = &clips[0];
        assert!(c1.enabled);
        assert!((c1.motion.crop_left - 10.0).abs() < 1e-4);
        assert!((c1.motion.crop_right - 5.0).abs() < 1e-4);
        assert!((c1.motion.crop_top - 12.5).abs() < 1e-4);
        assert!((c1.motion.crop_bottom - 12.5).abs() < 1e-4);
        assert_eq!(c1.label_preset_index, Some(8));
        assert_eq!(c1.markers.len(), 1);
        assert_eq!(c1.markers[0].name, "Clip Note");
        assert_eq!(c1.markers[0].comment, "Letterbox crop check");
        assert_eq!(c1.markers[0].color, "Green");
        assert_eq!(c1.markers[0].frame, 20);
        assert_eq!(c1.markers[0].duration_frames, 5);

        // Clip 2: disabled clip flag survived roundtrip
        assert!(!clips[1].enabled);

        let _ = std::fs::remove_file(&out_path);
    }

    #[test]
    fn roundtrips_clip_attributes_data_levels_and_alpha_mode() {
        let mk_asset = |id: &str,
                        name: &str,
                        path: &str,
                        alpha: AlphaMode,
                        levels: DataLevels,
                        cs: Option<&str>| MediaAsset {
            id: id.into(),
            name: name.into(),
            path: path.into(),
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
            color_space: cs.map(ToString::to_string),
            video_codec: Some("ap4h".into()),
            audio_codec: Some("Linear PCM".into()),
            alpha_mode: alpha,
            data_levels: levels,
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

        let project = Project {
            name: "ClipAttrsRoundtrip".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![
                mk_asset(
                    "m1",
                    "FullStraightPQ.mov",
                    "/Media/FullStraightPQ.mov",
                    AlphaMode::Straight,
                    DataLevels::Full,
                    Some("Rec. 2100 PQ"),
                ),
                mk_asset(
                    "m2",
                    "VideoPremul.mov",
                    "/Media/VideoPremul.mov",
                    AlphaMode::Premultiplied,
                    DataLevels::Video,
                    None,
                ),
                mk_asset(
                    "m3",
                    "AutoNone.mov",
                    "/Media/AutoNone.mov",
                    AlphaMode::None,
                    DataLevels::Auto,
                    None,
                ),
            ],
            sequences: vec![Sequence {
                id: "seq-1".into(),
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
                        name: "FullStraightPQ.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/FullStraightPQ.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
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
                        audio_channel: 0,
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
            }],
            ..Default::default()
        };

        let out_path = std::env::temp_dir().join("aagedal_nle_clip_attrs_roundtrip.drp");
        write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

        let reread = read_drp_file(&out_path).expect("re-read .drp");
        let a1 = reread
            .media_assets
            .iter()
            .find(|a| a.name == "FullStraightPQ.mov")
            .expect("m1");
        assert_eq!(a1.alpha_mode, AlphaMode::Straight);
        assert_eq!(a1.data_levels, DataLevels::Full);

        let a2 = reread
            .media_assets
            .iter()
            .find(|a| a.name == "VideoPremul.mov")
            .expect("m2");
        assert_eq!(a2.alpha_mode, AlphaMode::Premultiplied);
        assert_eq!(a2.data_levels, DataLevels::Video);

        let a3 = reread
            .media_assets
            .iter()
            .find(|a| a.name == "AutoNone.mov")
            .expect("m3");
        assert_eq!(a3.alpha_mode, AlphaMode::Default);
        assert_eq!(a3.data_levels, DataLevels::Auto);

        let _ = std::fs::remove_file(&out_path);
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
    fn round_trips_51_surround_flexbus_proxies_good_take_and_advanced_grade() {
        let mut meta = BTreeMap::new();
        meta.insert("Good Take".into(), "true".into());
        meta.insert("Comments".into(), "Important comment".into());
        let mut custom = BTreeMap::new();
        custom.insert("External.Item.Id".into(), "item-123".into());

        let asset = MediaAsset {
            id: "a1".into(),
            name: "Custom Display Clip".into(),
            path: "/Media/Interstellar_2014_copy.mkv".into(),
            proxy_path: Some("/Media/Proxies/Interstellar_proxy.ts".into()),
            audio_stream_channels: Vec::new(),
            audio_track_mappings: vec![
                nle_core::AudioTrackMapping {
                    channels: 6,
                    source_channels: vec![(6, 1), (6, 2), (6, 3), (6, 4), (6, 5), (6, 6)],
                    enabled: true,
                },
                nle_core::AudioTrackMapping {
                    channels: 1,
                    source_channels: vec![(2, 1)],
                    enabled: false,
                },
            ],
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 6,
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
            metadata: meta,
            custom_metadata: custom,
        };

        let adv_grade = LumetriData {
            display_name: "Advanced Grade".into(),
            order: 0,
            hue: Some(18.0),
            blur_radius_rgb: Some([-0.02, -0.02, -0.02]),
            curves: Some(nle_core::ColorCurves {
                red: vec![
                    nle_core::ColorCurvePoint { x: 0.0, y: 0.0 },
                    nle_core::ColorCurvePoint { x: 0.5, y: 0.62 },
                    nle_core::ColorCurvePoint { x: 1.0, y: 1.0 },
                ],
                green: vec![],
                blue: vec![],
                luma: vec![
                    nle_core::ColorCurvePoint { x: 0.0, y: 0.05 },
                    nle_core::ColorCurvePoint { x: 1.0, y: 0.95 },
                ],
            }),
            hdr_grade: Some(nle_core::HdrGradeData {
                contrast: Some(1.05),
                pivot: Some(2.5),
                saturation: Some(0.3),
                zones: vec![nle_core::HdrZoneData {
                    name: "Global".into(),
                    exposure: 0.4,
                    temp: Some(0.15),
                    tint: Some(-0.05),
                    saturation: Some(1.1),
                }],
            }),
            color_slice: Some(nle_core::ColorSliceData {
                globals: [-0.12, 0.82, 0.68, 1.0, 0.54, -0.12],
                slices: vec![nle_core::ColorSliceEntry {
                    density: 0.2,
                    saturation: 0.35,
                    hue: -0.1,
                }],
                tail_bytes: vec![1, 2, 3, 4],
            }),
            ..Default::default()
        };

        let seq = Sequence {
            id: "s1".into(),
            name: "SurroundSeq".into(),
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
                clips: vec![Clip {
                    id: "v1".into(),
                    name: "Custom Display Clip".into(),
                    media_id: "a1".into(),
                    media_path: "/Media/Interstellar_2014_copy.mkv".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 200,
                    source_fps: Rational::FPS_50,
                    source_width: 1920,
                    source_height: 1080,
                    lumetri_effects: vec![adv_grade],
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: vec![
                Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "SurroundTrack".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 6,
                    output_bus_id: Some("b-main".into()),
                    extra_output_bus_ids: vec!["b-51".into()],
                    send_bus_ids: vec!["b-51".into()],
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "ac1".into(),
                        name: "Custom Display Clip".into(),
                        media_id: "a1".into(),
                        media_path: "/Media/Interstellar_2014_copy.mkv".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 200,
                        source_fps: Rational::FPS_50,
                        audio_channel: 1,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![
                nle_core::AudioBus {
                    id: "b-main".into(),
                    name: "MAIN".into(),
                    channels: 2,
                    is_main: true,
                    parent_bus_id: None,
                },
                nle_core::AudioBus {
                    id: "b-51".into(),
                    name: "Surround".into(),
                    channels: 6,
                    is_main: true,
                    parent_bus_id: None,
                },
            ],
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let proj = Project {
            name: "SurroundRoundTrip".into(),
            source_format: NleFormat::DaVinciResolve,
            source_path: None,
            color_config: Default::default(),
            scale_to_frame_size: false,
            bins: Vec::new(),
            media_assets: vec![asset],
            sequences: vec![seq],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let tmp = std::env::temp_dir().join(format!(
            "nle_resolve_51_grade_rt_{}.drp",
            uuid::Uuid::new_v4()
        ));
        write_drp_file(&proj, &tmp, &ConversionOptions::default()).expect("write drp");
        let back = read_drp_file(&tmp).expect("read drp");
        let _ = std::fs::remove_file(&tmp);

        let a_back = back
            .media_assets
            .iter()
            .find(|a| a.path.contains("Interstellar"))
            .expect("asset");
        assert_eq!(a_back.name, "Custom Display Clip");
        assert_eq!(
            a_back.proxy_path.as_deref(),
            Some("/Media/Proxies/Interstellar_proxy.ts")
        );
        assert_eq!(a_back.audio_channels, 6);
        assert_eq!(a_back.audio_track_mappings.len(), 2);
        assert!(a_back.audio_track_mappings[0].enabled);
        assert_eq!(a_back.audio_track_mappings[0].channels, 6);
        assert!(!a_back.audio_track_mappings[1].enabled);
        assert_eq!(
            a_back.metadata.get("Good Take").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            a_back.metadata.get("Comments").map(String::as_str),
            Some("Important comment")
        );
        assert_eq!(
            a_back.custom_metadata.get("External.Item.Id").map(String::as_str),
            Some("item-123")
        );

        let s_back = &back.sequences[0];
        assert_eq!(s_back.audio_buses.len(), 2);
        let surr_bus = s_back
            .audio_buses
            .iter()
            .find(|b| b.name == "Surround")
            .expect("Surround bus");
        assert_eq!(surr_bus.channels, 6);
        let a_tr = &s_back.audio_tracks[0];
        assert_eq!(a_tr.audio_channels, 6);
        assert_eq!(a_tr.extra_output_bus_ids, vec![surr_bus.id.clone()]);
        assert_eq!(a_tr.send_bus_ids, vec![surr_bus.id.clone()]);

        let g_back = &s_back.video_tracks[0].clips[0].lumetri_effects[0];
        assert!((g_back.hue.expect("hue") - 18.0).abs() < 0.05);
        let blur = g_back.blur_radius_rgb.expect("blur");
        assert!((blur[0] - (-0.02)).abs() < 1e-4);
        let curves = g_back.curves.as_ref().expect("curves");
        assert_eq!(curves.red.len(), 3);
        assert!((curves.red[1].y - 0.62).abs() < 0.005);
        let hdr = g_back.hdr_grade.as_ref().expect("hdr");
        assert_eq!(hdr.zones.len(), 1);
        assert_eq!(hdr.zones[0].name, "Global");
        assert!((hdr.zones[0].exposure - 0.4).abs() < 1e-4);
        let cs = g_back.color_slice.as_ref().expect("color_slice");
        assert_eq!(cs.slices.len(), 1);
        assert!((cs.slices[0].saturation - 0.35).abs() < 1e-4);
        assert_eq!(cs.tail_bytes, vec![1, 2, 3, 4]);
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
    fn sets_playback_frame_rate_stereo_channel_layout_and_valid_fairlight_buses() {
        let project = Project {
            name: "Broadcast_50p_Audio_Test".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m-stereo".into(),
                name: "Interview Stereo".into(),
                path: "/Media/Interview.mp4".into(),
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
                id: "seq-50p".into(),
                name: "Broadcast_50p".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_50,
                start_tc_frame: 0,
                duration_frames: 200,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    name: "V1".into(),
                    kind: TrackKind::Video,
                    enabled: true,
                    muted: false,
                    solo: false,
                    locked: false,
                    audio_channels: 0,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "cv1".into(),
                        name: "Interview Stereo".into(),
                        media_id: "m-stereo".into(),
                        media_path: "/Media/Interview.mp4".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    name: "Intervju".into(),
                    kind: TrackKind::Audio,
                    enabled: true,
                    muted: false,
                    solo: false,
                    locked: false,
                    audio_channels: 2,
                    output_bus_id: Some("bus-1".into()),
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "ca1".into(),
                        name: "Interview Stereo".into(),
                        media_id: "m-stereo".into(),
                        media_path: "/Media/Interview.mp4".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 200,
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
                // Simulate Premiere 8-channel adaptive broadcast Master + Submix buses
                audio_buses: vec![
                    AudioBus {
                        id: "bus-0".into(),
                        name: "Master".into(),
                        channels: 8,
                        is_main: true,
                        parent_bus_id: None,
                    },
                    AudioBus {
                        id: "bus-1".into(),
                        name: "s_Intervju".into(),
                        channels: 8,
                        is_main: false,
                        parent_bus_id: Some("bus-0".into()),
                    },
                ],
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out = std::env::temp_dir().join(format!(
            "aagedal_nle_resolve_50p_playback_audio_{}.drp",
            uuid::Uuid::new_v4()
        ));
        write_drp_file(&project, &out, &ConversionOptions::default()).expect("write drp");

        // 1. Verify SetupBA sets both f15 (Timeline frame rate = 50) and f248 (Playback frame rate = 50.0 f32le)
        let file = std::fs::File::open(&out).expect("open drp");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut project_xml = String::new();
        std::io::Read::read_to_string(
            &mut zip.by_name("project.xml").expect("project.xml"),
            &mut project_xml,
        )
        .expect("read project.xml");
        let cfg_pos = project_xml.find("<SM_Config").expect("SM_Config");
        let fb_start = project_xml[cfg_pos..]
            .find("<FieldsBlob>")
            .expect("FieldsBlob start")
            + cfg_pos
            + "<FieldsBlob>".len();
        let fb_end = project_xml[fb_start..]
            .find("</FieldsBlob>")
            .expect("FieldsBlob end")
            + fb_start;
        let sm_fields = binary::decode_keyed_fields(
            &binary::hex_decode(&project_xml[fb_start..fb_end]).expect("hex"),
        )
        .expect("keyed fields");
        let setup_wrapped = sm_fields
            .iter()
            .find(|(k, _, _)| k == "SetupBA")
            .map(|(_, _, v)| v.as_slice())
            .expect("SetupBA");
        let setup_proto = binary::decode_wrapper_bytes(setup_wrapped).expect("unwrap SetupBA");
        let parsed = binary::decode_protobuf(&setup_proto).expect("decode SetupBA proto");
        let f15 = parsed
            .iter()
            .find(|f| f.number == 15)
            .and_then(|f| match f.value {
                binary::ProtoValue::Varint(v) => Some(v),
                _ => None,
            });
        let f248 = parsed
            .iter()
            .find(|f| f.number == 248)
            .and_then(|f| match f.value {
                binary::ProtoValue::Fixed32(b) => Some(f32::from_le_bytes(b)),
                _ => None,
            });
        assert_eq!(f15, Some(100)); // zigzag 50
        assert_eq!(f248, Some(50.0));

        // 2. Verify BtAudioInfo/TracksBA updated ChannelLayout to 2 (Stereo) on the video clip
        let mut mp_xml = String::new();
        std::io::Read::read_to_string(
            &mut zip
                .by_name("MediaPool/Master/MpFolder.xml")
                .expect("MpFolder.xml"),
            &mut mp_xml,
        )
        .expect("read MpFolder.xml");
        let mp_pos = mp_xml.find("Interview.mp4").expect("video clip in pool");
        let tba_start = mp_xml[mp_pos..]
            .find("<TracksBA>")
            .expect("TracksBA start")
            + mp_pos
            + "<TracksBA>".len();
        let tba_end = mp_xml[tba_start..]
            .find("</TracksBA>")
            .expect("TracksBA end")
            + tba_start;
        let phys = binary::decode_keyed_fields(
            &binary::hex_decode(&mp_xml[tba_start..tba_end]).expect("TracksBA hex"),
        )
        .expect("TracksBA keyed");
        let track0 = binary::decode_keyed_fields(&phys[0].2).expect("track 0 keyed");
        let num_ch = track0
            .iter()
            .find(|(k, _, _)| k == "NumChannels")
            .map(|(_, _, v)| u32::from_be_bytes(v[..4].try_into().unwrap()));
        let ch_layout = track0
            .iter()
            .find(|(k, _, _)| k == "ChannelLayout")
            .map(|(_, _, v)| u32::from_be_bytes(v[..4].try_into().unwrap()));
        assert_eq!(num_ch, Some(2));
        assert_eq!(ch_layout, Some(2));

        // 2b. Verify Sm2MpVideoClip FieldsBlob f1.f1.f5 points MediaRef at actual BtAudioInfo DbId,
        // updates MediaExtents to full 20.0s (not 2.0s template), sets Type=0 (Stereo), and lists 2 channels.
        let clip_start = mp_xml[..mp_pos]
            .rfind("<Sm2MpVideoClip ")
            .expect("Sm2MpVideoClip start");
        let clip_end = mp_xml[mp_pos..]
            .find("</Sm2MpVideoClip>")
            .expect("Sm2MpVideoClip end")
            + mp_pos;
        let clip_block = &mp_xml[clip_start..clip_end];
        let bai_pos = clip_block.find("<BtAudioInfo DbId=\"").expect("BtAudioInfo");
        let bai_id_start = bai_pos + "<BtAudioInfo DbId=\"".len();
        let bai_id_end = clip_block[bai_id_start..].find('"').unwrap() + bai_id_start;
        let actual_bai_id = &clip_block[bai_id_start..bai_id_end];

        let clip_fb_start = clip_block.find("<FieldsBlob>").unwrap() + "<FieldsBlob>".len();
        let clip_fb_end = clip_block[clip_fb_start..].find("</FieldsBlob>").unwrap() + clip_fb_start;
        let clip_fb_raw = binary::decode_wrapper_hex(&clip_block[clip_fb_start..clip_fb_end])
            .expect("unwrap MP FieldsBlob");
        let top = binary::decode_protobuf(&clip_fb_raw).expect("decode MP proto");
        let f1_bytes = match &top.iter().find(|f| f.number == 1).unwrap().value {
            binary::ProtoValue::Bytes(b) => b.as_slice(),
            _ => panic!("expected f1 bytes"),
        };
        let f1_fields = binary::decode_protobuf(f1_bytes).expect("decode f1");
        let f11_bytes = match &f1_fields.iter().find(|f| f.number == 1).unwrap().value {
            binary::ProtoValue::Bytes(b) => b.as_slice(),
            _ => panic!("expected f1.f1 bytes"),
        };
        let f11_fields = binary::decode_protobuf(f11_bytes).expect("decode f1.f1");
        let f5_bytes = match &f11_fields.iter().find(|f| f.number == 5).unwrap().value {
            binary::ProtoValue::Bytes(b) => b.as_slice(),
            _ => panic!("expected f1.f1.f5 bytes"),
        };
        let f5_outer = binary::decode_keyed_fields(f5_bytes).expect("f5 outer");
        let f5_inner = binary::decode_keyed_fields(&f5_outer[0].2).expect("f5 inner");
        let f5_type = f5_inner
            .iter()
            .find(|(k, _, _)| k == "Type")
            .map(|(_, _, v)| u32::from_be_bytes(v[..4].try_into().unwrap()));
        assert_eq!(f5_type, Some(0)); // Stereo
        let f5_extents = f5_inner
            .iter()
            .find(|(k, _, _)| k == "MediaExtents")
            .map(|(_, _, v)| {
                (
                    f64::from_le_bytes(v[0..8].try_into().unwrap()),
                    f64::from_le_bytes(v[8..16].try_into().unwrap()),
                )
            })
            .expect("MediaExtents");
        assert!((f5_extents.0 - 0.0).abs() < 1e-6);
        assert!((f5_extents.1 - 20.0).abs() < 1e-6); // 500 frames @ 25fps = 20.0s
        let chan_vec_bytes = &f5_inner
            .iter()
            .find(|(k, _, _)| k == "ChannelVecBA")
            .expect("ChannelVecBA")
            .2;
        let chan_vec = binary::decode_keyed_fields(chan_vec_bytes).expect("ChannelVecBA keyed");
        assert_eq!(chan_vec.len(), 2);
        let ch0 = binary::decode_keyed_fields(&chan_vec[0].2).expect("ch0");
        let ch0_ref = binary::decode_utf16be(
            &ch0.iter().find(|(k, _, _)| k == "MediaRef").expect("ch0 MediaRef").2,
        )
        .expect("utf16be");
        assert_eq!(ch0_ref, actual_bai_id);
        let ch1 = binary::decode_keyed_fields(&chan_vec[1].2).expect("ch1");
        let ch1_ref = binary::decode_utf16be(
            &ch1.iter().find(|(k, _, _)| k == "MediaRef").expect("ch1 MediaRef").2,
        )
        .expect("utf16be");
        let ch1_idx = ch1
            .iter()
            .find(|(k, _, _)| k == "ChannelIdx")
            .map(|(_, _, v)| i32::from_be_bytes(v[..4].try_into().unwrap()));
        assert_eq!(ch1_ref, actual_bai_id);
        assert_eq!(ch1_idx, Some(1));

        // 3. Verify Fairlight buses fall back from unverified 8ch (19) to valid Stereo (2)
        let back = read_drp_file(&out).expect("read back drp");
        let _ = std::fs::remove_file(&out);
        assert_eq!(back.sequences[0].audio_buses.len(), 2);
        assert_eq!(back.sequences[0].audio_buses[0].name, "Master");
        assert_eq!(back.sequences[0].audio_buses[0].channels, 2);
        assert_eq!(back.sequences[0].audio_buses[1].name, "s_Intervju");
        assert_eq!(back.sequences[0].audio_buses[1].channels, 2);
    }

    #[test]
    fn encodes_and_decodes_resolve21_proxy_fields_blob_with_qvariant_lists() {
        let orig_path = "/Users/test/Movies/TestVideo/IMG_0151.MOV".to_string();
        let proj = Project {
            name: "Resolve21ProxyTest".into(),
            source_format: NleFormat::PremierePro,
            source_path: None,
            color_config: ColorConfig::default(),
            scale_to_frame_size: true,
            bins: Vec::new(),
            media_assets: vec![MediaAsset {
                id: "a1".into(),
                name: "IMG_0151.MOV".into(),
                path: orig_path.clone(),
                proxy_path: Some(
                    "/Users/test/Movies/ProxyMedia/Users/test/Movies/TestVideo/IMG_0151.mov".into(),
                ),
                media_kind: MediaKind::Video,
                width: 2160,
                height: 3840,
                frame_rate: Rational::new(60, 1),
                duration_frames: 600,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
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
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Seq".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_50,
                start_tc_frame: 0,
                duration_frames: 250,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    name: "V1".into(),
                    kind: TrackKind::Video,
                    enabled: true,
                    muted: false,
                    solo: false,
                    locked: false,
                    audio_channels: 0,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "IMG_0151.MOV".into(),
                        media_id: "a1".into(),
                        media_path: orig_path.clone(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 250,
                        source_in_frame: 0,
                        source_out_frame: 300,
                        source_fps: Rational::new(60, 1),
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
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_proxy_f2_{}.drp",
            uuid::Uuid::new_v4()
        ));
        write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");

        // Verify the emitted Sm2MpVideoClip/FieldsBlob.f2 contains full Resolve 21.2 VIDEO_INFO + AUDIO_TRACKS_EXTENTS + AUDIO_INFO_VEC
        let zip_file = std::fs::File::open(&out).expect("open drp");
        let mut archive = zip::ZipArchive::new(zip_file).expect("zip");
        let mut mp_xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("MediaPool/Master/MpFolder.xml").unwrap(),
            &mut mp_xml,
        )
        .unwrap();
        let clip_pos = mp_xml.find("<Sm2MpVideoClip").expect("Sm2MpVideoClip");
        let fb_start = mp_xml[clip_pos..]
            .find("<FieldsBlob>")
            .expect("FieldsBlob start")
            + clip_pos
            + "<FieldsBlob>".len();
        let fb_end = mp_xml[fb_start..]
            .find("</FieldsBlob>")
            .expect("FieldsBlob end")
            + fb_start;
        let fb_hex = mp_xml[fb_start..fb_end].trim();
        let fb_raw = binary::decode_wrapper_hex(fb_hex).expect("decode wrapper");
        let fb_pb = binary::decode_protobuf(&fb_raw).expect("decode pb");
        let f2_bytes = fb_pb
            .iter()
            .find_map(|f| match (f.number, &f.value) {
                (2, binary::ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            })
            .expect("FieldsBlob.f2");
        let outer_kd = binary::decode_keyed_fields(f2_bytes).expect("decode outer_kd with qtype=9");
        let keys: Vec<&str> = outer_kd.iter().map(|(k, _, _)| k.as_str()).collect();
        assert!(keys.contains(&"VIDEO_INFO"), "missing VIDEO_INFO: {keys:?}");
        assert!(
            keys.contains(&"AUDIO_TRACKS_EXTENTS"),
            "missing AUDIO_TRACKS_EXTENTS: {keys:?}"
        );
        assert!(
            keys.contains(&"AUDIO_INFO_VEC"),
            "missing AUDIO_INFO_VEC: {keys:?}"
        );
        let vi_bytes = &outer_kd
            .iter()
            .find(|(k, _, _)| k == "VIDEO_INFO")
            .unwrap()
            .2;
        let vi_kd = binary::decode_keyed_fields(vi_bytes).expect("decode VIDEO_INFO");
        let db_type = vi_kd
            .iter()
            .find(|(k, _, _)| k == "DbType")
            .map(|(_, _, v)| binary::decode_utf16be(v).unwrap());
        assert_eq!(db_type.as_deref(), Some("BtVideoInfo"));

        // Verify proxy VIDEO_INFO.Clip carries container demuxer (f18=16384 for MOV/MP4) and Time.StartFrame == 0
        let proxy_clip_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Clip").unwrap().2;
        let proxy_clip_raw = binary::decode_wrapper_bytes(proxy_clip_bytes).unwrap();
        let proxy_clip_pb = binary::decode_protobuf(&proxy_clip_raw).unwrap();
        let f18 = proxy_clip_pb.iter().find_map(|f| match (f.number, &f.value) {
            (18, binary::ProtoValue::Varint(v)) => Some(*v),
            _ => None,
        });
        assert_eq!(f18, Some(16384), "MOV/MP4 proxy must set demuxer f18=16384");
        let time_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Time").unwrap().2;
        let time_kd = binary::decode_keyed_fields(time_bytes).unwrap();
        let start_frame_bytes = &time_kd.iter().find(|(k, _, _)| k == "StartFrame").unwrap().2;
        assert_eq!(
            i32::from_be_bytes(start_frame_bytes.as_slice().try_into().unwrap()),
            0,
            "proxy BtVideoTime.StartFrame must be 0"
        );

        // Verify reader roundtrips proxy_path even with qtype=9 QVariantList entries present
        let back = read_drp_file(&out).expect("read back drp");
        let _ = std::fs::remove_file(&out);
        let a_back = back
            .media_assets
            .iter()
            .find(|a| a.path == orig_path)
            .expect("roundtripped asset");
        assert_eq!(
            a_back.proxy_path.as_deref(),
            Some("/Users/test/Movies/ProxyMedia/Users/test/Movies/TestVideo/IMG_0151.mov")
        );
    }

    #[test]
    fn resolves_mp4_and_ts_proxy_demuxers_and_anamorphic_sd_scale_roundtrip() {
        let orig_path = "/Volumes/Offline/Media/clip.mxf".to_string();
        let ts_proxy = "/Users/test/Movies/Proxy Media/clip-proxy.ts".to_string();
        let sd_path = "/Users/test/Movies/Proxy Media/sd_pal_wide.mov".to_string();
        let par_16_9: f64 = 1024.0 / 702.0; // PAL 16:9 widescreen PAR
        let fit_sd = (1920.0_f64 / (720.0 * par_16_9)).min(1080.0 / 576.0);

        let proj = Project {
            name: "ProxyAndAnamorphicSD".into(),
            source_format: NleFormat::PremierePro,
            source_path: None,
            color_config: ColorConfig::default(),
            scale_to_frame_size: false,
            bins: Vec::new(),
            media_assets: vec![
                MediaAsset {
                    id: "a-ts".into(),
                    name: "B005.MXF".into(),
                    path: orig_path.clone(),
                    proxy_path: Some(ts_proxy.clone()),
                    media_kind: MediaKind::Video,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 200,
                    source_tc_frame: 90_000, // 01:00:00:00 — StartFrame must still be 0!
                    source_tc_string: "01:00:00:00".into(),
                    audio_channels: 2,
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
                },
                MediaAsset {
                    id: "a-sd".into(),
                    name: "sd_pal_wide.mov".into(),
                    path: sd_path.clone(),
                    proxy_path: None,
                    media_kind: MediaKind::Video,
                    width: 720,
                    height: 576,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 150,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    color_space: None,
                    video_codec: None,
                    audio_codec: None,
                    alpha_mode: AlphaMode::Default,
                    data_levels: DataLevels::Auto,
                    pixel_aspect_ratio: Some(par_16_9),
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
                            id: "c-ts".into(),
                            name: "B005.MXF".into(),
                            media_id: "a-ts".into(),
                            media_path: orig_path.clone(),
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
                            id: "c-sd".into(),
                            name: "sd_pal_wide.mov".into(),
                            media_id: "a-sd".into(),
                            media_path: sd_path.clone(),
                            media_kind: MediaKind::Video,
                            start_frame: 100,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: Rational::FPS_25,
                            source_width: 720,
                            source_height: 576,
                            motion: MotionTransform {
                                // Equivalent to Premiere ScaleToFramePolicy=1 + Motion Scale 104%
                                scale: 104.0 * fit_sd,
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
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_proxy_ts_sd_{}.drp",
            uuid::Uuid::new_v4()
        ));
        write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");

        // Inspect TS proxy FieldsBlob.f2 for f5="HDMV", f18=16398, StartFrame=0, Timecode="01:00:00:00"
        let zip_file = std::fs::File::open(&out).expect("open drp");
        let mut archive = zip::ZipArchive::new(zip_file).expect("zip");
        let mut mp_xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("MediaPool/Master/MpFolder.xml").unwrap(),
            &mut mp_xml,
        )
        .unwrap();
        let mut checked_ts = false;
        let mut search_from = 0usize;
        while let Some(rel) = mp_xml[search_from..].find("<Sm2MpVideoClip") {
            let start = search_from + rel;
            let end = mp_xml[start..].find("</Sm2MpVideoClip>").unwrap() + start;
            let chunk = &mp_xml[start..end];
            if chunk.contains("clip.mxf") {
                let fb_s = chunk.find("<FieldsBlob>").unwrap() + "<FieldsBlob>".len();
                let fb_e = chunk[fb_s..].find("</FieldsBlob>").unwrap() + fb_s;
                let fb_raw = binary::decode_wrapper_hex(chunk[fb_s..fb_e].trim()).unwrap();
                let fb_pb = binary::decode_protobuf(&fb_raw).unwrap();
                let f2 = fb_pb
                    .iter()
                    .find_map(|f| match (f.number, &f.value) {
                        (2, binary::ProtoValue::Bytes(b)) => Some(b.as_slice()),
                        _ => None,
                    })
                    .unwrap();
                let outer_kd = binary::decode_keyed_fields(f2).unwrap();
                let vi_bytes = &outer_kd.iter().find(|(k, _, _)| k == "VIDEO_INFO").unwrap().2;
                let vi_kd = binary::decode_keyed_fields(vi_bytes).unwrap();
                let clip_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Clip").unwrap().2;
                let clip_pb =
                    binary::decode_protobuf(&binary::decode_wrapper_bytes(clip_bytes).unwrap())
                        .unwrap();
                let f5 = clip_pb.iter().find_map(|f| match (f.number, &f.value) {
                    (5, binary::ProtoValue::Bytes(b)) => Some(String::from_utf8_lossy(b).into_owned()),
                    _ => None,
                });
                let f18 = clip_pb.iter().find_map(|f| match (f.number, &f.value) {
                    (18, binary::ProtoValue::Varint(v)) => Some(*v),
                    _ => None,
                });
                assert_eq!(f5.as_deref(), Some("HDMV"));
                assert_eq!(f18, Some(16398));

                let time_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Time").unwrap().2;
                let time_kd = binary::decode_keyed_fields(time_bytes).unwrap();
                let sf = &time_kd.iter().find(|(k, _, _)| k == "StartFrame").unwrap().2;
                assert_eq!(i32::from_be_bytes(sf.as_slice().try_into().unwrap()), 0);
                let tc = time_kd
                    .iter()
                    .find(|(k, _, _)| k == "Timecode")
                    .map(|(_, _, v)| binary::decode_utf16be(v).unwrap());
                assert_eq!(tc.as_deref(), Some("01:00:00:00"));
                checked_ts = true;
            }
            search_from = end;
        }
        assert!(checked_ts, "expected to verify TS proxy clip");

        // Verify SD PAL 16:9 clip roundtrips PAR and fitted scale accurately (not shrunk to 0.55x!)
        let back = read_drp_file(&out).expect("read back drp");
        let _ = std::fs::remove_file(&out);
        let sd_asset = back
            .media_assets
            .iter()
            .find(|a| a.path == sd_path)
            .expect("sd asset");
        assert!(
            (sd_asset.pixel_aspect_ratio.unwrap() - par_16_9).abs() < 1e-3,
            "expected PAR ~1.4587, got {:?}",
            sd_asset.pixel_aspect_ratio
        );
        let sd_clip = &back.sequences[0].video_tracks[0].clips[1];
        assert!(
            (sd_clip.motion.scale - 104.0 * fit_sd).abs() < 0.2,
            "expected canonical scale ~{}, got {}",
            104.0 * fit_sd,
            sd_clip.motion.scale
        );
    }

    #[test]
    fn preserves_wav_mp3_demuxers_4ch_multimono_tracks_and_mono_on_stereo_track() {
        use std::io::Read;
        let mov_path = "/Media/Archive4Ch.mov".to_string();
        let mp4_path = "/Media/Interview.mp4".to_string();
        let wav_path = "/Media/Speak.wav".to_string();
        let mp3_path = "/Media/Sfx.mp3".to_string();

        let proj = Project {
            name: "AudioRoutingResolve".into(),
            source_format: NleFormat::PremierePro,
            source_path: None,
            color_config: ColorConfig::default(),
            scale_to_frame_size: false,
            bins: Vec::new(),
            media_assets: vec![
                MediaAsset {
                    id: "a-4ch".into(),
                    name: "Archive4Ch.mov".into(),
                    path: mov_path.clone(),
                    proxy_path: None,
                    audio_stream_channels: vec![1, 1, 1, 1],
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 720,
                    height: 576,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 250,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 4,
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
                MediaAsset {
                    id: "a-mp4".into(),
                    name: "Interview.mp4".into(),
                    path: mp4_path.clone(),
                    proxy_path: None,
                    audio_stream_channels: vec![2],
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
                    video_codec: Some("avc1".into()),
                    audio_codec: Some("AAC".into()),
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
                    id: "a-wav".into(),
                    name: "Speak.wav".into(),
                    path: wav_path.clone(),
                    proxy_path: None,
                    audio_stream_channels: vec![1],
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Audio,
                    width: 0,
                    height: 0,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 250,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 1,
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
                MediaAsset {
                    id: "a-mp3".into(),
                    name: "Sfx.mp3".into(),
                    path: mp3_path.clone(),
                    proxy_path: None,
                    audio_stream_channels: vec![2],
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Audio,
                    width: 0,
                    height: 0,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 100,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    color_space: None,
                    video_codec: None,
                    audio_codec: Some("MP3".into()),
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
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 400,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: Vec::new(),
                audio_tracks: vec![
                    Track {
                        index: 1,
                        kind: TrackKind::Audio,
                        name: "StereoMix".into(),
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
                                id: "c-4ch".into(),
                                name: "Archive4Ch.mov".into(),
                                media_id: "a-4ch".into(),
                                media_path: mov_path.clone(),
                                media_kind: MediaKind::Audio,
                                start_frame: 0,
                                end_frame: 100,
                                source_in_frame: 0,
                                source_out_frame: 100,
                                source_fps: Rational::FPS_25,
                                audio_channel: 3,
                                audio_source_channels: vec![(3, 1), (4, 1)],
                                ..Clip::default()
                            },
                            Clip {
                                id: "c-mono".into(),
                                name: "Interview.mp4".into(),
                                media_id: "a-mp4".into(),
                                media_path: mp4_path.clone(),
                                media_kind: MediaKind::Audio,
                                start_frame: 100,
                                end_frame: 200,
                                source_in_frame: 0,
                                source_out_frame: 100,
                                source_fps: Rational::FPS_25,
                                audio_channel: 2,
                                audio_source_channels: vec![(1, 2)],
                                ..Clip::default()
                            },
                            Clip {
                                id: "c-mp3".into(),
                                name: "Sfx.mp3".into(),
                                media_id: "a-mp3".into(),
                                media_path: mp3_path.clone(),
                                media_kind: MediaKind::Audio,
                                start_frame: 200,
                                end_frame: 250,
                                source_in_frame: 0,
                                source_out_frame: 50,
                                source_fps: Rational::FPS_25,
                                audio_channel: 1,
                                audio_source_channels: vec![(1, 1), (1, 2)],
                                ..Clip::default()
                            },
                        ],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                    Track {
                        index: 2,
                        kind: TrackKind::Audio,
                        name: "Speak".into(),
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
                            id: "c-wav".into(),
                            name: "Speak.wav".into(),
                            media_id: "a-wav".into(),
                            media_path: wav_path.clone(),
                            media_kind: MediaKind::Audio,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: Rational::FPS_25,
                            audio_channel: 1,
                            audio_source_channels: vec![(1, 1)],
                            ..Clip::default()
                        }],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                ],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_audio_routing_{}.drp",
            std::process::id()
        ));
        write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");

        // Verify raw container demuxer IDs (`f18`: WAV=32768, MP3=32776) and 4-track `TracksBA`
        let file = std::fs::File::open(&out).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut mp_xml = String::new();
        archive
            .by_name("MediaPool/Master/MpFolder.xml")
            .unwrap()
            .read_to_string(&mut mp_xml)
            .unwrap();
        let mut saw_wav_f18 = false;
        let mut saw_mp3_f18 = false;
        for tag in ["Sm2MpAudioClip", "Sm2MpVideoClip"] {
            let open = format!("<{tag}");
            let close = format!("</{tag}>");
            let mut pos = 0;
            while let Some(rel) = mp_xml[pos..].find(&open) {
                let s = pos + rel;
                let e = mp_xml[s..].find(&close).unwrap() + s + close.len();
                let block = &mp_xml[s..e];
                if block.contains("<Name>Speak.wav</Name>") || block.contains("<Name>Sfx.mp3</Name>")
                {
                    let cs = block.find("<Clip>").unwrap() + 6;
                    let ce = block[cs..].find("</Clip>").unwrap() + cs;
                    let pb = binary::decode_protobuf(
                        &binary::decode_wrapper_hex(&block[cs..ce]).unwrap(),
                    )
                    .unwrap();
                    let f18 = pb.iter().find_map(|f| match (f.number, &f.value) {
                        (18, binary::ProtoValue::Varint(v)) => Some(*v),
                        _ => None,
                    });
                    if block.contains("<Name>Speak.wav</Name>") {
                        assert_eq!(f18, Some(32768), "WAV must preserve demuxer ID 32768");
                        saw_wav_f18 = true;
                    } else {
                        assert_eq!(f18, Some(32776), "MP3 must preserve demuxer ID 32776");
                        saw_mp3_f18 = true;
                    }
                }
                pos = e;
            }
        }
        assert!(saw_wav_f18 && saw_mp3_f18);

        // Verify roundtrip preserves 4x mono streams and exact VirtualAudioTrackBA routing
        let back = read_drp_file(&out).expect("read back drp");
        let _ = std::fs::remove_file(&out);
        let a4 = back
            .media_assets
            .iter()
            .find(|a| a.path == mov_path)
            .expect("4ch asset");
        assert_eq!(a4.audio_stream_channels, vec![1, 1, 1, 1]);
        assert_eq!(a4.audio_channels, 4);
        let aw = back
            .media_assets
            .iter()
            .find(|a| a.path == wav_path)
            .expect("wav asset");
        assert_eq!(aw.audio_stream_channels, vec![1]);
        assert_eq!(aw.audio_channels, 1);

        let st_clips = &back.sequences[0].audio_tracks[0].clips;
        assert_eq!(st_clips[0].audio_source_channels, vec![(3, 1), (4, 1)]);
        assert_eq!(st_clips[1].audio_source_channels, vec![(1, 2)]);
        assert_eq!(st_clips[2].audio_source_channels, vec![(1, 1), (1, 2)]);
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
    fn roundtrips_resolve_pitch_varint_cents_and_project_color_config() {
        let mut proj = Project {
            name: "PitchAndColorConfig".into(),
            source_format: NleFormat::DaVinciResolve,
            color_config: ColorConfig {
                working_space: Some("ACEScct".into()),
                output_space: Some("Rec. 709".into()),
            },
            media_assets: vec![MediaAsset {
                id: "a1".into(),
                name: "Voice.wav".into(),
                path: "/Volumes/Media/Voice.wav".into(),
                proxy_path: None,
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48000,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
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
                video_tracks: Vec::new(),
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
                        id: "c1".into(),
                        name: "Voice.wav".into(),
                        media_id: "a1".into(),
                        media_path: "/Volumes/Media/Voice.wav".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        pitch_semitones: 3.26,
                        ..Clip::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Project::default()
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_pitch_color_{}.drp",
            std::process::id()
        ));
        write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write acescct drp");
        let reread = read_drp_file(&out).expect("read acescct drp");
        let _ = std::fs::remove_file(&out);
        assert_eq!(reread.color_config.working_space.as_deref(), Some("ACEScct"));
        assert!((reread.sequences[0].audio_tracks[0].clips[0].pitch_semitones - 3.26).abs() < 1e-3);

        // Also verify HLG preset round-trips cleanly
        proj.color_config = ColorConfig {
            working_space: Some("BT.2100 HLG".into()),
            output_space: Some("BT.2100 HLG".into()),
        };
        let out_hlg = std::env::temp_dir().join(format!(
            "nle_resolve_hlg_color_{}.drp",
            std::process::id()
        ));
        write_drp_file(&proj, &out_hlg, &ConversionOptions::default()).expect("write hlg drp");
        let reread_hlg = read_drp_file(&out_hlg).expect("read hlg drp");
        let _ = std::fs::remove_file(&out_hlg);
        assert_eq!(
            reread_hlg.color_config.working_space.as_deref(),
            Some("BT.2100 HLG")
        );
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

    #[test]
    fn resolve_still_image_mask_kfs_adaptive_audio_left_title_and_non_drp_zip() {
        let fps = Rational::FPS_25;
        let still_asset = MediaAsset {
            id: "still-1".into(),
            name: "photo.png".into(),
            path: "/media/photo.png".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Image,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 1,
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
        };
        let audio_asset = MediaAsset {
            id: "aud-4ch".into(),
            name: "quad.wav".into(),
            path: "/media/quad.wav".into(),
            proxy_path: None,
            audio_stream_channels: vec![4],
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Audio,
            width: 0,
            height: 0,
            frame_rate: fps,
            duration_frames: 250,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 4,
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
        };

        let mut still_clip = Clip {
            id: "c-still".into(),
            name: "photo.png".into(),
            media_id: "still-1".into(),
            media_path: "/media/photo.png".into(),
            media_kind: MediaKind::Image,
            source_kind: ClipSourceKind::Media,
            start_frame: 0,
            end_frame: 100,
            source_in_frame: 0,
            source_out_frame: 100,
            source_fps: fps,
            source_width: 1920,
            source_height: 1080,
            speed_percent: 100.0,
            enabled: true,
            opacity: 100.0,
            ..Default::default()
        };
        still_clip.lumetri_effects.push(LumetriData {
            exposure: Some(0.5),
            masks: vec![MaskLayer {
                name: "Circle Window".into(),
                blend_mode: MaskBlendMode::Add,
                inverted: false,
                enabled: true,
                opacity: 100.0,
                feather: 0.05,
                expansion: 0.0,
                geometry: MaskGeometry::Ellipse {
                    center_x: 0.5,
                    center_y: 0.5,
                    radius_x: 0.2,
                    radius_y: 0.2,
                    rotation_deg: 0.0,
                },
                keyframes: vec![
                    MaskKeyframe {
                        time_sec: 0.0,
                        center_x: 0.5,
                        center_y: 0.5,
                        radius_x: 0.2,
                        radius_y: 0.2,
                        rotation_deg: 0.0,
                        feather: Some(0.05),
                        homography: None,
                    },
                    MaskKeyframe {
                        time_sec: 2.0,
                        center_x: 0.6,
                        center_y: 0.5,
                        radius_x: 0.2,
                        radius_y: 0.2,
                        rotation_deg: 0.0,
                        feather: Some(0.05),
                        homography: None,
                    },
                ],
            }],
            ..Default::default()
        });

        let left_title = Clip {
            id: "c-title".into(),
            name: "LeftTitle".into(),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::Title,
            start_frame: 100,
            end_frame: 150,
            source_in_frame: 0,
            source_out_frame: 50,
            source_fps: fps,
            source_width: 1920,
            source_height: 1080,
            enabled: true,
            opacity: 100.0,
            title_data: Some(TitleData {
                text: "Left Aligned".into(),
                kind: TitleKind::Basic,
                style: TextStyle {
                    alignment: TextAlignment::Left,
                    ..Default::default()
                },
            }),
            ..Default::default()
        };

        let proj = Project {
            name: "Resolve_Fixes".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![still_asset, audio_asset],
            sequences: vec![Sequence {
                id: "seq-fix".into(),
                name: "SeqFix".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: fps,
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
                    clips: vec![still_clip, left_title],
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
                    audio_channels: 4, // Adaptive 4ch track
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "c-aud".into(),
                        name: "quad.wav".into(),
                        media_id: "aud-4ch".into(),
                        media_path: "/media/quad.wav".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: fps,
                        enabled: true,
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
            ..Project::default()
        };

        let out = std::env::temp_dir().join(format!("nle_resolve_fixes_{}.drp", std::process::id()));
        write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");
        let rt = read_drp_file(&out).expect("read drp");
        let _ = std::fs::remove_file(&out);

        // 1. Still image round-trips as MediaKind::Image @ 100% speed, and mask keyframes aren't shifted by +86400f
        let rt_still = &rt.sequences[0].video_tracks[0].clips[0];
        assert_eq!(rt_still.media_kind, MediaKind::Image);
        assert!((rt_still.speed_percent - 100.0).abs() < 1e-3);
        let kfs = &rt_still.lumetri_effects[0].masks[0].keyframes;
        assert!(kfs.len() >= 2);
        assert!(kfs[0].time_sec < 0.1, "expected t0 near 0s, got {}", kfs[0].time_sec);
        assert!(
            (kfs[1].time_sec - 2.0).abs() < 0.1,
            "expected t1 near 2.0s, got {}",
            kfs[1].time_sec
        );

        // 2. Left-aligned Basic title routes through Fusion Text+ and keeps Left alignment
        let rt_title = &rt.sequences[0].video_tracks[0].clips[1];
        assert_eq!(
            rt_title.title_data.as_ref().unwrap().style.alignment,
            TextAlignment::Left
        );

        // 3. Adaptive 4ch track preserves audio_channels == 4
        assert_eq!(rt.sequences[0].audio_tracks[0].audio_channels, 4);

        // 4. Non-DRP ZIP is rejected cleanly
        let bogus_zip =
            std::env::temp_dir().join(format!("nle_resolve_not_drp_{}.drp", std::process::id()));
        {
            let f = std::fs::File::create(&bogus_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("hello.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zw, b"not a resolve project").unwrap();
            zw.finish().unwrap();
        }
        assert!(read_drp_file(&bogus_zip).is_err());
        let _ = std::fs::remove_file(&bogus_zip);
    }

    #[test]
    fn resolve_empty_timeline_graded_title_bezier_keyframes_and_curve_window_kfs() {
        use nle_core::*;
        use std::collections::BTreeMap;

        let fps = Rational::FPS_24;
        // 1. Empty timeline (0 tracks) with custom resolution, fps, start TC, and name
        let empty_seq = Sequence {
            id: "empty-1".into(),
            name: "MarkersOnlyEmpty".into(),
            kind: SequenceKind::Timeline,
            width: 3840,
            height: 2160,
            frame_rate: fps,
            duration_frames: 0,
            start_tc_frame: 86_400,
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        // 2. Basic centered Title carrying a Lumetri grade with a manually-keyframed Bezier mask
        let bezier_mask = MaskLayer {
            name: "AnimBezier".into(),
            blend_mode: MaskBlendMode::Add,
            inverted: false,
            enabled: true,
            opacity: 100.0,
            feather: 0.02,
            expansion: 0.0,
            geometry: MaskGeometry::Bezier {
                vertices: vec![
                    BezierVertex {
                        x: 0.3,
                        y: 0.3,
                        in_x: 0.3,
                        in_y: 0.3,
                        out_x: 0.3,
                        out_y: 0.3,
                        smooth: false,
                    },
                    BezierVertex {
                        x: 0.7,
                        y: 0.3,
                        in_x: 0.7,
                        in_y: 0.3,
                        out_x: 0.7,
                        out_y: 0.3,
                        smooth: false,
                    },
                    BezierVertex {
                        x: 0.7,
                        y: 0.7,
                        in_x: 0.7,
                        in_y: 0.7,
                        out_x: 0.7,
                        out_y: 0.7,
                        smooth: false,
                    },
                    BezierVertex {
                        x: 0.3,
                        y: 0.7,
                        in_x: 0.3,
                        in_y: 0.7,
                        out_x: 0.3,
                        out_y: 0.7,
                        smooth: false,
                    },
                ],
                closed: true,
            },
            keyframes: vec![
                MaskKeyframe {
                    time_sec: 0.0,
                    center_x: 0.5,
                    center_y: 0.5,
                    radius_x: 0.2,
                    radius_y: 0.2,
                    rotation_deg: 0.0,
                    feather: Some(0.02),
                    homography: None,
                },
                MaskKeyframe {
                    time_sec: 2.0,
                    center_x: 0.65,
                    center_y: 0.55,
                    radius_x: 0.2,
                    radius_y: 0.2,
                    rotation_deg: 0.0,
                    feather: Some(0.02),
                    homography: None,
                },
            ],
        };

        let title_seq = Sequence {
            id: "title-seq".into(),
            name: "GradedTitleSeq".into(),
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
                clips: vec![Clip {
                    id: "t1".into(),
                    name: "Graded Title".into(),
                    source_kind: ClipSourceKind::Title,
                    title_data: Some(TitleData {
                        text: "Hello Grade".into(),
                        kind: TitleKind::Basic,
                        style: Default::default(),
                    }),
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    lumetri_effects: vec![LumetriData {
                        exposure: Some(0.75),
                        masks: vec![bezier_mask],
                        ..Default::default()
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
        };

        let proj = Project {
            name: "ResolveReviewFixes".into(),
            source_format: NleFormat::DaVinciResolve,
            sequences: vec![empty_seq, title_seq],
            ..Project::default()
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_review_fixes_{}.drp",
            std::process::id()
        ));
        write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");
        let rt = read_drp_file(&out).expect("read drp");
        let _ = std::fs::remove_file(&out);

        let rt_empty = rt
            .sequences
            .iter()
            .find(|s| s.name == "MarkersOnlyEmpty")
            .expect("empty timeline metadata should roundtrip via SeqRef");
        assert_eq!(rt_empty.width, 3840);
        assert_eq!(rt_empty.height, 2160);
        assert_eq!(rt_empty.frame_rate, Rational::FPS_24);
        assert_eq!(rt_empty.start_tc_frame, 86_400);

        let rt_title_seq = rt
            .sequences
            .iter()
            .find(|s| s.name == "GradedTitleSeq")
            .expect("title sequence");
        let rt_title = &rt_title_seq.video_tracks[0].clips[0];
        assert!(
            !rt_title.lumetri_effects.is_empty(),
            "Title clip should preserve Lumetri color grade via Fusion Title"
        );
        assert!(
            rt_title.lumetri_effects[0].masks[0].keyframes.len() >= 2,
            "Bezier mask manual keyframes should roundtrip through DRX"
        );
    }

    #[test]
    fn writer_skips_solid_color_and_falls_back_to_matched_asset_path() {
        let fps = Rational::FPS_25;
        let asset = MediaAsset {
            id: "asset-1".into(),
            name: "ShotA.mov".into(),
            path: "/Volumes/Media/ShotA.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 200,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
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
        let seq = Sequence {
            id: "seq-solid-path".into(),
            name: "SolidAndPath".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 100,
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
                clips: vec![
                    Clip {
                        id: "c-solid".into(),
                        name: "Red Matte".into(),
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(nle_core::SolidColorData {
                            color_rgb: [0xAD, 0x1A, 0x1A],
                            alpha: 1.0,
                        }),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
                        ..Default::default()
                    },
                    Clip {
                        id: "c-media-by-id".into(),
                        name: "ShotA.mov".into(),
                        media_id: "asset-1".into(),
                        media_path: String::new(), // empty: must fall back to matched_asset.path
                        source_kind: ClipSourceKind::Media,
                        media_kind: MediaKind::Video,
                        start_frame: 50,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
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
        };
        let proj = Project {
            name: "SolidAndPathFallback".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![asset],
            sequences: vec![seq],
            ..Project::default()
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_solid_and_path_{}.drp",
            std::process::id()
        ));
        let rep = write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");
        assert!(
            !rep.messages
                .iter()
                .any(|m| m.code == "SOLID_COLOR_UNSUPPORTED"),
            "SolidColor should now synthesize a native Resolve Solid Color generator"
        );
        let rt = read_drp_file(&out).expect("read drp");
        let _ = std::fs::remove_file(&out);

        assert!(
            !rt.media_assets.iter().any(|a| a.path.contains("Red Matte")),
            "SolidColor must not create bogus MediaPool asset"
        );
        assert_eq!(rt.sequences[0].video_tracks[0].clips.len(), 2);
        let rt_solid = &rt.sequences[0].video_tracks[0].clips[0];
        assert_eq!(rt_solid.source_kind, ClipSourceKind::SolidColor);
        assert_eq!(
            rt_solid.solid_color.map(|c| c.color_rgb),
            Some([0xAD, 0x1A, 0x1A])
        );
        assert_eq!(
            rt.sequences[0].video_tracks[0].clips[1].media_path,
            "/Volumes/Media/ShotA.mov"
        );
    }

    #[test]
    fn roundtrips_resolve_extended_metadata_enums_colors_and_media_only_drp() {
        use nle_core::CustomMetadataType;

        let asset = MediaAsset {
            id: "a1".into(),
            name: "Shot_A.mov".into(),
            path: "/Volumes/Media/Shot_A.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            color_space: None,
            video_codec: Some("hvc1".into()),
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: Some("BE.Prefs.LabelColors.13".into()),
            label_preset_index: Some(13), // Orange
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::from([
                ("Description".into(), "Wide shot".into()),
                ("Log Note".into(), "Check boom shadow".into()),
                ("Hide".into(), "true".into()),
                ("Roll/Card".into(), "A001".into()),
                ("Reel Number".into(), "4".into()),
                ("Clip Number".into(), "214".into()),
                ("Episode #".into(), "24".into()),
                ("Episode Name".into(), "James Farm".into()),
                ("Unit Name".into(), "B-team".into()),
                ("Rating".into(), "4".into()),
                ("Lens Number".into(), "Lens #3".into()),
                ("Lens Notes".into(), "Anamorphic".into()),
                ("PAR Notes".into(), "PAR notes".into()),
                ("Gamma Notes".into(), "Gamma note".into()),
                ("Color Space Notes".into(), "Rec709".into()),
                ("Colorist Notes".into(), "Warm shadows".into()),
            ]),
            custom_metadata: BTreeMap::from([
                ("Custom_Integer_Property".into(), "17".into()),
                ("Custom_Real_Property".into(), "0.58".into()),
                ("Custom_Boolean_Property".into(), "true".into()),
                ("Custom_Text_Property".into(), "Testing".into()),
            ]),
        };
        let bin = ProjectBin {
            id: "b1".into(),
            name: "Camera_A".into(),
            parent_id: None,
            media_paths: vec!["/Volumes/Media/Shot_A.mov".into()],
            sequence_ids: Vec::new(),
            label_name: Some("FOLDER_COLOR_BLUE".into()),
            label_preset_index: Some(5),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        };
        let proj = Project {
            name: "ResolveMediaOnlyMeta".into(),
            source_format: NleFormat::DaVinciResolve,
            bins: vec![bin],
            media_assets: vec![asset],
            sequences: Vec::new(), // 0-sequence media-only logging project
            ..Project::default()
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_extended_meta_{}.drp",
            std::process::id()
        ));
        let rep = write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");
        assert_eq!(rep.sequences_converted, 0);
        let rt = read_drp_file(&out).expect("read drp");
        let _ = std::fs::remove_file(&out);

        assert_eq!(
            rt.custom_metadata_types.get("Custom_Integer_Property"),
            Some(&CustomMetadataType::Integer)
        );
        assert_eq!(
            rt.custom_metadata_types.get("Custom_Real_Property"),
            Some(&CustomMetadataType::Real)
        );
        assert_eq!(
            rt.custom_metadata_types.get("Custom_Boolean_Property"),
            Some(&CustomMetadataType::Boolean)
        );
        let rt_bin = rt.bins.iter().find(|b| b.name == "Camera_A").expect("bin");
        assert_eq!(rt_bin.label_name.as_deref(), Some("FOLDER_COLOR_BLUE"));
        assert_eq!(rt_bin.label_preset_index, Some(5));

        let rt_asset = rt
            .media_assets
            .iter()
            .find(|a| a.path == "/Volumes/Media/Shot_A.mov")
            .expect("asset");
        assert_eq!(rt_asset.label_preset_index, Some(13));
        // Log Note must round-trip cleanly without leaving a duplicate Comments entry
        assert_eq!(
            rt_asset.metadata.get("Log Note").map(String::as_str),
            Some("Check boom shadow")
        );
        assert_eq!(rt_asset.metadata.get("Comments"), None);
        for (k, v) in [
            ("Description", "Wide shot"),
            ("Hide", "true"),
            ("Roll/Card", "A001"),
            ("Reel Number", "4"),
            ("Clip Number", "214"),
            ("Episode #", "24"),
            ("Episode Name", "James Farm"),
            ("Unit Name", "B-team"),
            ("Rating", "4"),
            ("Lens Number", "Lens #3"),
            ("Lens Notes", "Anamorphic"),
            ("PAR Notes", "PAR notes"),
            ("Gamma Notes", "Gamma note"),
            ("Color Space Notes", "Rec709"),
            ("Colorist Notes", "Warm shadows"),
        ] {
            assert_eq!(
                rt_asset.metadata.get(k).map(String::as_str),
                Some(v),
                "metadata key {k} mismatch"
            );
        }
    }

    #[test]
    fn roundtrips_resolve_source_clip_markers_keywords_colors_and_mark_in_out() {
        let project = Project {
            name: "ResolveSourceMarkers".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![MediaAsset {
                id: "mp-sm-1".into(),
                name: "Interview.mov".into(),
                path: "/Volumes/Media/Interview.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 2500,
                source_tc_frame: 90_000,
                source_tc_string: "01:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: Some("hvc1".into()),
                audio_codec: Some("Linear PCM".into()),
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: Some("BE.Prefs.LabelColors.13".into()),
                label_preset_index: Some(13),
                mark_in: Some(120),
                mark_out: Some(640),
                markers: vec![
                    Marker {
                        frame: 120,
                        duration_frames: 350,
                        name: "Duration Marker".into(),
                        comment: "Overlaps next marker".into(),
                        color: "Pink".into(),
                        scope: MarkerScope::Clip,
                        keywords: vec!["hero".into(), "interview".into()],
                        ..Default::default()
                    },
                    Marker {
                        frame: 260,
                        duration_frames: 1,
                        name: "Orange Mapped To Sand".into(),
                        comment: "Check framing".into(),
                        color: "Orange".into(),
                        scope: MarkerScope::Clip,
                        keywords: vec!["framing".into()],
                        ..Default::default()
                    },
                    Marker {
                        frame: 500,
                        duration_frames: 1,
                        name: "White Mapped To Cream".into(),
                        comment: String::new(),
                        color: "White".into(),
                        scope: MarkerScope::Clip,
                        ..Default::default()
                    },
                ],
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: Vec::new(),
            ..Default::default()
        };

        let out = std::env::temp_dir().join(format!(
            "nle_resolve_src_markers_{}.drp",
            std::process::id()
        ));
        let opts = ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            include_unused_media: true,
            include_markers: true,
            include_clip_colors: true,
            ..Default::default()
        };
        ResolveWriter
            .write_file(&project, &out, &opts)
            .expect("write drp with source clip markers");
        let rt = ResolveReader
            .read_file(&out)
            .expect("read drp with source clip markers");
        let _ = std::fs::remove_file(&out);

        let a = rt
            .media_assets
            .iter()
            .find(|a| a.path == "/Volumes/Media/Interview.mov")
            .expect("asset");
        assert_eq!(a.label_preset_index, Some(13));
        assert_eq!(a.mark_in, Some(120));
        assert_eq!(a.mark_out, Some(640));
        assert_eq!(a.markers.len(), 3);
        assert_eq!(a.markers[0].frame, 120);
        assert_eq!(a.markers[0].duration_frames, 350);
        assert_eq!(a.markers[0].color, "Pink");
        assert_eq!(a.markers[0].keywords, vec!["hero", "interview"]);
        assert_eq!(a.markers[1].frame, 260);
        assert_eq!(a.markers[1].color, "Sand");
        assert_eq!(a.markers[1].keywords, vec!["framing"]);
        assert_eq!(a.markers[2].frame, 500);
        assert_eq!(a.markers[2].color, "Cream");
    }

    #[test]
    fn roundtrips_sub_source_frame_j_cut_ticks_without_av_drift() {
        // 25fps media placed in a 50fps timeline with a 3-frame (odd) J-cut:
        // Video starts at timeline frame 268 with source In = 19 @50fps (9.5 @25fps = 96_526_080_000 ticks)
        // Audio starts at timeline frame 265 with source In = 16 @50fps (8.0 @25fps = 81_285_120_000 ticks)
        // Both share Start - In = 249 @50fps (exact A/V sync).
        let tick_50 = nle_core::ADOBE_TICKS_PER_SECOND / 50; // 5_080_320_000
        let v_in_ticks = 19 * tick_50;
        let v_out_ticks = (19 + 194) * tick_50;
        let a_in_ticks = 16 * tick_50;
        let a_out_ticks = (16 + 134) * tick_50;

        let project = Project {
            name: "MixedRateJCut".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m-25".into(),
                name: "Archive Interview SD".into(),
                path: "/Volumes/Media/archive_sd_pal.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 720,
                height: 576,
                frame_rate: Rational::FPS_25,
                duration_frames: 1467,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: nle_core::AlphaMode::Default,
                data_levels: nle_core::DataLevels::Auto,
                pixel_aspect_ratio: Some(1024.0 / 702.0),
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
                id: "seq-50".into(),
                name: "Timeline50p".into(),
                kind: nle_core::SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_50,
                start_tc_frame: 0,
                duration_frames: 500,
                video_tracks: vec![Track {
                    index: 0,
                    name: "V1".into(),
                    kind: TrackKind::Video,
                    clips: vec![Clip {
                        id: "v-1".into(),
                        name: "Archive Interview SD".into(),
                        media_id: "m-25".into(),
                        media_path: "/Volumes/Media/archive_sd_pal.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 268,
                        end_frame: 268 + 194,
                        source_in_frame: 10, // rounded from 9.5 @25fps
                        source_out_frame: 107,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: Some(v_in_ticks),
                        source_out_ticks: Some(v_out_ticks),
                        source_fps: Rational::FPS_25,
                        source_width: 720,
                        source_height: 576,
                        link_group_id: Some("lg-1".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                audio_tracks: vec![Track {
                    index: 0,
                    name: "A1".into(),
                    kind: TrackKind::Audio,
                    audio_channels: 1,
                    clips: vec![Clip {
                        id: "a-1".into(),
                        name: "Archive Interview SD".into(),
                        media_id: "m-25".into(),
                        media_path: "/Volumes/Media/archive_sd_pal.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 265,
                        end_frame: 265 + 134,
                        source_in_frame: 8,
                        source_out_frame: 75,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: Some(a_in_ticks),
                        source_out_ticks: Some(a_out_ticks),
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        link_group_id: Some("lg-1".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                audio_buses: Vec::new(),
                subtitle_tracks: Vec::new(),
                markers: Vec::new(),
                mark_in: None,
                mark_out: None,
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out = std::env::temp_dir().join("nle_test_mixed_rate_jcut_ticks.drp");
        let opts = ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            ..Default::default()
        };
        ResolveWriter
            .write_file(&project, &out, &opts)
            .expect("write drp");
        let rt = ResolveReader.read_file(&out).expect("read drp");
        let _ = std::fs::remove_file(&out);

        let rseq = &rt.sequences[0];
        let rv = &rseq.video_tracks[0].clips[0];
        let ra = &rseq.audio_tracks[0].clips[0];
        assert_eq!(rv.source_in_ticks, Some(v_in_ticks));
        assert_eq!(rv.source_out_ticks, Some(v_out_ticks));
        assert_eq!(ra.source_in_ticks, Some(a_in_ticks));
        assert_eq!(ra.source_out_ticks, Some(a_out_ticks));
        assert_eq!(
            rv.start_frame * tick_50 - rv.source_in_ticks.unwrap(),
            ra.start_frame * tick_50 - ra.source_in_ticks.unwrap(),
            "linked video and audio clips must stay in exact tick sync across Resolve roundtrip"
        );
    }
}
