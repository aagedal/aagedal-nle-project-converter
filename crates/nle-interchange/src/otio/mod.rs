pub mod reader;
pub mod writer;

pub use reader::{OtioReader, extract_otioz_media, parse_otio_str, read_otio_file};
pub use writer::{OtioWriter, write_otio_file};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;

    #[test]
    fn exports_multiple_timelines_as_serializable_collection_and_roundtrips() {
        let dir = std::env::temp_dir().join("aagedal_otio_multi_seq_test");
        let _ = fs::remove_dir_all(&dir);
        let out = dir.join("multi.otio");

        let mk_seq = |id: &str, name: &str, fps: Rational, clip_name: &str| Sequence {
            id: id.into(),
            name: name.into(),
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
                    id: format!("c-{id}"),
                    name: clip_name.into(),
                    media_id: format!("m-{id}"),
                    media_path: format!("/Media/{clip_name}"),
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
                    source_fps: fps,
                    source_width: 1920,
                    source_height: 1080,
                    speed_percent: 100.0,
                    reversed: false,
                    speed_keyframes: vec![],
                    retime_interpolation: RetimeInterpolation::Default,
                    enabled: true,
                    audio_channel: 0,
                    audio_source_channels: Vec::new(),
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
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let proj = Project {
            name: "Multi".into(),
            source_format: NleFormat::PremierePro,
            sequences: vec![
                mk_seq("s1", "Edit_Main", Rational::FPS_25, "A001.mov"),
                mk_seq("s2", "Edit_Alt", Rational::FPS_24, "B001.mov"),
            ],
            ..Default::default()
        };

        let report = write_otio_file(&proj, &out, &ConversionOptions::default()).unwrap();
        assert_eq!(report.sequences_converted, 2);
        assert_eq!(report.video_clips_converted, 2);
        assert!(
            report
                .messages
                .iter()
                .any(|m| m.code == "OTIO_SERIALIZABLE_COLLECTION" && m.severity == Severity::Info),
            "expected OTIO_SERIALIZABLE_COLLECTION info, got: {:?}",
            report.messages
        );

        let raw = fs::read_to_string(&out).unwrap();
        assert!(raw.contains("\"SerializableCollection.1\""));

        let read_back = read_otio_file(&out).expect("read back multi-timeline .otio");
        assert_eq!(read_back.name, "Multi");
        assert_eq!(read_back.sequences.len(), 2);
        assert_eq!(read_back.sequences[0].name, "Edit_Main");
        assert_eq!(read_back.sequences[0].frame_rate, Rational::FPS_25);
        assert_eq!(
            read_back.sequences[0].video_tracks[0].clips[0].media_path,
            "/Media/A001.mov"
        );
        assert_eq!(read_back.sequences[1].name, "Edit_Alt");
        assert_eq!(read_back.sequences[1].frame_rate, Rational::FPS_24);
        assert_eq!(
            read_back.sequences[1].video_tracks[0].clips[0].media_path,
            "/Media/B001.mov"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrips_otio_timelines_gaps_transitions_retiming_markers_and_unicode_paths() {
        let dir = std::env::temp_dir().join("aagedal_otio_roundtrip_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let otio_path = dir.join("roundtrip.otio");

        let proj = Project {
            name: "OTIO_Roundtrip".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![
                MediaAsset {
                    id: "m1".into(),
                    name: "Søndag_A.mov".into(),
                    path: "/Volumes/RAID/Shoot #1/Søndag_A.mov".into(),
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
                    id: "m2".into(),
                    name: "Music.wav".into(),
                    path: "/Volumes/RAID/Audio/Music.wav".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Audio,
                    width: 0,
                    height: 0,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 400,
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
            sequences: vec![Sequence {
                id: "seq1".into(),
                name: "Commercial_Cut".into(),
                kind: SequenceKind::Timeline,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
                start_tc_frame: 90_000,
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
                            name: "Søndag_A.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/RAID/Shoot #1/Søndag_A.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 25, // 25-frame leading gap
                            end_frame: 100,  // 75 frames on timeline
                            source_in_frame: 10,
                            source_out_frame: 48,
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
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: Some("lg1".into()),
                            label_name: Some("Violet".into()),
                            label_preset_index: None,
                            motion: MotionTransform {
                                scale: 120.0,
                                position_x: 0.1,
                                position_y: -0.05,
                                rotation: 7.5,
                                crop_left: 5.0,
                                ..Default::default()
                            },
                            opacity: 82.0,
                            blend_mode: BlendMode::Screen,
                            lumetri_effects: vec![],
                            effects: vec![],
                            markers: vec![Marker {
                                frame: 15,
                                duration_frames: 5,
                                name: "Hit".into(),
                                comment: "Slow-mo accent".into(),
                                color: "Green".into(),
                                scope: MarkerScope::Clip,
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        Clip {
                            id: "c2".into(),
                            name: "ReverseShot".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/RAID/Shoot #1/Søndag_A.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 100,
                            end_frame: 150,
                            source_in_frame: 50,
                            source_out_frame: 100,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 3840,
                            source_height: 2160,
                            speed_percent: 100.0,
                            reversed: true,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
                            enabled: false,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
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
                        Clip {
                            id: "c3".into(),
                            name: "FreezeHold".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/RAID/Shoot #1/Søndag_A.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 150,
                            end_frame: 200,
                            source_in_frame: 100,
                            source_out_frame: 100,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 3840,
                            source_height: 2160,
                            speed_percent: 0.0,
                            reversed: false,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
                            enabled: true,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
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
                        effect_id: "AE.ADBE Cross Dissolve".into(),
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
                        id: "a1".into(),
                        name: "Music.wav".into(),
                        media_id: "m2".into(),
                        media_path: "/Volumes/RAID/Audio/Music.wav".into(),
                        media_kind: MediaKind::Audio,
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
                        source_width: 0,
                        source_height: 0,
                        speed_percent: 100.0,
                        reversed: false,
                        speed_keyframes: vec![],
                        retime_interpolation: RetimeInterpolation::Default,
                        enabled: true,
                        audio_channel: 1,
                        audio_source_channels: Vec::new(),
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
                subtitle_tracks: Vec::new(),
                audio_buses: vec![],
                markers: vec![Marker {
                    frame: 50,
                    duration_frames: 2,
                    name: "Review".into(),
                    comment: "Check pacing".into(),
                    color: "Red".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        write_otio_file(&proj, &otio_path, &ConversionOptions::default()).unwrap();
        let read_back = read_otio_file(&otio_path).expect("read back written .otio");

        assert_eq!(read_back.source_format, NleFormat::OpenTimelineIo);
        assert_eq!(read_back.name, "OTIO_Roundtrip");
        assert_eq!(read_back.sequences.len(), 1);
        let seq = &read_back.sequences[0];
        assert_eq!(seq.name, "Commercial_Cut");
        assert_eq!(seq.width, 3840);
        assert_eq!(seq.height, 2160);
        assert_eq!(seq.frame_rate, Rational::FPS_25);
        assert_eq!(seq.start_tc_frame, 90_000);
        assert_eq!(seq.video_tracks.len(), 1);
        assert_eq!(seq.audio_tracks.len(), 1);

        let v1 = &seq.video_tracks[0];
        assert_eq!(v1.clips.len(), 3);
        // Clip 1: starts after 25f gap, occupies 75 frames on timeline (even at 50% speed!)
        let c0 = &v1.clips[0];
        assert_eq!(c0.start_frame, 25);
        assert_eq!(c0.end_frame, 100);
        assert_eq!(c0.source_in_frame, 10);
        assert!((c0.speed_percent - 50.0).abs() < 1e-3);
        assert!(!c0.reversed);
        assert_eq!(c0.media_path, "/Volumes/RAID/Shoot #1/Søndag_A.mov");
        assert!((c0.motion.scale - 120.0).abs() < 1e-3);
        assert!((c0.motion.position_x - 0.1).abs() < 1e-3);
        assert!((c0.motion.position_y - (-0.05)).abs() < 1e-3);
        assert!((c0.motion.rotation - 7.5).abs() < 1e-3);
        assert!((c0.motion.crop_left - 5.0).abs() < 1e-3);
        assert!((c0.opacity - 82.0).abs() < 1e-3);
        assert_eq!(c0.blend_mode, BlendMode::Screen);
        assert_eq!(c0.label_name.as_deref(), Some("Violet"));
        assert_eq!(c0.markers.len(), 1);
        assert_eq!(c0.markers[0].frame, 15);
        assert_eq!(c0.markers[0].color, "Green");

        // Clip 2: reverse + disabled
        let c1 = &v1.clips[1];
        assert_eq!(c1.start_frame, 100);
        assert_eq!(c1.end_frame, 150);
        assert!(c1.reversed);
        assert!((c1.speed_percent - 100.0).abs() < 1e-3);
        assert!(!c1.enabled);

        // Clip 3: freeze frame
        let c2 = &v1.clips[2];
        assert_eq!(c2.start_frame, 150);
        assert_eq!(c2.end_frame, 200);
        assert!(c2.speed_percent.abs() < 1e-3);

        // Transition at cut frame 100 (90..110)
        assert_eq!(v1.transitions.len(), 1);
        assert_eq!(v1.transitions[0].start_frame, 90);
        assert_eq!(v1.transitions[0].end_frame, 110);
        assert_eq!(v1.transitions[0].alignment, "center");

        // Sequence marker
        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].frame, 50);
        assert_eq!(seq.markers[0].duration_frames, 2);
        assert_eq!(seq.markers[0].color, "Red");

        // Asset source TC preserved via available_range
        let video_asset = read_back
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("Søndag_A.mov"))
            .expect("video asset");
        assert_eq!(video_asset.source_tc_frame, 90_000);
        assert_eq!(video_asset.duration_frames, 500);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_modern_otio_media_references_collections_nested_stacks_and_bundles() {
        let dir = std::env::temp_dir().join("aagedal_otio_bundles_test");
        let _ = fs::remove_dir_all(&dir);
        let otiod_dir = dir.join("ResolveExport.otiod");
        fs::create_dir_all(otiod_dir.join("media")).unwrap();

        let otio_json = r#"{
          "OTIO_SCHEMA": "SerializableCollection.1",
          "name": "Resolve_Export_Pack",
          "children": [
            {
              "OTIO_SCHEMA": "Timeline.1",
              "name": "Reel_01",
              "global_start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 86400.0 },
              "tracks": {
                "OTIO_SCHEMA": "Stack.1",
                "name": "tracks",
                "children": [
                  {
                    "OTIO_SCHEMA": "Track.1",
                    "name": "Video 1",
                    "kind": "Video",
                    "children": [
                      {
                        "OTIO_SCHEMA": "Clip.2",
                        "name": "A001_C001",
                        "active_media_reference_key": "DEFAULT_MEDIA",
                        "media_references": {
                          "DEFAULT_MEDIA": {
                            "OTIO_SCHEMA": "ExternalReference.1",
                            "name": "A001_C001.mov",
                            "target_url": "media/A001_C001.mov",
                            "available_range": {
                              "OTIO_SCHEMA": "TimeRange.1",
                              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 86400.0 },
                              "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 240.0 }
                            }
                          }
                        },
                        "source_range": {
                          "OTIO_SCHEMA": "TimeRange.1",
                          "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 86424.0 },
                          "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 48.0 }
                        },
                        "effects": [
                          {
                            "OTIO_SCHEMA": "Effect.1",
                            "name": "Gaussian Blur",
                            "effect_name": "Gaussian Blur",
                            "metadata": { "Blurriness": 15.0 }
                          }
                        ]
                      },
                      {
                        "OTIO_SCHEMA": "Stack.1",
                        "name": "Nested_Title_Comp",
                        "source_range": {
                          "OTIO_SCHEMA": "TimeRange.1",
                          "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                          "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 72.0 }
                        },
                        "children": [
                          {
                            "OTIO_SCHEMA": "Track.1",
                            "name": "V1",
                            "kind": "Video",
                            "children": [
                              {
                                "OTIO_SCHEMA": "Clip.2",
                                "name": "InnerClip",
                                "media_reference": {
                                  "OTIO_SCHEMA": "ExternalReference.1",
                                  "target_url": "file:///Media/Inner.mov"
                                },
                                "source_range": {
                                  "OTIO_SCHEMA": "TimeRange.1",
                                  "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                                  "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 72.0 }
                                }
                              }
                            ]
                          }
                        ]
                      }
                    ]
                  }
                ]
              }
            },
            {
              "OTIO_SCHEMA": "Timeline.1",
              "name": "Reel_02",
              "tracks": {
                "OTIO_SCHEMA": "Stack.1",
                "children": [
                  {
                    "OTIO_SCHEMA": "Track.1",
                    "name": "V1",
                    "kind": "Video",
                    "children": [
                      {
                        "OTIO_SCHEMA": "Clip.2",
                        "name": "OfflineShot",
                        "media_reference": {
                          "OTIO_SCHEMA": "MissingReference.1",
                          "name": "OfflineShot"
                        },
                        "source_range": {
                          "OTIO_SCHEMA": "TimeRange.1",
                          "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 0.0 },
                          "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": 24.0 }
                        }
                      }
                    ]
                  }
                ]
              }
            }
          ]
        }"#;

        fs::write(otiod_dir.join("content.otio"), otio_json).unwrap();

        // Read .otiod bundle directory
        let proj = read_otio_file(&otiod_dir).expect("read .otiod bundle");
        assert_eq!(proj.name, "Resolve_Export_Pack");
        // 2 main timelines + 1 nested compound Stack
        assert_eq!(proj.sequences.len(), 3);
        let reel1 = proj
            .sequences
            .iter()
            .find(|s| s.name == "Reel_01")
            .expect("Reel_01");
        assert_eq!(reel1.frame_rate, Rational::FPS_24);
        assert_eq!(reel1.start_tc_frame, 86_400);
        let clip0 = &reel1.video_tracks[0].clips[0];
        assert_eq!(clip0.source_in_frame, 24); // 86424 - 86400
        assert!(clip0.media_path.ends_with("media/A001_C001.mov"));
        assert!(clip0.media_path.contains("ResolveExport.otiod"));
        assert_eq!(clip0.effects.len(), 1);
        assert_eq!(clip0.effects[0].display_name, "Gaussian Blur");

        let nested_clip = &reel1.video_tracks[0].clips[1];
        assert_eq!(nested_clip.source_kind, ClipSourceKind::CompoundClip);
        assert_eq!(nested_clip.start_frame, 48);
        assert_eq!(nested_clip.end_frame, 120);

        let compound_seq = proj
            .sequences
            .iter()
            .find(|s| s.id == nested_clip.media_id)
            .expect("nested compound sequence");
        assert_eq!(compound_seq.kind, SequenceKind::CompoundClip);
        assert_eq!(
            compound_seq.video_tracks[0].clips[0].media_path,
            "/Media/Inner.mov"
        );

        // Also test .otioz zip bundle
        let otioz_path = dir.join("ResolveExport.otioz");
        {
            let file = fs::File::create(&otioz_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            zw.start_file("content.otio", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(otio_json.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        let proj_z = read_otio_file(&otioz_path).expect("read .otioz archive");
        assert_eq!(proj_z.sequences.len(), 3);

        // Verify OTIO writer emits valid Clip.2 `media_references` + `active_media_reference_key`
        // AND places transitions AFTER preceding Gaps!
        let mut gap_proj = Project::default();
        gap_proj.sequences.push(Sequence {
            id: "s-gap".into(),
            name: "GapFade".into(),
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
                    id: "c-after-gap".into(),
                    name: "AfterGap.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/AfterGap.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 50,
                    end_frame: 150,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    ..Default::default()
                }],
                transitions: vec![Transition {
                    name: "Fade In".into(),
                    effect_id: "Cross Dissolve".into(),
                    start_frame: 50,
                    end_frame: 75,
                    alignment: "start".into(),
                    ..Default::default()
                }],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });
        let gap_out = dir.join("gap_fade.otio");
        write_otio_file(&gap_proj, &gap_out, &ConversionOptions::default())
            .expect("write gap otio");
        let gap_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&gap_out).unwrap()).unwrap();
        let children = gap_val["tracks"]["children"][0]["children"]
            .as_array()
            .unwrap();
        assert_eq!(children[0]["OTIO_SCHEMA"], "Gap.1");
        assert_eq!(children[1]["OTIO_SCHEMA"], "Transition.1");
        assert_eq!(children[2]["OTIO_SCHEMA"], "Clip.2");
        assert_eq!(children[2]["active_media_reference_key"], "DEFAULT_MEDIA");
        assert!(
            children[2]["media_references"]["DEFAULT_MEDIA"]["target_url"]
                .as_str()
                .unwrap()
                .ends_with("/Media/AfterGap.mov")
        );
        assert!(children[2].get("media_reference").is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_resolve_otio_effects_titles_adjustment_clips_mono_and_mixed_fps_avail_range() {
        let dir = std::env::temp_dir().join("aagedal_otio_resolve_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let resolve_otio = r#"{
            "OTIO_SCHEMA": "Timeline.1",
            "name": "Resolve_50p",
            "global_start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 180000.0 },
            "tracks": {
                "OTIO_SCHEMA": "Stack.1",
                "name": "tracks",
                "children": [
                    {
                        "OTIO_SCHEMA": "Track.1",
                        "name": "Video",
                        "kind": "Video",
                        "metadata": { "Resolve_OTIO": { "Locked": true } },
                        "children": [
                            {
                                "OTIO_SCHEMA": "Clip.2",
                                "name": "Interview.mxf",
                                "source_range": {
                                    "OTIO_SCHEMA": "TimeRange.1",
                                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 2004378.0 },
                                    "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 100.0 }
                                },
                                "media_references": {
                                    "DEFAULT_MEDIA": {
                                        "OTIO_SCHEMA": "ExternalReference.1",
                                        "target_url": "file:///Media/Interview.mxf",
                                        "available_range": {
                                            "OTIO_SCHEMA": "TimeRange.1",
                                            "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 2004378.0 },
                                            "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 200.0 }
                                        }
                                    }
                                },
                                "active_media_reference_key": "DEFAULT_MEDIA",
                                "effects": [
                                    {
                                        "OTIO_SCHEMA": "Effect.1",
                                        "name": "",
                                        "effect_name": "Resolve Effect",
                                        "metadata": {
                                            "Resolve_OTIO": {
                                                "Effect Name": "Dynamic Zoom",
                                                "Enabled": false,
                                                "Type": 59
                                            }
                                        }
                                    },
                                    {
                                        "OTIO_SCHEMA": "Effect.1",
                                        "name": "",
                                        "effect_name": "Resolve Effect",
                                        "metadata": {
                                            "Resolve_OTIO": {
                                                "Effect Name": "Video Faders",
                                                "Enabled": true,
                                                "Type": 36,
                                                "Parameters": [
                                                    { "Parameter ID": "videoFaderIn", "Parameter Value": 12.0 },
                                                    { "Parameter ID": "videoFaderOut", "Parameter Value": 24.0 }
                                                ]
                                            }
                                        }
                                    }
                                ],
                                "metadata": { "Resolve_OTIO": { "Link Group ID": 7 } }
                            },
                            {
                                "OTIO_SCHEMA": "Gap.1",
                                "source_range": {
                                    "OTIO_SCHEMA": "TimeRange.1",
                                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 0.0 },
                                    "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 22.0 }
                                }
                            }
                        ]
                    },
                    {
                        "OTIO_SCHEMA": "Track.1",
                        "name": "Adjustment Layer",
                        "kind": "Video",
                        "children": [
                            {
                                "OTIO_SCHEMA": "Clip.2",
                                "name": "Adjustment Clip",
                                "source_range": {
                                    "OTIO_SCHEMA": "TimeRange.1",
                                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 0.0 },
                                    "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 60.0 }
                                },
                                "media_references": {
                                    "DEFAULT_MEDIA": { "OTIO_SCHEMA": "MissingReference.1", "name": "" }
                                },
                                "effects": [
                                    {
                                        "OTIO_SCHEMA": "Effect.1",
                                        "effect_name": "Resolve Effect",
                                        "metadata": {
                                            "Resolve_OTIO": {
                                                "Effect Name": "Transform",
                                                "Enabled": true,
                                                "Type": 2,
                                                "Parameters": [
                                                    { "Parameter ID": "transformationZoomX", "Parameter Value": 1.18 },
                                                    { "Parameter ID": "transformationZoomY", "Parameter Value": 1.18 },
                                                    { "Parameter ID": "transformationPan", "Parameter Value": 0.0552 },
                                                    { "Parameter ID": "transformationAnchorPoint", "Parameter Value": [-0.0145, 0.02] }
                                                ]
                                            }
                                        }
                                    },
                                    {
                                        "OTIO_SCHEMA": "Effect.1",
                                        "effect_name": "Resolve Effect",
                                        "metadata": {
                                            "Resolve_OTIO": {
                                                "Effect Name": "Composite",
                                                "Enabled": true,
                                                "Type": 1,
                                                "Parameters": [
                                                    { "Parameter ID": "composite mode", "Parameter Value": 12 },
                                                    { "Parameter ID": "opacity", "Parameter Value": 58.78 }
                                                ]
                                            }
                                        }
                                    },
                                    {
                                        "OTIO_SCHEMA": "Effect.1",
                                        "effect_name": "Resolve Effect",
                                        "metadata": {
                                            "Resolve_OTIO": { "Effect Name": "Effect", "Enabled": true, "Type": 74 }
                                        }
                                    }
                                ]
                            }
                        ]
                    },
                    {
                        "OTIO_SCHEMA": "Track.1",
                        "name": "Titles",
                        "kind": "Video",
                        "children": [
                            {
                                "OTIO_SCHEMA": "Clip.2",
                                "name": "Basic Title",
                                "source_range": {
                                    "OTIO_SCHEMA": "TimeRange.1",
                                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 0.0 },
                                    "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 50.0 }
                                },
                                "media_references": {
                                    "DEFAULT_MEDIA": {
                                        "OTIO_SCHEMA": "GeneratorReference.1",
                                        "generator_kind": "Rich",
                                        "parameters": {
                                            "Resolve_OTIO": [
                                                {
                                                    "Effect Name": "Rich Text",
                                                    "Enabled": true,
                                                    "Parameters": [
                                                        {
                                                            "Parameter ID": "title blob",
                                                            "Title HTML": "<p align=\"center\"><span style=\" font-family:'Open Sans'; font-size:96pt; color:#ff8800;\">Hello Resolve</span></p>"
                                                        }
                                                    ]
                                                }
                                            ]
                                        }
                                    }
                                }
                            },
                            {
                                "OTIO_SCHEMA": "Clip.2",
                                "name": "Text+",
                                "source_range": {
                                    "OTIO_SCHEMA": "TimeRange.1",
                                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 0.0 },
                                    "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 50.0 }
                                },
                                "media_references": {
                                    "DEFAULT_MEDIA": { "OTIO_SCHEMA": "MissingReference.1", "name": "" }
                                }
                            }
                        ]
                    },
                    {
                        "OTIO_SCHEMA": "Track.1",
                        "name": "Audio 2",
                        "kind": "Audio",
                        "metadata": { "Resolve_OTIO": { "Audio Type": "Mono", "SoloOn": true } },
                        "children": [
                            {
                                "OTIO_SCHEMA": "Clip.2",
                                "name": "Interview.mxf",
                                "source_range": {
                                    "OTIO_SCHEMA": "TimeRange.1",
                                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 2004378.0 },
                                    "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 100.0 }
                                },
                                "media_references": {
                                    "DEFAULT_MEDIA": {
                                        "OTIO_SCHEMA": "ExternalReference.1",
                                        "target_url": "file:///Media/Interview.mxf"
                                    }
                                },
                                "effects": [
                                    {
                                        "OTIO_SCHEMA": "Effect.1",
                                        "effect_name": "Resolve Effect",
                                        "metadata": {
                                            "Resolve_OTIO": {
                                                "Effect Name": "Fairlight Clip Volume and Fades",
                                                "Enabled": true,
                                                "Type": 62,
                                                "Parameters": [
                                                    { "Parameter ID": "gain", "Parameter Value": -3.5 },
                                                    { "Parameter ID": "faderIn", "Parameter Value": 10.0 },
                                                    { "Parameter ID": "faderOut", "Parameter Value": 20.0 }
                                                ]
                                            }
                                        }
                                    }
                                ],
                                "metadata": {
                                    "Resolve_OTIO": {
                                        "Link Group ID": 7,
                                        "Channels": [{ "Source Track ID": 1 }]
                                    }
                                }
                            }
                        ]
                    }
                ]
            }
        }"#;

        let p = reader::parse_otio_str(resolve_otio, "Fallback").expect("parse Resolve OTIO");
        // Only Interview.mxf should be registered (Adjustment Clip, Basic Title, Text+ are synthetic)
        assert_eq!(p.media_assets.len(), 1);
        let seq = &p.sequences[0];
        assert_eq!(seq.duration_frames, 122); // preserves trailing 22f Gap
        assert!(seq.video_tracks[0].locked);

        let v1 = &seq.video_tracks[0].clips[0];
        assert_eq!(v1.fade_in_frames, 12);
        assert_eq!(v1.fade_out_frames, 24);
        assert!(v1.effects.is_empty()); // disabled Dynamic Zoom skipped
        assert_eq!(v1.link_group_id.as_deref(), Some("resolve-otio-link-7"));

        let adj = &seq.video_tracks[1].clips[0];
        assert_eq!(adj.source_kind, ClipSourceKind::AdjustmentLayer);
        assert!((adj.motion.scale - 118.0).abs() < 1e-3);
        assert!((adj.motion.position_x - 0.0552).abs() < 1e-4);
        assert!((adj.motion.anchor_x - (-0.0145)).abs() < 1e-4);
        assert!((adj.motion.anchor_y - (-0.02)).abs() < 1e-4);
        assert_eq!(adj.blend_mode, BlendMode::ColorBurn);
        assert!((adj.opacity - 58.78).abs() < 1e-2);
        assert!(adj.effects.is_empty());

        let rich_title = &seq.video_tracks[2].clips[0];
        assert_eq!(rich_title.source_kind, ClipSourceKind::Title);
        let td = rich_title.title_data.as_ref().expect("rich title data");
        assert_eq!(td.text, "Hello Resolve");
        assert_eq!(td.style.font_family.as_deref(), Some("Open Sans"));
        assert_eq!(td.style.font_size, Some(96.0));
        assert_eq!(td.style.alignment, TextAlignment::Center);

        let text_plus = &seq.video_tracks[2].clips[1];
        assert_eq!(text_plus.source_kind, ClipSourceKind::Title);
        assert_eq!(
            text_plus.title_data.as_ref().map(|t| t.kind),
            Some(TitleKind::FusionTextPlus)
        );

        let at = &seq.audio_tracks[0];
        assert_eq!(at.audio_channels, 1);
        assert!(at.solo);
        let a1 = &at.clips[0];
        assert_eq!(a1.audio_channel, 2);
        assert!((a1.volume_db - (-3.5)).abs() < 1e-3);
        assert_eq!(a1.fade_in_frames, 10);
        assert_eq!(a1.fade_out_frames, 20);
        assert_eq!(a1.link_group_id, v1.link_group_id);

        // Verify OTIO writer does NOT double available_range.duration for 25fps media in 50fps sequence
        let mixed_proj = Project {
            name: "MixedFps".into(),
            media_assets: vec![MediaAsset {
                id: "m25".into(),
                name: "Clip25.mxf".into(),
                path: "/Media/Clip25.mxf".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 1994,
                source_tc_frame: 1_002_189,
                source_tc_string: "11:08:07:14".into(),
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
                id: "s50".into(),
                name: "Seq50".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_50,
                duration_frames: 3888,
                start_tc_frame: 180_000,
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
                        id: "c50".into(),
                        name: "Clip25.mxf".into(),
                        media_id: "m25".into(),
                        media_path: "/Media/Clip25.mxf".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 3888,
                        source_in_frame: 0,
                        source_out_frame: 1944,
                        source_fps: Rational::FPS_25,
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
        let mixed_out = dir.join("mixed_fps.otio");
        write_otio_file(&mixed_proj, &mixed_out, &ConversionOptions::default()).unwrap();
        let val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&mixed_out).unwrap()).unwrap();
        let avail = &val["tracks"]["children"][0]["children"][0]["media_references"]
            ["DEFAULT_MEDIA"]["available_range"];
        assert_eq!(avail["duration"]["rate"], 25.0);
        assert_eq!(avail["duration"]["value"], 1994.0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_and_extracts_otioz_bundle_with_embedded_media_and_version() {
        let dir = std::env::temp_dir().join("aagedal_otioz_bundle_media_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let otioz_path = dir.join("BundledCut.otioz");
        let content = r#"{
            "OTIO_SCHEMA": "Timeline.1",
            "name": "BundledCut",
            "tracks": {
                "OTIO_SCHEMA": "Stack.1",
                "name": "tracks",
                "children": [{
                    "OTIO_SCHEMA": "Track.1",
                    "name": "V1",
                    "kind": "Video",
                    "children": [{
                        "OTIO_SCHEMA": "Clip.2",
                        "name": "ShotA.mxf",
                        "source_range": {
                            "OTIO_SCHEMA": "TimeRange.1",
                            "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 0.0 },
                            "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 50.0, "value": 100.0 }
                        },
                        "media_references": {
                            "DEFAULT_MEDIA": {
                                "OTIO_SCHEMA": "ExternalReference.1",
                                "name": "ShotA.mxf",
                                "target_url": "media/ShotA.mxf"
                            }
                        },
                        "active_media_reference_key": "DEFAULT_MEDIA"
                    }]
                }]
            }
        }"#;

        {
            let file = fs::File::create(&otioz_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("version.txt", opts).unwrap();
            zw.write_all(b"1.0.0\n").unwrap();
            zw.start_file("content.otio", opts).unwrap();
            zw.write_all(content.as_bytes()).unwrap();
            zw.start_file("media/ShotA.mxf", opts).unwrap();
            zw.write_all(b"FAKE_MXF_PAYLOAD").unwrap();
            zw.finish().unwrap();
        }

        // 1. Metadata & embedded archive entry tracking (without extracting on read)
        let proj = read_otio_file(&otioz_path).expect("read .otioz with embedded media");
        assert_eq!(
            proj.metadata.get("otioz_bundle_version").map(String::as_str),
            Some("1.0.0")
        );
        assert_eq!(
            proj.metadata
                .get("otioz_embedded_media_count")
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(proj.media_assets.len(), 1);
        assert_eq!(
            proj.media_assets[0]
                .metadata
                .get("otioz_archive_entry")
                .map(String::as_str),
            Some("media/ShotA.mxf")
        );

        // 2. Explicit extraction unpacks media/ShotA.mxf cleanly
        let extract_dir = dir.join("unpacked");
        let extracted = extract_otioz_media(&otioz_path, &extract_dir).expect("extract .otioz media");
        assert_eq!(extracted.len(), 1);
        let unpacked_file = extracted.get("media/ShotA.mxf").expect("extracted ShotA.mxf");
        assert_eq!(fs::read(unpacked_file).unwrap(), b"FAKE_MXF_PAYLOAD");

        // 3. Sibling extracted `<stem>.otiod` folder is auto-detected when reading `.otioz`
        let sibling_otiod = dir.join("BundledCut.otiod");
        fs::create_dir_all(sibling_otiod.join("media")).unwrap();
        fs::write(sibling_otiod.join("media/ShotA.mxf"), b"SIBLING").unwrap();
        let proj_sibling = read_otio_file(&otioz_path).expect("read .otioz with sibling .otiod");
        assert_eq!(
            proj_sibling.media_assets[0].path,
            sibling_otiod.join("media/ShotA.mxf").to_string_lossy()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_resolve_otio_pan_pitch_retime_marker_note_and_transition_type() {
        let otio_json = r#"{
          "OTIO_SCHEMA": "Timeline.1",
          "name": "ResolveOtioExtras",
          "global_start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 0.0},
          "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "markers": [
              {
                "OTIO_SCHEMA": "Marker.2",
                "name": "NoteMark",
                "comment": "",
                "color": "BLUE",
                "marked_range": {
                  "OTIO_SCHEMA": "TimeRange.1",
                  "start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 10.0},
                  "duration": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 1.0}
                },
                "metadata": {"Resolve_OTIO": {"Note": "Check audio pitch"}}
              }
            ],
            "children": [
              {
                "OTIO_SCHEMA": "Track.1",
                "kind": "Video",
                "name": "V1",
                "children": [
                  {
                    "OTIO_SCHEMA": "Clip.2",
                    "name": "SlowClip",
                    "media_reference": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///Media/A.mov"},
                    "source_range": {
                      "OTIO_SCHEMA": "TimeRange.1",
                      "start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 0.0},
                      "duration": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 50.0}
                    },
                    "effects": [
                      {
                        "OTIO_SCHEMA": "Effect.1",
                        "effect_name": "Resolve Effect",
                        "metadata": {
                          "Resolve_OTIO": {
                            "Effect Name": "Retime and Scaling",
                            "Enabled": true,
                            "Type": 22,
                            "Parameters": [{"Parameter ID": "retime process", "Parameter Value": 3}]
                          }
                        }
                      }
                    ]
                  }
                ]
              },
              {
                "OTIO_SCHEMA": "Track.1",
                "kind": "Audio",
                "name": "A1",
                "children": [
                  {
                    "OTIO_SCHEMA": "Clip.2",
                    "name": "Vox",
                    "media_reference": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///Media/A.mov"},
                    "source_range": {
                      "OTIO_SCHEMA": "TimeRange.1",
                      "start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 0.0},
                      "duration": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 50.0}
                    },
                    "effects": [
                      {
                        "OTIO_SCHEMA": "Effect.1",
                        "effect_name": "Resolve Effect",
                        "metadata": {
                          "Resolve_OTIO": {
                            "Effect Name": "Fairlight Clip Pan",
                            "Enabled": true,
                            "Type": 72,
                            "Parameters": [{"Parameter ID": "pan", "Parameter Value": -35.0}]
                          }
                        }
                      },
                      {
                        "OTIO_SCHEMA": "Effect.1",
                        "effect_name": "Resolve Effect",
                        "metadata": {
                          "Resolve_OTIO": {
                            "Effect Name": "Fairlight Clip Pitch",
                            "Enabled": true,
                            "Type": 67,
                            "Parameters": [
                              {"Parameter ID": "semitones", "Parameter Value": 2},
                              {"Parameter ID": "cents", "Parameter Value": 50}
                            ]
                          }
                        }
                      }
                    ]
                  },
                  {
                    "OTIO_SCHEMA": "Transition.1",
                    "name": "Cross Fade +3 dB",
                    "transition_type": "Custom_Transition",
                    "in_offset": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 5.0},
                    "out_offset": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 5.0},
                    "metadata": {"Resolve_OTIO": {"Transition Type": "Cross Fade +3DB"}}
                  }
                ]
              }
            ]
          }
        }"#;
        let path = std::env::temp_dir().join(format!(
            "nle_otio_resolve_extras_{}.otio",
            std::process::id()
        ));
        fs::write(&path, otio_json).unwrap();
        let proj = read_otio_file(&path).expect("read resolve otio");
        let _ = fs::remove_file(&path);

        let seq = &proj.sequences[0];
        assert_eq!(seq.markers[0].comment, "Check audio pitch");
        let vc = &seq.video_tracks[0].clips[0];
        assert_eq!(vc.retime_interpolation, RetimeInterpolation::OpticalFlow);
        assert!(vc.effects.is_empty());

        let ac = &seq.audio_tracks[0].clips[0];
        assert!((ac.pan - (-35.0)).abs() < 1e-4);
        assert!((ac.pitch_semitones - 2.5).abs() < 1e-4);
        assert!(ac.effects.is_empty());

        let tr = &seq.audio_tracks[0].transitions[0];
        assert_eq!(tr.effect_id, "Cross Fade +3DB");
    }

    #[test]
    fn otio_solid_color_round_trip() {
        let proj = Project {
            name: "OtioSolid".into(),
            source_format: NleFormat::OpenTimelineIo,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 50,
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
                        id: "sc-1".into(),
                        name: "Red Matte".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(SolidColorData {
                            color_rgb: [255, 32, 16],
                            alpha: 1.0,
                        }),
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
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
        let out = std::env::temp_dir().join(format!(
            "nle_otio_solid_{}.otio",
            std::process::id()
        ));
        write_otio_file(&proj, &out, &ConversionOptions::default()).expect("write otio");
        let reread = read_otio_file(&out).expect("read otio");
        let _ = std::fs::remove_file(&out);
        let c = &reread.sequences[0].video_tracks[0].clips[0];
        assert_eq!(c.source_kind, ClipSourceKind::SolidColor);
        assert_eq!(c.solid_color.as_ref().unwrap().color_rgb, [255, 32, 16]);
    }

    #[test]
    fn otio_writer_converts_mixed_fps_source_in_and_trims_overlapping_clips() {
        let proj = Project {
            name: "OTIO Overlap & Mixed FPS".into(),
            source_format: NleFormat::OpenTimelineIo,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Clip50.mov".into(),
                path: "/Media/Clip50.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(50, 1),
                duration_frames: 500,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 0,
                audio_sample_rate: 0,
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
                custom_metadata: BTreeMap::new(),
                metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                frame_rate: Rational::FPS_25,
                width: 1920,
                height: 1080,
                start_tc_frame: 0,
                duration_frames: 80,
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
                            id: "c1".into(),
                            name: "First".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Clip50.mov".into(),
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 10, // at 25fps -> 20 frames at 50fps asset rate
                            source_out_frame: 60,
                            source_fps: Rational::FPS_25,
                            ..Default::default()
                        },
                        Clip {
                            id: "c2".into(),
                            name: "Overlapping".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Clip50.mov".into(),
                            start_frame: 40, // overlaps First by 10 frames -> trimmed to [50..80)
                            end_frame: 80,
                            source_in_frame: 0,
                            source_out_frame: 40,
                            source_fps: Rational::FPS_25,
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

        let out = std::env::temp_dir().join(format!(
            "nle_otio_overlap_mixed_{}.otio",
            std::process::id()
        ));
        write_otio_file(&proj, &out, &ConversionOptions::default()).expect("write otio");
        let reread = read_otio_file(&out).expect("read otio");
        let _ = std::fs::remove_file(&out);

        let clips = &reread.sequences[0].video_tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].start_frame, 0);
        assert_eq!(clips[0].end_frame, 50);
        // 10 frames @ 25fps == 20 frames @ 50fps
        assert_eq!(clips[0].source_in_frame, 20);
        assert_eq!(clips[1].start_frame, 50);
        assert_eq!(clips[1].end_frame, 80);
    }

    #[test]
    fn otio_skips_macosx_entries_and_guards_overflow_and_width_truncation() {
        // 1. .otioz with __MACOSX/._content.otio before real content.otio reads real content
        let dir = std::env::temp_dir().join(format!("nle_otio_macosx_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let otioz_path = dir.join("mac.otioz");
        {
            let f = std::fs::File::create(&otioz_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("__MACOSX/._content.otio", opts).unwrap();
            std::io::Write::write_all(&mut zw, &[0x00, 0x05, 0x16, 0x07, 0xFF]).unwrap();
            zw.start_file("content.otio", opts).unwrap();
            std::io::Write::write_all(
                &mut zw,
                br#"{"OTIO_SCHEMA":"Timeline.1","name":"MacOk","metadata":{"aagedal_nle_converter":{"width":4294967296,"height":1080}},"tracks":{"OTIO_SCHEMA":"Stack.1","children":[]}}"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let proj = read_otio_file(&otioz_path).expect("read .otioz skipping __MACOSX");
        assert_eq!(proj.sequences[0].name, "MacOk");
        // 2^32 must not truncate to width == 0
        assert_eq!(proj.sequences[0].width, 1920);
        assert_eq!(proj.sequences[0].height, 1080);

        // 2. SerializableCollection Stack infers 24fps instead of hardcoding 25fps
        let coll_json = r#"{
            "OTIO_SCHEMA": "SerializableCollection.1",
            "name": "Coll",
            "children": [{
                "OTIO_SCHEMA": "Stack.1",
                "name": "Stack24",
                "children": [{
                    "OTIO_SCHEMA": "Track.1",
                    "kind": "Video",
                    "children": [{
                        "OTIO_SCHEMA": "Clip.2",
                        "name": "C",
                        "source_range": {
                            "OTIO_SCHEMA": "TimeRange.1",
                            "start_time": {"OTIO_SCHEMA": "RationalTime.1", "value": 0.0, "rate": 24.0},
                            "duration": {"OTIO_SCHEMA": "RationalTime.1", "value": 48.0, "rate": 24.0}
                        },
                        "metadata": {"Resolve_OTIO": {"Channels": [{"Source Track ID": 4294967295}]}}
                    }]
                }]
            }]
        }"#;
        let coll = parse_otio_str(coll_json, "Coll").expect("parse collection stack");
        assert_eq!(coll.sequences[0].frame_rate, Rational::FPS_24);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
