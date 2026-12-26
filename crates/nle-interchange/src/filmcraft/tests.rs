use super::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn parses_legacy_v1_minimal_fcproj() {
    let raw = r#"{
          "name": "Legacy Minimal",
          "settings": {
            "renderer": "FilmCraft GPU Acceleration (wgpu)",
            "video_display": "Timecode",
            "audio_display_samples": true,
            "default_still_duration": 1270080000000,
            "default_transition_duration_frames": 24,
            "default_audio_transition_duration": 254016000000
          },
          "root": { "id": 0, "name": "Legacy Minimal", "children": [] },
          "items": {},
          "next_id": 1,
          "version": 1
        }"#;
    let project = parse_filmcraft_str(raw, "Fallback").expect("v1 should parse");
    assert_eq!(project.name, "Legacy Minimal");
    assert_eq!(project.source_format, NleFormat::FilmCraft);
    assert_eq!(
        project.metadata.get("filmcraft_schema_version").map(String::as_str),
        Some("1")
    );
    assert!(project.sequences.is_empty());
}

#[test]
fn parses_v8_subclip_and_legacy_audio_object() {
    let raw = r#"{
          "format": "filmcraft.project",
          "schema_version": 8,
          "generator": "FilmCraft 0.1.0",
          "project": {
            "name": "Schema 8 Edit",
            "settings": {
              "renderer": "FilmCraft GPU Acceleration (wgpu)",
              "video_display": "Timecode",
              "audio_display_samples": true,
              "default_still_duration": 1270080000000,
              "default_transition_duration_frames": 24,
              "default_audio_transition_duration": 254016000000
            },
            "root": {
              "id": 0,
              "name": "Schema 8 Edit",
              "children": [
                { "Bin": { "id": 1, "name": "Footage", "children": [{ "Item": 5 }, { "Item": 48 }] } },
                { "Item": 21 }
              ]
            },
            "items": {
              "5": {
                "id": 5,
                "name": "Ocean_Sunset.mp4",
                "label": "Iris",
                "kind": {
                  "Media": {
                    "media": { "File": { "path": "/media/Ocean_Sunset.mp4" } },
                    "info": {
                      "name": "Ocean_Sunset.mp4",
                      "kind": "Movie",
                      "duration": 4572288000000,
                      "video": {
                        "width": 1920,
                        "height": 1080,
                        "frame_rate": { "num": 24000, "den": 1001 },
                        "par": [1, 1],
                        "codec": "H.264",
                        "pixel_format": "RGBA 8-bit",
                        "color": { "matrix": "Bt709", "transfer": "Srgb", "primaries": "Bt709", "range": "Full" },
                        "has_alpha": false,
                        "bitrate": null
                      },
                      "audio": {
                        "sample_rate": 48000,
                        "channels": 2,
                        "codec": "AAC",
                        "bits_per_sample": 32
                      },
                      "container": "MP4",
                      "start_timecode": null,
                      "file_size": null
                    },
                    "interpret": { "frame_rate": null, "par": null, "ignore_alpha": false, "invert_alpha": false },
                    "mark_in": null,
                    "mark_out": null,
                    "markers": [],
                    "offline": false,
                    "proxy": null
                  }
                }
              },
              "48": {
                "id": 48,
                "name": "Ocean_Sunset.Subclip",
                "label": "Iris",
                "kind": {
                  "Subclip": {
                    "parent": 5,
                    "range": { "start": 254270016000, "duration": 508540032000 }
                  }
                },
                "metadata": {},
                "created": 48
              },
              "21": {
                "id": 21,
                "name": "Assembly",
                "label": "Forest",
                "kind": {
                  "Sequence": {
                    "settings": {
                      "width": 1920,
                      "height": 1080,
                      "frame_rate": { "num": 24000, "den": 1001 },
                      "par": [1, 1],
                      "sample_rate": 48000,
                      "drop_frame": false,
                      "preset": "HD 1080p 23.976",
                      "audio_master": "Stereo",
                      "preview_codec": "ProRes 422",
                      "max_bit_depth": false,
                      "max_render_quality": false,
                      "working_space": "Rec. 709"
                    },
                    "video_tracks": [{
                      "id": 15,
                      "kind": "Video",
                      "name": "Video 1",
                      "items": [{
                        "id": 29,
                        "item": 48,
                        "name": "Ocean_Sunset.Subclip",
                        "label": "Iris",
                        "start": 0,
                        "duration": 508540032000,
                        "source_in": 254270016000,
                        "speed": 1.0,
                        "enabled": true,
                        "effects": [
                          {
                            "effect": "motion",
                            "enabled": true,
                            "params": {
                              "anchor": { "value": { "Vec2": { "x": null, "y": null } } },
                              "position": { "value": { "Vec2": { "x": null, "y": null } } },
                              "rotation": { "value": { "Float": 0.0 } },
                              "scale": { "value": { "Float": 100.0 } },
                              "scale_width": { "value": { "Float": 100.0 } },
                              "uniform_scale": { "value": { "Bool": true } }
                            }
                          },
                          {
                            "effect": "opacity",
                            "enabled": true,
                            "params": {
                              "blend": { "value": { "Choice": 12 } },
                              "opacity": { "value": { "Float": 85.0 } }
                            }
                          }
                        ]
                      }],
                      "transitions": [],
                      "locked": false,
                      "sync_lock": true,
                      "enabled": true,
                      "muted": false,
                      "solo": false,
                      "channels": "Stereo",
                      "volume_db": 0.0,
                      "pan": 0.0
                    }],
                    "audio_tracks": [{
                      "id": 18,
                      "kind": "Audio",
                      "name": "Audio 1",
                      "items": [{
                        "id": 30,
                        "item": 5,
                        "name": "Ocean_Sunset.mp4",
                        "label": "Iris",
                        "start": 0,
                        "duration": 508540032000,
                        "source_in": 254270016000,
                        "speed": 1.0,
                        "enabled": true,
                        "gain_db": 2.0,
                        "effects": [{
                          "effect": "volume",
                          "enabled": true,
                          "params": {
                            "bypass": { "value": { "Bool": false } },
                            "level": { "value": { "Float": -8.0 } }
                          }
                        }]
                      }],
                      "transitions": [],
                      "locked": false,
                      "sync_lock": true,
                      "enabled": true,
                      "muted": false,
                      "solo": false,
                      "channels": "Stereo",
                      "volume_db": 0.0,
                      "pan": 0.0
                    }],
                    "markers": [{
                      "id": 800000,
                      "start": 0,
                      "duration": 0,
                      "name": "Open",
                      "comment": "",
                      "kind": "Comment",
                      "color": "Green"
                    }],
                    "start_timecode": 0
                  }
                }
              }
            },
            "next_id": 800001
          }
        }"#;

    let p = parse_filmcraft_str(raw, "Fallback").expect("v8 should parse");
    assert_eq!(p.media_assets.len(), 1);
    assert_eq!(p.media_assets[0].audio_channels, 2);
    assert_eq!(p.media_assets[0].audio_sample_rate, 48_000);
    assert_eq!(p.media_assets[0].data_levels, DataLevels::Full);
    assert_eq!(p.bins.len(), 1);
    assert_eq!(p.bins[0].name, "Footage");
    assert_eq!(p.sequences.len(), 1);

    let seq = &p.sequences[0];
    let vclip = &seq.video_tracks[0].clips[0];
    // Subclip resolves to parent media item 5.
    assert_eq!(vclip.media_path, "/media/Ocean_Sunset.mp4");
    assert_eq!(vclip.source_kind, ClipSourceKind::Media);
    // Auto `null` Vec2 coordinates resolve to center (0.0, 0.0).
    assert!(vclip.motion.position_x.abs() < 1e-6);
    assert!(vclip.motion.position_y.abs() < 1e-6);
    assert!(vclip.motion.anchor_x.abs() < 1e-6);
    assert!(vclip.motion.anchor_y.abs() < 1e-6);
    assert_eq!(vclip.blend_mode, BlendMode::Overlay);
    assert!((vclip.opacity - 85.0).abs() < 1e-6);

    let aclip = &seq.audio_tracks[0].clips[0];
    // gain_db (2.0) + volume.level (-8.0) = -6.0 dB
    assert!((aclip.volume_db - (-6.0)).abs() < 1e-6);
    assert_eq!(seq.markers.len(), 1);
    assert_eq!(seq.markers[0].name, "Open");
}

#[test]
fn full_ir_round_trips_through_filmcraft_fcproj() {
    let mut orig = Project {
        name: "FilmCraft Roundtrip".to_string(),
        source_format: NleFormat::PremierePro,
        source_path: Some("/work/source.prproj".to_string()),
        color_config: ColorConfig {
            working_space: Some("Rec. 709".to_string()),
            output_space: None,
        },
        scale_to_frame_size: true,
        bins: vec![
            ProjectBin {
                id: "bin_footage".to_string(),
                name: "Footage".to_string(),
                parent_id: None,
                media_paths: vec!["/media/A001.mov".to_string(), "/media/B002.mov".to_string()],
                sequence_ids: vec![],
                ..Default::default()
            },
            ProjectBin {
                id: "bin_seqs".to_string(),
                name: "Edits".to_string(),
                parent_id: None,
                media_paths: vec![],
                sequence_ids: vec!["seq_main".to_string()],
                ..Default::default()
            },
        ],
        media_assets: vec![
            MediaAsset {
                id: "asset_a".to_string(),
                name: "A001.mov".to_string(),
                path: "/media/A001.mov".to_string(),
                proxy_path: Some("/media/Proxies/A001_Proxy.mov".to_string()),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_24,
                duration_frames: 240,
                source_tc_frame: 86400,
                source_tc_string: "01:00:00:00".to_string(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![2],
                audio_track_mappings: vec![],
                color_space: Some("Rec. 709".to_string()),
                video_codec: Some("ProRes 422".to_string()),
                audio_codec: Some("PCM".to_string()),
                alpha_mode: AlphaMode::None,
                data_levels: DataLevels::Video,
                pixel_aspect_ratio: Some(4.0 / 3.0),
                rotation_deg: None,
                label_name: Some("Mango".to_string()),
                label_preset_index: Some(7),
                mark_in: Some(12),
                mark_out: Some(120),
                markers: vec![],
                metadata: BTreeMap::from([("Scene".into(), "4A".into())]),
                custom_metadata: BTreeMap::new(),
            },
            MediaAsset {
                id: "asset_b".to_string(),
                name: "B002.mov".to_string(),
                path: "/media/B002.mov".to_string(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_24,
                duration_frames: 240,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".to_string(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![1, 1],
                audio_track_mappings: vec![],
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
                markers: vec![],
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        sequences: vec![
            Sequence {
                id: "seq_mc".to_string(),
                name: "Interview_MC".to_string(),
                kind: SequenceKind::MulticamClip,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_24,
                duration_frames: 120,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![
                    Track {
                        index: 1,
                        kind: TrackKind::Video,
                        name: "Camera 1".to_string(),
                        clips: vec![Clip {
                            id: "mc_c1".to_string(),
                            name: "A001.mov".to_string(),
                            media_id: "asset_a".to_string(),
                            media_path: "/media/A001.mov".to_string(),
                            start_frame: 0,
                            end_frame: 120,
                            source_in_frame: 0,
                            source_out_frame: 120,
                            source_fps: Rational::FPS_24,
                            source_width: 1920,
                            source_height: 1080,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    Track {
                        index: 2,
                        kind: TrackKind::Video,
                        name: "Camera 2".to_string(),
                        clips: vec![Clip {
                            id: "mc_c2".to_string(),
                            name: "B002.mov".to_string(),
                            media_id: "asset_b".to_string(),
                            media_path: "/media/B002.mov".to_string(),
                            start_frame: 0,
                            end_frame: 120,
                            source_in_frame: 0,
                            source_out_frame: 120,
                            source_fps: Rational::FPS_24,
                            source_width: 1920,
                            source_height: 1080,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ],
                audio_tracks: vec![],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            },
            Sequence {
                id: "seq_main".to_string(),
                name: "Main Edit".to_string(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_24,
                duration_frames: 240,
                start_tc_frame: 86400,
                mark_in: Some(24),
                mark_out: Some(192),
                video_tracks: vec![
                    Track {
                        index: 1,
                        kind: TrackKind::Video,
                        name: "Video 1".to_string(),
                        clips: vec![
                            Clip {
                                id: "v1".to_string(),
                                name: "A001.mov".to_string(),
                                media_id: "asset_a".to_string(),
                                media_path: "/media/A001.mov".to_string(),
                                start_frame: 0,
                                end_frame: 96,
                                source_in_frame: 24,
                                source_out_frame: 120,
                                source_fps: Rational::FPS_24,
                                source_width: 1920,
                                source_height: 1080,
                                speed_percent: 200.0,
                                retime_interpolation: RetimeInterpolation::OpticalFlow,
                                link_group_id: Some("lg1".to_string()),
                                opacity: 90.0,
                                blend_mode: BlendMode::Screen,
                                motion: MotionTransform {
                                    scale: 120.0,
                                    scale_y: Some(110.0),
                                    position_x: 0.1,
                                    position_y: -0.05,
                                    rotation: 12.5,
                                    anchor_x: -0.1,
                                    anchor_y: 0.05,
                                    crop_left: 5.0,
                                    crop_right: 10.0,
                                    flip_h: true,
                                    ..Default::default()
                                },
                                lumetri_effects: vec![LumetriData {
                                    order: 0,
                                    display_name: "Color Grading".to_string(),
                                    exposure: Some(0.75),
                                    contrast: Some(18.0),
                                    saturation: Some(115.0),
                                    temperature: Some(-12.0),
                                    vibrance: Some(10.0),
                                    shadows_wheel: Some(ColorWheel {
                                        hue_deg: 210.0,
                                        luma: 0.45,
                                        saturation: 0.25,
                                    }),
                                    curves: Some(ColorCurves {
                                        luma: vec![
                                            ColorCurvePoint { x: 0.0, y: 0.0 },
                                            ColorCurvePoint { x: 0.5, y: 0.58 },
                                            ColorCurvePoint { x: 1.0, y: 1.0 },
                                        ],
                                        ..Default::default()
                                    }),
                                    hue_sat_curves: Some(HueSatCurves {
                                        hue_vs_sat: vec![
                                            ColorCurvePoint { x: 0.2, y: 0.3 },
                                            ColorCurvePoint { x: 0.7, y: -0.2 },
                                        ],
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                }],
                                effects: vec![EffectInstance {
                                    id: "fx1".to_string(),
                                    match_name: "fc.gaussian_blur".to_string(),
                                        display_name: "Gaussian Blur".to_string(),
                                    category: EffectCategory::Blur,
                                    media_kind: TrackKind::Video,
                                    enabled: true,
                                    is_intrinsic: false,
                                    is_animated: false,
                                    parameters: vec![EffectParameter {
                                        id: "blurriness".to_string(),
                                        name: "Blurriness".to_string(),
                                        value: "24".to_string(),
                                        is_animated: false,
                                    }],
                                    masks: vec![MaskLayer {
                                        name: "Face Mask".to_string(),
                                        blend_mode: MaskBlendMode::Add,
                                        inverted: false,
                                        enabled: true,
                                        opacity: 100.0,
                                        feather: 0.02,
                                        expansion: 0.005,
                                        geometry: MaskGeometry::Ellipse {
                                            center_x: 0.5,
                                            center_y: 0.4,
                                            radius_x: 0.15,
                                            radius_y: 0.2,
                                            rotation_deg: 0.0,
                                        },
                                        keyframes: vec![],
                                    }],
                                }],
                                ..Default::default()
                            },
                            Clip {
                                id: "v2_mc".to_string(),
                                name: "Interview_MC".to_string(),
                                media_id: "seq_mc".to_string(),
                                source_kind: ClipSourceKind::MulticamClip,
                                active_angle: Some("Camera 2".to_string()),
                                start_frame: 96,
                                end_frame: 168,
                                source_in_frame: 0,
                                source_out_frame: 72,
                                source_fps: Rational::FPS_24,
                                source_width: 1920,
                                source_height: 1080,
                                ..Default::default()
                            },
                        ],
                        transitions: vec![Transition {
                            name: "Cross Dissolve".to_string(),
                            effect_id: "Cross Dissolve".to_string(),
                            start_frame: 84,
                            end_frame: 108,
                            alignment: "CenterAtCut".to_string(),
                            parameters: BTreeMap::new(),
                        }],
                        ..Default::default()
                    },
                    Track {
                        index: 2,
                        kind: TrackKind::Video,
                        name: "Video 2".to_string(),
                        clips: vec![
                            Clip {
                                id: "title1".to_string(),
                                name: "Lower Third".to_string(),
                                source_kind: ClipSourceKind::Title,
                                start_frame: 12,
                                end_frame: 84,
                                source_fps: Rational::FPS_24,
                                source_width: 1920,
                                source_height: 1080,
                                title_data: Some(TitleData {
                                    text: "Jane Doe\nDirector".to_string(),
                                        kind: TitleKind::EssentialGraphic,
                                        style: TextStyle {
                                            font_family: Some("Inter".to_string()),
                                        font_style: Some("Bold".to_string()),
                                        font_size: Some(72.0),
                                        color_rgb: Some([255, 220, 40]),
                                        alignment: TextAlignment::Left,
                                        position_x: Some(0.15),
                                        position_y: Some(0.8),
                                        background_enabled: true,
                                        background_rgb: Some([10, 20, 30]),
                                        shadow_enabled: true,
                                        ..Default::default()
                                    },
                                }),
                                ..Default::default()
                            },
                            Clip {
                                id: "adj1".to_string(),
                                name: "Grade Layer".to_string(),
                                    source_kind: ClipSourceKind::AdjustmentLayer,
                                    start_frame: 96,
                                    end_frame: 168,
                                    source_fps: Rational::FPS_24,
                                    source_width: 1920,
                                    source_height: 1080,
                                    ..Default::default()
                                },
                                Clip {
                                    id: "matte1".to_string(),
                                name: "Red Matte".to_string(),
                                source_kind: ClipSourceKind::SolidColor,
                                start_frame: 168,
                                end_frame: 216,
                                source_fps: Rational::FPS_24,
                                source_width: 1920,
                                source_height: 1080,
                                solid_color: Some(SolidColorData {
                                    color_rgb: [200, 30, 40],
                                    alpha: 1.0,
                                }),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                ],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "Dialogue".to_string(),
                    audio_channels: 1,
                    output_bus_id: Some("bus_dx".to_string()),
                    volume_db: -2.5,
                    pan: -15.0,
                    clips: vec![Clip {
                        id: "a1".to_string(),
                        name: "A001.mov".to_string(),
                        media_id: "asset_a".to_string(),
                        media_path: "/media/A001.mov".to_string(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 96,
                        source_in_frame: 24,
                        source_out_frame: 120,
                        source_fps: Rational::FPS_24,
                        link_group_id: Some("lg1".to_string()),
                        volume_db: -4.5,
                        pan: 25.0,
                        pitch_semitones: -2.5,
                        audio_source_channels: vec![(1, 2)],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                subtitle_tracks: vec![SubtitleTrack {
                    index: 1,
                    name: "English".to_string(),
                    language: Some("en".to_string()),
                    enabled: true,
                    locked: false,
                    style: TextStyle {
                        font_family: Some("Inter".to_string()),
                            font_size: Some(54.0),
                            color_rgb: Some([255, 255, 255]),
                            alignment: TextAlignment::Center,
                            position_y: Some(0.9),
                            ..Default::default()
                        },
                        cues: vec![SubtitleCue {
                            id: "cue1".to_string(),
                        start_frame: 24,
                        end_frame: 72,
                        text: "Hello FilmCraft!".to_string(),
                        enabled: true,
                        style_override: None,
                    }],
                }],
                audio_buses: vec![
                    AudioBus {
                        id: "master".to_string(),
                            name: "Master".to_string(),
                        channels: 2,
                        is_main: true,
                        parent_bus_id: None,
                    },
                    AudioBus {
                        id: "bus_dx".to_string(),
                        name: "DX Bus".to_string(),
                        channels: 2,
                        is_main: false,
                        parent_bus_id: Some("master".to_string()),
                        },
                    ],
                    markers: vec![Marker {
                        frame: 48,
                        duration_frames: 12,
                        name: "Review".to_string(),
                    comment: "Check color".to_string(),
                        color: "Rose".to_string(),
                    scope: MarkerScope::Sequence,
                    marker_type: MarkerType::WebLink,
                    keywords: vec![],
                    extra: BTreeMap::from([
                        ("url".into(), "https://example.com".into()),
                        ("author".into(), "Editor".into()),
                    ]),
                }],
                metadata: BTreeMap::new(),
            },
        ],
        metadata: BTreeMap::from([("notes".into(), "Rough cut v1".into())]),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };
    orig.set_open_sequence_ids(&["seq_main".to_string()]);
    orig.set_active_sequence_id(Some("seq_main"));

    let (json, report) =
        encode_filmcraft_str(&orig, &ConversionOptions::default()).expect("encode should work");
    assert_eq!(report.sequences_converted, 2);
    assert!(report.grades_attached >= 1);
    assert!(report.video_clips_converted >= 5);
    assert!(report.audio_clips_converted >= 1);
    assert!(report.bins_created >= 2);

    // Verify valid envelope and schema version.
    let val: serde_json::Value = serde_json::from_str(&json).expect("valid json");
    assert_eq!(val["format"], FILMCRAFT_FORMAT_ID);
    assert_eq!(val["schema_version"], FILMCRAFT_SCHEMA_VERSION);

    let rt = parse_filmcraft_str(&json, "Fallback").expect("round-trip decode should work");
    assert_eq!(rt.name, "FilmCraft Roundtrip");
    assert_eq!(rt.metadata.get("notes").map(String::as_str), Some("Rough cut v1"));
    assert_eq!(rt.bins.len(), 2);
    assert_eq!(rt.media_assets.len(), 2);
    assert_eq!(
        rt.media_assets[0].proxy_path.as_deref(),
        Some("/media/Proxies/A001_Proxy.mov")
    );
    assert_eq!(rt.media_assets[0].alpha_mode, AlphaMode::None);
    assert_eq!(rt.media_assets[0].source_tc_frame, 86400);
    assert_eq!(rt.media_assets[0].mark_in, Some(12));
    assert_eq!(rt.media_assets[0].mark_out, Some(120));
    assert_eq!(rt.sequences.len(), 2);

    let main = rt
        .sequences
        .iter()
        .find(|s| s.name == "Main Edit")
        .expect("Main Edit sequence");
    assert_eq!(main.start_tc_frame, 86400);
    assert_eq!(main.mark_in, Some(24));
    assert_eq!(main.mark_out, Some(192));
    assert_eq!(main.audio_buses.len(), 2);
    assert_eq!(main.subtitle_tracks.len(), 1);
    assert_eq!(main.subtitle_tracks[0].cues[0].text, "Hello FilmCraft!");
    assert_eq!(main.markers.len(), 1);
    assert_eq!(main.markers[0].marker_type, MarkerType::WebLink);
    assert_eq!(
        main.markers[0].extra.get("url").map(String::as_str),
        Some("https://example.com")
    );
    assert_eq!(rt.active_sequence_id(), Some(main.id.as_str()));

    let v1 = &main.video_tracks[0].clips[0];
    assert!((v1.speed_percent - 200.0).abs() < 1e-4);
    assert_eq!(v1.retime_interpolation, RetimeInterpolation::OpticalFlow);
    assert_eq!(v1.blend_mode, BlendMode::Screen);
    assert!((v1.opacity - 90.0).abs() < 1e-4);
    assert!((v1.motion.scale - 120.0).abs() < 1e-4);
    assert!((v1.motion.scale_y.unwrap() - 110.0).abs() < 1e-4);
    assert!((v1.motion.position_x - 0.1).abs() < 1e-4);
    assert!((v1.motion.position_y - (-0.05)).abs() < 1e-4);
    assert!((v1.motion.rotation - 12.5).abs() < 1e-4);
    assert!((v1.motion.anchor_x - (-0.1)).abs() < 1e-4);
    assert!((v1.motion.anchor_y - 0.05).abs() < 1e-4);
    assert!((v1.motion.crop_left - 5.0).abs() < 1e-4);
    assert!((v1.motion.crop_right - 10.0).abs() < 1e-4);
    assert!(v1.motion.flip_h);
    assert!(!v1.motion.flip_v);

    // Lumetri round-trip
    assert_eq!(v1.lumetri_effects.len(), 1);
    let lum = &v1.lumetri_effects[0];
    assert!((lum.exposure.unwrap() - 0.75).abs() < 1e-4);
    assert!((lum.contrast.unwrap() - 18.0).abs() < 1e-4);
    assert!((lum.saturation.unwrap() - 115.0).abs() < 1e-4);
    assert!((lum.vibrance.unwrap() - 10.0).abs() < 1e-4);
    let sw = lum.shadows_wheel.expect("shadows wheel");
    assert!((sw.hue_deg - 210.0).abs() < 0.5);
    assert!((sw.luma - 0.45).abs() < 1e-3);
    assert!((sw.saturation - 0.25).abs() < 1e-3);
    assert!(lum.curves.as_ref().is_some_and(|c| c.luma.len() == 3));
    assert!(
        lum.hue_sat_curves
            .as_ref()
            .is_some_and(|h| h.hue_vs_sat.len() == 2
                && (h.hue_vs_sat[0].y - 0.3).abs() < 1e-3)
    );

    // Effect + Mask round-trip
    assert_eq!(v1.effects.len(), 1);
    assert_eq!(v1.effects[0].match_name, "fc.gaussian_blur");
        assert_eq!(v1.effects[0].masks.len(), 1);
        assert_eq!(v1.effects[0].masks[0].name, "Face Mask");
    assert!((v1.effects[0].masks[0].feather - 0.02).abs() < 1e-3);

    // Multicam clip round-trip
    let v2_mc = &main.video_tracks[0].clips[1];
    assert_eq!(v2_mc.source_kind, ClipSourceKind::MulticamClip);
    assert_eq!(v2_mc.active_angle.as_deref(), Some("Camera 2"));

    // Title, Adjustment Layer, Solid Color round-trip
    let title_clip = &main.video_tracks[1].clips[0];
    assert_eq!(title_clip.source_kind, ClipSourceKind::Title);
    let td = title_clip.title_data.as_ref().expect("title data");
    assert_eq!(td.text, "Jane Doe\nDirector");
        assert_eq!(td.style.alignment, TextAlignment::Left);
        assert!(td.style.background_enabled);
        assert!(td.style.shadow_enabled);

        assert_eq!(
            main.video_tracks[1].clips[1].source_kind,
            ClipSourceKind::AdjustmentLayer
        );
        let matte = &main.video_tracks[1].clips[2];
        assert_eq!(matte.source_kind, ClipSourceKind::SolidColor);
        assert_eq!(matte.solid_color.unwrap().color_rgb, [200, 30, 40]);

        // Audio track & clip round-trip
        let at = &main.audio_tracks[0];
        assert_eq!(at.audio_channels, 1);
        assert!((at.volume_db - (-2.5)).abs() < 1e-4);
        assert!((at.pan - (-15.0)).abs() < 1e-4);
        assert!(at.output_bus_id.is_some());
        let ac = &at.clips[0];
        assert!((ac.volume_db - (-4.5)).abs() < 1e-4);
        assert!((ac.pan - 25.0).abs() < 1e-4);
        assert!((ac.pitch_semitones - (-2.5)).abs() < 1e-4);
        assert_eq!(ac.audio_source_channels, vec![(1, 2)]);
        assert_eq!(ac.link_group_id, v1.link_group_id);
    }

    #[test]
    fn parses_envelope_without_format_field_and_rejects_foreign_json() {
        let v10 = r#"{"schema_version":10,"generator":"FilmCraft 0.1.0","project":{"name":"Before Search Bins","settings":{"renderer":"FilmCraft GPU Acceleration (wgpu)","video_display":"Timecode","audio_display_samples":true,"default_still_duration":1270080000000,"default_transition_duration_frames":24,"default_audio_transition_duration":254016000000},"root":{"id":0,"name":"Before Search Bins","children":[{"Bin":{"id":1,"name":"Selects","children":[]}}]},"items":{},"next_id":2}}"#;
    let p = parse_filmcraft_str(v10, "Fallback").expect("v10 without format field should load");
    assert_eq!(p.name, "Before Search Bins");
    assert_eq!(p.bins.len(), 1);
    assert_eq!(p.bins[0].name, "Selects");

    assert!(parse_filmcraft_str(r#"{"hello": 1}"#, "Bad").is_err());
    assert!(
        parse_filmcraft_str(r#"{"format":"other","schema_version":1,"project":{}}"#, "Bad")
            .is_err()
    );
}

#[test]
fn resolves_relative_media_and_saved_media_paths_fallback() {
    let dir = std::env::temp_dir().join(format!("fc_rel_test_{}", std::process::id()));
    let media_dir = dir.join("Media");
    let saved_dir = dir.join("Fallback");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::create_dir_all(&saved_dir).unwrap();
    let rel_file = media_dir.join("clip_rel.mov");
    let saved_file = saved_dir.join("clip_saved.mov");
    std::fs::write(&rel_file, b"ok").unwrap();
    std::fs::write(&saved_file, b"ok").unwrap();

    let fcproj_path = dir.join("edit.fcproj");
    let raw = serde_json::json!({
        "format": "filmcraft.project",
        "schema_version": 19,
        "project": {
            "name": "Paths",
            "settings": {},
            "root": { "id": 0, "name": "Paths", "children": [{ "Item": 1 }, { "Item": 2 }] },
            "items": {
                "1": {
                    "id": 1,
                    "name": "clip_rel.mov",
                    "label": "Iris",
                    "kind": {
                        "Media": {
                            "media": { "File": { "path": "Media/clip_rel.mov" } },
                            "info": { "name": "clip_rel.mov", "kind": "Movie", "duration": 254016000000_i64, "audio_streams": [], "container": "MOV" }
                        }
                    }
                },
                "2": {
                    "id": 2,
                    "name": "clip_saved.mov",
                    "label": "Iris",
                    "kind": {
                        "Media": {
                            "media": { "File": { "path": "Missing/clip_saved.mov" } },
                            "info": { "name": "clip_saved.mov", "kind": "Movie", "duration": 254016000000_i64, "audio_streams": [], "container": "MOV" }
                        }
                    }
                }
            },
            "next_id": 3,
            "saved_media_paths": {
                "2": { "media": saved_file.to_string_lossy().to_string() }
            }
        }
    });
    std::fs::write(&fcproj_path, serde_json::to_string(&raw).unwrap()).unwrap();

    let loaded = read_filmcraft_file(&fcproj_path).expect("read relative fcproj");
    assert_eq!(loaded.media_assets.len(), 2);
    assert_eq!(loaded.media_assets[0].path, rel_file.to_string_lossy());
    assert_eq!(loaded.media_assets[1].path, saved_file.to_string_lossy());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn round_trips_keyframes_speed_ramps_freeze_reverse_and_tracked_masks() {
    let orig = Project {
        name: "Animation Test".to_string(),
        source_format: NleFormat::FilmCraft,
        sequences: vec![Sequence {
            id: "s1".to_string(),
            name: "Anim".to_string(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_24,
            duration_frames: 144,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "Video 1".to_string(),
                clips: vec![
                    Clip {
                        id: "c_kf".to_string(),
                        name: "Animated.mov".to_string(),
                        media_id: "m1".to_string(),
                        media_path: "/media/Animated.mov".to_string(),
                        start_frame: 0,
                        end_frame: 48,
                        source_in_frame: 0,
                        source_out_frame: 48,
                        source_fps: Rational::FPS_24,
                        source_width: 1920,
                        source_height: 1080,
                        speed_keyframes: vec![
                            SpeedKeyframe::linear(0.0, 0.0),
                            SpeedKeyframe::linear(1.0, 2.0),
                            SpeedKeyframe::linear(2.0, 2.5),
                        ],
                        opacity: 20.0,
                        opacity_keyframes: vec![
                            ScalarKeyframe { time_sec: 0.0, value: 20.0, interpolation: Default::default() },
                            ScalarKeyframe { time_sec: 2.0, value: 100.0, interpolation: Default::default() },
                        ],
                        motion: MotionTransform {
                            position_keyframes: vec![
                                PointKeyframe { time_sec: 0.0, x: -0.2, y: 0.1, interpolation: Default::default() },
                                PointKeyframe { time_sec: 2.0, x: 0.2, y: -0.1, interpolation: Default::default() },
                            ],
                            scale_keyframes: vec![
                                ScalarKeyframe { time_sec: 0.0, value: 100.0, interpolation: Default::default() },
                                ScalarKeyframe { time_sec: 2.0, value: 150.0, interpolation: Default::default() },
                            ],
                            rotation_keyframes: vec![
                                ScalarKeyframe { time_sec: 0.0, value: 0.0, interpolation: Default::default() },
                                ScalarKeyframe { time_sec: 2.0, value: 45.0, interpolation: Default::default() },
                            ],
                            crop_left_keyframes: vec![
                                ScalarKeyframe { time_sec: 0.0, value: 0.0, interpolation: Default::default() },
                                ScalarKeyframe { time_sec: 2.0, value: 25.0, interpolation: Default::default() },
                            ],
                            has_keyframes: true,
                            ..Default::default()
                        },
                        effects: vec![EffectInstance {
                            id: "fx_m".to_string(),
                            match_name: "fc.mosaic".to_string(),
                            display_name: "Mosaic".to_string(),
                            category: EffectCategory::Stylize,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: vec![],
                            masks: vec![MaskLayer {
                                name: "Tracked Box".to_string(),
                                blend_mode: MaskBlendMode::Subtract,
                                inverted: true,
                                enabled: true,
                                opacity: 80.0,
                                feather: 0.01,
                                expansion: 0.0,
                                geometry: MaskGeometry::Quad {
                                    corners: [
                                        (0.2, 0.2),
                                        (0.4, 0.2),
                                        (0.4, 0.4),
                                        (0.2, 0.4),
                                    ],
                                },
                                keyframes: vec![
                                    MaskKeyframe {
                                        time_sec: 0.0,
                                        center_x: 0.3,
                                        center_y: 0.3,
                                        radius_x: 0.1,
                                        radius_y: 0.1,
                                        rotation_deg: 0.0,
                                        feather: None,
                                        homography: None,
                                    },
                                    MaskKeyframe {
                                        time_sec: 2.0,
                                        center_x: 0.7,
                                        center_y: 0.6,
                                        radius_x: 0.1,
                                        radius_y: 0.1,
                                        rotation_deg: 0.0,
                                        feather: None,
                                        homography: None,
                                    },
                                ],
                            }],
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c_freeze".to_string(),
                        name: "Freeze.mov".to_string(),
                        media_id: "m1".to_string(),
                        media_path: "/media/Animated.mov".to_string(),
                        start_frame: 48,
                        end_frame: 96,
                        source_in_frame: 10,
                        source_out_frame: 10,
                        source_fps: Rational::FPS_24,
                        speed_percent: 0.0,
                        ..Default::default()
                    },
                    Clip {
                        id: "c_rev".to_string(),
                        name: "Reverse.mov".to_string(),
                        media_id: "m1".to_string(),
                        media_path: "/media/Animated.mov".to_string(),
                        start_frame: 96,
                        end_frame: 144,
                        source_in_frame: 0,
                        source_out_frame: 48,
                        source_fps: Rational::FPS_24,
                        speed_percent: -100.0,
                        reversed: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "Audio 1".to_string(),
                clips: vec![Clip {
                    id: "a_kf".to_string(),
                    name: "Animated.mov".to_string(),
                    media_id: "m1".to_string(),
                    media_path: "/media/Animated.mov".to_string(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 48,
                    source_in_frame: 0,
                    source_out_frame: 48,
                    source_fps: Rational::FPS_24,
                    volume_keyframes: vec![
                        ScalarKeyframe { time_sec: 0.0, value: -12.0, interpolation: Default::default() },
                        ScalarKeyframe { time_sec: 2.0, value: 0.0, interpolation: Default::default() },
                    ],
                    pan_keyframes: vec![
                        ScalarKeyframe { time_sec: 0.0, value: -50.0, interpolation: Default::default() },
                        ScalarKeyframe { time_sec: 2.0, value: 50.0, interpolation: Default::default() },
                    ],
                    fade_in_frames: 6,
                    fade_out_frames: 6,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let (json, _) =
        encode_filmcraft_str(&orig, &ConversionOptions::default()).expect("encode anim");
    let rt = parse_filmcraft_str(&json, "Anim").expect("decode anim");
    let seq = &rt.sequences[0];
    let c0 = &seq.video_tracks[0].clips[0];
    assert_eq!(c0.motion.position_keyframes.len(), 2);
    assert!((c0.motion.position_keyframes[1].x - 0.2).abs() < 1e-4);
    assert!((c0.motion.position_keyframes[1].y - (-0.1)).abs() < 1e-4);
    assert_eq!(c0.motion.scale_keyframes.len(), 2);
    assert_eq!(c0.motion.rotation_keyframes.len(), 2);
    assert_eq!(c0.motion.crop_left_keyframes.len(), 2);
    assert_eq!(c0.opacity_keyframes.len(), 2);
    assert_eq!(c0.speed_keyframes.len(), 3);
    assert!((c0.speed_keyframes[1].source_sec - 2.0).abs() < 0.05);
    assert!((c0.speed_keyframes[2].source_sec - 2.5).abs() < 0.05);

    let mask = &c0.effects[0].masks[0];
    assert_eq!(mask.blend_mode, MaskBlendMode::Subtract);
    assert!(mask.inverted);
    assert_eq!(mask.keyframes.len(), 2);
    assert!((mask.keyframes[1].center_x - 0.7).abs() < 0.01);
    assert!((mask.keyframes[1].center_y - 0.6).abs() < 0.01);

    let c_freeze = &seq.video_tracks[0].clips[1];
    assert!(c_freeze.speed_percent.abs() < 1e-6);
    assert_eq!(c_freeze.source_in_frame, 10);

    let c_rev = &seq.video_tracks[0].clips[2];
    assert!(c_rev.reversed);
    assert!((c_rev.speed_percent - (-100.0)).abs() < 1e-4);

    let a0 = &seq.audio_tracks[0].clips[0];
    assert_eq!(a0.volume_keyframes.len(), 2);
    assert_eq!(a0.pan_keyframes.len(), 2);
    // Synthesized single-sided fade-in and fade-out transitions
    assert_eq!(seq.audio_tracks[0].transitions.len(), 2);
}

#[test]
fn filmcraft_audio_channel_one_based_and_conversion_options_honored() {
    let orig = Project {
        name: "OriginalName".into(),
        bins: vec![ProjectBin {
            id: "b1".into(),
            name: "Footage".into(),
            media_paths: vec!["/media/shot.mov".into()],
            ..Default::default()
        }],
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "shot.mov".into(),
            path: "/media/shot.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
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
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
                clips: vec![Clip {
                    id: "v1".into(),
                    name: "Shot".into(),
                    media_id: "m1".into(),
                    media_path: "/media/shot.mov".into(),
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: Rational::FPS_25,
                    enabled: true,
                    lumetri_effects: vec![LumetriData {
                        exposure: Some(1.0),
                        ..Default::default()
                    }],
                    markers: vec![Marker {
                        frame: 10,
                        name: "ClipMk".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            audio_tracks: vec![Track {
                index: 1,
                name: "A1".into(),
                kind: TrackKind::Audio,
                clips: vec![Clip {
                    id: "a1".into(),
                    name: "Shot".into(),
                    media_id: "m1".into(),
                    media_path: "/media/shot.mov".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: Rational::FPS_25,
                    enabled: true,
                    audio_channel: 1,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: vec![Marker {
                frame: 5,
                name: "SeqMk".into(),
                ..Default::default()
            }],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let opts = ConversionOptions {
        project_name: Some("OverrideName".into()),
        include_bins: false,
        include_markers: false,
        include_lumetri_grades: false,
        include_clip_colors: false,
        ..Default::default()
    };
    let (json, report) = encode_filmcraft_str(&orig, &opts).expect("encode");
    assert_eq!(report.bins_created, 0);
    assert_eq!(report.markers_written, 0);
    assert_eq!(report.grades_attached, 0);

    let rt = parse_filmcraft_str(&json, "Fallback").expect("decode");
    assert_eq!(rt.name, "OverrideName");
    assert!(rt.bins.is_empty());
    assert!(rt.sequences[0].markers.is_empty());
    assert!(rt.sequences[0].video_tracks[0].clips[0].markers.is_empty());
    assert!(rt.sequences[0].video_tracks[0].clips[0].lumetri_effects.is_empty());

    // 1-based audio_channel: 1 -> FilmCraft source_channels [0] -> audio_channel: 1 & [(1, 1)]
    let a1 = &rt.sequences[0].audio_tracks[0].clips[0];
    assert_eq!(a1.audio_channel, 1);
    assert_eq!(a1.audio_source_channels, vec![(1, 1)]);
}
