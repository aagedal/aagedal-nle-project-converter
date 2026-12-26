use crate::*;
use nle_core::Rational;

#[test]
fn roundtrips_titles_captions_adjustment_layer_geometry2_and_multimono_audio() {
    use nle_core::{
        Clip, ClipSourceKind, ConversionOptions, MediaAsset, MediaKind, MotionTransform,
        NleFormat, Project, Sequence, SequenceKind, SubtitleCue, SubtitleTrack, TextAlignment,
        TextStyle, TitleData, TitleKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;

    let asset = MediaAsset {
        id: "mxf-1".into(),
        name: "interview_4ch.mxf".into(),
        path: "/media/interview_4ch.mxf".into(),
        proxy_path: None,
        audio_stream_channels: Vec::new(),
        audio_track_mappings: Vec::new(),
        media_kind: MediaKind::Video,
        width: 1440,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 500,
        source_tc_frame: 0,
        source_tc_string: "00:00:00:00".into(),
        audio_channels: 4,
        audio_sample_rate: 48_000,
        color_space: None,
        video_codec: None,
        audio_codec: None,
        alpha_mode: nle_core::AlphaMode::Default,
        data_levels: nle_core::DataLevels::Auto,
        pixel_aspect_ratio: Some(4.0 / 3.0),
        rotation_deg: None,
        label_name: None,
        label_preset_index: None,
        mark_in: None,
        mark_out: None,
        markers: Vec::new(),
        metadata: BTreeMap::new(),
        custom_metadata: BTreeMap::new(),
    };

    let base_video = Clip {
        id: "v1".into(),
        name: "interview_4ch.mxf".into(),
        media_id: "mxf-1".into(),
        media_path: "/media/interview_4ch.mxf".into(),
        media_kind: MediaKind::Video,
        start_frame: 0,
        end_frame: 250,
        source_in_frame: 0,
        source_out_frame: 250,
        source_fps: Rational::FPS_25,
        source_width: 1440,
        source_height: 1080,
        link_group_id: Some("link-1".into()),
        ..Default::default()
    };

    let adj = Clip {
        id: "adj-1".into(),
        name: "Adjustment Clip".into(),
        source_kind: ClipSourceKind::AdjustmentLayer,
        start_frame: 50,
        end_frame: 200,
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        motion: MotionTransform {
            position_x: -0.02,
            position_y: -0.02,
            scale: 148.0,
            scale_y: Some(141.0),
            rotation: -4.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let title = Clip {
        id: "title-1".into(),
        name: "Hello Title".into(),
        source_kind: ClipSourceKind::Title,
        start_frame: 10,
        end_frame: 110,
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        title_data: Some(TitleData {
            text: "Hello Title".into(),
            kind: TitleKind::EssentialGraphic,
            style: TextStyle {
                font_family: Some("Helvetica".into()),
                font_size: Some(72.0),
                alignment: TextAlignment::Center,
                ..Default::default()
            },
        }),
        ..Default::default()
    };

    let mut audio_tracks = Vec::new();
    for ch in 1..=4u32 {
        let ac = Clip {
            id: format!("a{ch}"),
            name: "interview_4ch.mxf".into(),
            media_id: "mxf-1".into(),
            media_path: "/media/interview_4ch.mxf".into(),
            media_kind: MediaKind::Audio,
            start_frame: 0,
            end_frame: 250,
            source_in_frame: 0,
            source_out_frame: 250,
            source_fps: Rational::FPS_25,
            audio_channel: ch,
            enabled: ch != 3,
            link_group_id: Some("link-1".into()),
            ..Default::default()
        };
        audio_tracks.push(Track {
            index: ch as usize,
            name: format!("A{ch}"),
            kind: TrackKind::Audio,
            clips: vec![ac],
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
            transitions: Vec::new(),
            markers: Vec::new(),
        });
    }

    let seq = Sequence {
        id: "seq-1".into(),
        name: "Main".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 250,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![
            Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
                clips: vec![base_video],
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
                transitions: Vec::new(),
                markers: Vec::new(),
            },
            Track {
                index: 2,
                name: "V2".into(),
                kind: TrackKind::Video,
                clips: vec![title, adj],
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
                transitions: Vec::new(),
                markers: Vec::new(),
            },
        ],
        audio_tracks,
        subtitle_tracks: vec![SubtitleTrack {
            index: 1,
            name: "ST1".into(),
            language: Some("en-us".into()),
            style: TextStyle {
                font_family: Some("Helvetica".into()),
                font_size: Some(48.0),
                alignment: TextAlignment::Center,
                ..Default::default()
            },
            cues: vec![SubtitleCue {
                id: "c1".into(),
                start_frame: 10,
                end_frame: 80,
                text: "Line one\nLine two".into(),
                style_override: None,
                enabled: true,
            }],
            enabled: true,
            locked: false,
        }],
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let proj = Project {
        name: "Test".into(),
        source_format: NleFormat::FinalCutPro,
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

    let (xml, _report) =
        build_prproj_xml(&proj, &ConversionOptions::default()).expect("build prproj");

    // Adjustment Layer uses AE.ADBE Geometry2 (Transform), NOT intrinsic Motion, and is placed in Root Bin
    assert!(xml.contains("<MatchName>AE.ADBE Geometry2</MatchName>"));
    assert!(xml.contains("<DefaultMotion>true</DefaultMotion>"));
    assert!(xml.contains("<IsAdjustmentLayer>true</IsAdjustmentLayer>"));
    // Premiere Pro 2026 requires BinaryHash on base64 text/template/param blobs
    assert!(xml.contains("<FormattedTextData Encoding=\"base64\" BinaryHash=\""));
    assert!(xml.contains("<CaptionDataTemplateStyle Encoding=\"base64\" BinaryHash=\""));
    assert!(xml.contains("<StartKeyframeValue Encoding=\"base64\" BinaryHash=\""));
    // Anamorphic 1440x1080 MXF uses native OriginalPAR=4,3 on VideoStream and sequence FrameRect/1,1 on VCTI
    assert!(xml.contains("<OriginalPAR>4,3</OriginalPAR>"));
    assert!(!xml.contains("<IsPAROverridden>true</IsPAROverridden>"));
    assert!(!xml.contains("<PixelAspectRatio>13333,10000</PixelAspectRatio>"));
    // Multi-mono 4-channel MXF mapping
    assert!(xml.contains("<SecondaryIndex>1</SecondaryIndex>"));
    assert!(xml.contains("<SecondaryIndex>2</SecondaryIndex>"));
    assert!(xml.contains("<SecondaryIndex>3</SecondaryIndex>"));
    assert!(xml.contains("<OrigChGrp>3</OrigChGrp>"));
    assert!(xml.contains(r#"[{"channellabel":0},{"channellabel":0},{"channellabel":0},{"channellabel":0}]"#));

    let reread = parse_prproj_xml(&xml, "TestRT").expect("reread prproj");
    assert!(
        reread.media_assets[0]
            .pixel_aspect_ratio
            .is_some_and(|p| (p - 4.0 / 3.0).abs() < 1e-4)
    );
    let rseq = &reread.sequences[0];
    assert_eq!(rseq.subtitle_tracks.len(), 1);
    assert_eq!(rseq.subtitle_tracks[0].cues[0].text, "Line one\nLine two");
    let rtitle = rseq.video_tracks[1]
        .clips
        .iter()
        .find(|c| c.source_kind == ClipSourceKind::Title)
        .expect("title clip");
    assert_eq!(
        rtitle.title_data.as_ref().map(|t| t.text.as_str()),
        Some("Hello Title")
    );
    let rtitle_style = &rtitle.title_data.as_ref().unwrap().style;
    assert!(
        rtitle_style
            .position_x
            .is_some_and(|x| (x - 0.5).abs() < 1e-3),
        "expected centered title X ~0.5, got {:?}",
        rtitle_style.position_x
    );
    assert!(
        rtitle_style
            .position_y
            .is_some_and(|y| (y - 0.5).abs() < 1e-3),
        "expected centered title Y ~0.5, got {:?}",
        rtitle_style.position_y
    );
    let radj = rseq.video_tracks[1]
        .clips
        .iter()
        .find(|c| c.source_kind == ClipSourceKind::AdjustmentLayer)
        .expect("adjustment clip");
    assert!((radj.motion.scale - 148.0).abs() < 0.05);
    assert!((radj.motion.scale_y.unwrap() - 141.0).abs() < 0.05);
    assert!((radj.motion.rotation - (-4.0)).abs() < 0.05);
    assert!((radj.opacity - 100.0).abs() < 0.05);
    assert_eq!(rseq.audio_tracks.len(), 4);
    assert_eq!(rseq.audio_tracks[0].clips[0].audio_channel, 1);
    assert_eq!(rseq.audio_tracks[1].clips[0].audio_channel, 2);
    assert_eq!(rseq.audio_tracks[2].clips[0].audio_channel, 3);
    assert!(!rseq.audio_tracks[2].clips[0].enabled);
    assert_eq!(rseq.audio_tracks[3].clips[0].audio_channel, 4);

    // Verify exact Premiere Pro 2026 AE.ADBE Geometry2 ParameterIDs directly in XML
    // (prevents symmetric reader/writer drift where Uniform Scale=11 shifts Rotation onto Opacity=8).
    let doc = roxmltree::Document::parse(&xml).expect("parse generated prproj xml");
    let root = doc.root_element();
    let geom2 = root
        .children()
        .find(|n| {
            n.has_tag_name("VideoFilterComponent")
                && n.children()
                    .any(|c| c.has_tag_name("MatchName") && c.text() == Some("AE.ADBE Geometry2"))
        })
        .expect("AE.ADBE Geometry2 component");
    let mut by_id = std::collections::HashMap::new();
    for node in root.children().filter(|n| n.is_element()) {
        if let Some(id) = node.attribute("ObjectID") {
            by_id.insert(id, node);
        }
    }
    let params: Vec<(u32, String, String)> = geom2
        .descendants()
        .filter(|n| n.has_tag_name("Param"))
        .map(|p_ref| {
            let oref = p_ref.attribute("ObjectRef").unwrap();
            let p = by_id[oref];
            let pid: u32 = p
                .children()
                .find(|c| c.has_tag_name("ParameterID"))
                .and_then(|c| c.text())
                .unwrap()
                .parse()
                .unwrap();
            let name = p
                .children()
                .find(|c| c.has_tag_name("Name"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .to_string();
            let sk = p
                .children()
                .find(|c| c.has_tag_name("StartKeyframe"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .split(',')
                .nth(1)
                .unwrap_or("")
                .to_string();
            (pid, name, sk)
        })
        .collect();
    let pids: Vec<u32> = params.iter().map(|(pid, _, _)| *pid).collect();
    assert_eq!(
        pids,
        vec![1, 2, 11, 3, 4, 5, 6, 7, 8, 9, 10, 12],
        "AE.ADBE Geometry2 ParameterIDs must match Premiere Pro 2026 layout (Uniform Scale=11 at Index 2)"
    );
    assert_eq!(params[2].2, "false", "ParameterID 11 = Uniform Scale");
    assert_eq!(params[3].2, "141", "ParameterID 3 = Scale Height");
    assert_eq!(params[4].2, "148", "ParameterID 4 = Scale Width");
    assert_eq!(params[5].2, "0", "ParameterID 5 = Skew");
    assert_eq!(params[6].2, "0", "ParameterID 6 = Skew Axis");
    assert_eq!(params[7].2, "-4", "ParameterID 7 = Rotation");
    assert_eq!(params[8].2, "100", "ParameterID 8 = Opacity");
    assert_eq!(params[9].2, "true", "ParameterID 9 = Use Composition's Shutter Angle");
    assert_eq!(params[10].2, "0", "ParameterID 10 = Shutter Angle");
    assert_eq!(params[11].2, "0", "ParameterID 12 = Sampling");
}

#[test]
fn geometry2_reads_native_premiere_2026_uniform_scale_and_opacity() {
    use nle_core::{
        Clip, ClipSourceKind, ConversionOptions, MotionTransform, NleFormat, Project, Rational,
        Sequence, SequenceKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;

    // Build a valid adjustment-layer project, then patch its AE.ADBE Geometry2 opacity param
    // (ParameterID=8) to 65% and verify both uniform scale (ParameterID=11=true, ParameterID=3)
    // and Geometry2 Opacity (ParameterID=8) parse accurately.
    let adj = Clip {
        id: "adj-u".into(),
        name: "Adjustment Layer".into(),
        source_kind: ClipSourceKind::AdjustmentLayer,
        start_frame: 0,
        end_frame: 100,
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        motion: MotionTransform {
            scale: 125.0,
            rotation: 12.5,
            ..Default::default()
        },
        ..Default::default()
    };
    let seq = Sequence {
        id: "seq-g2".into(),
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
            name: "V1".into(),
            kind: TrackKind::Video,
            clips: vec![adj],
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
        name: "Geom2Test".into(),
        source_format: NleFormat::PremierePro,
        source_path: None,
        color_config: Default::default(),
        scale_to_frame_size: false,
        bins: Vec::new(),
        media_assets: Vec::new(),
        sequences: vec![seq],
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };
    let (xml, _) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
    // Simulate a user lowering AE.ADBE Geometry2 Opacity (ParameterID=8) to 65% in Premiere.
    let patched = xml.replace(
        "<Name>Opacity</Name>\n\t\t<ParameterID>8</ParameterID>\n\t\t<StartKeyframe>-91445760000000000,100,0,0,0,0,0,0</StartKeyframe>",
        "<Name>Opacity</Name>\n\t\t<ParameterID>8</ParameterID>\n\t\t<StartKeyframe>-91445760000000000,65,0,0,0,0,0,0</StartKeyframe>",
    );
    assert_ne!(xml, patched, "expected Geometry2 Opacity ParameterID=8 in XML");

    let reread = parse_prproj_xml(&patched, "Geom2RT").expect("parse");
    let clip = &reread.sequences[0].video_tracks[0].clips[0];
    assert!((clip.motion.scale - 125.0).abs() < 0.05);
    assert!(clip.motion.scale_y.is_none());
    assert!((clip.motion.rotation - 12.5).abs() < 0.05);
    assert!((clip.opacity - 65.0).abs() < 0.05);
}

#[test]
fn roundtrips_default_alpha_opacity_masks_untrimmed_keyframes_and_stereo_ch34() {
    use nle_core::*;
    use std::collections::BTreeMap;
    let mut proj = Project {
        name: "HighFixesRT".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Overlay.mov".into(),
            path: "/media/Overlay.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 250,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 4,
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
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 175,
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
                    name: "Overlay".into(),
                    media_id: "m1".into(),
                    media_path: "/media/Overlay.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 50,  // 2.0s on timeline
                    end_frame: 175,   // 7.0s on timeline (5.0s duration)
                    source_in_frame: 0, // untrimmed!
                    source_out_frame: 125,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    opacity: 100.0,
                    opacity_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 2.0,
                            value: 25.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 4.0,
                            value: 90.0,
                            interpolation: Default::default(),
                        },
                    ],
                    effects: vec![EffectInstance {
                        id: "op-mask".into(),
                        match_name: "AE.ADBE Opacity".into(),
                        display_name: "Opacity".into(),
                        category: EffectCategory::Transform,
                        media_kind: TrackKind::Video,
                        is_intrinsic: true,
                        is_animated: false,
                        enabled: true,
                        parameters: Vec::new(),
                        masks: vec![MaskLayer {
                            name: "Mask (1)".into(),
                            blend_mode: MaskBlendMode::Add,
                            inverted: false,
                            enabled: true,
                            opacity: 100.0,
                            feather: 0.01,
                            expansion: 0.0,
                            geometry: MaskGeometry::Ellipse {
                                center_x: 0.5,
                                center_y: 0.5,
                                radius_x: 0.2,
                                radius_y: 0.2,
                                rotation_deg: 0.0,
                            },
                            keyframes: Vec::new(),
                        }],
                    }],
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
                    id: "a1".into(),
                    name: "Overlay Ch3-4".into(),
                    media_id: "m1".into(),
                    media_path: "/media/Overlay.mov".into(),
                    media_kind: MediaKind::Audio,
                    audio_channel: 3,
                    start_frame: 50,
                    end_frame: 175,
                    source_in_frame: 0,
                    source_out_frame: 125,
                    source_fps: Rational::FPS_25,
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
    proj.media_assets[0].alpha_mode = AlphaMode::Default;

    let (xml, _rep) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
    assert!(xml.contains("<IgnoreAlpha>false</IgnoreAlpha>"));
    let reread = parse_prproj_xml(&xml, "HighFixesRT").expect("reread");
    // 1. AlphaMode::Default preserved
    assert_eq!(reread.media_assets[0].alpha_mode, AlphaMode::Default);
    let v = &reread.sequences[0].video_tracks[0].clips[0];
    // 2. Untrimmed clip keyframes stay at [2.0s, 4.0s] (not misclassified as timeline-domain [0s, 2s])
    assert_eq!(v.opacity_keyframes.len(), 2);
    assert!((v.opacity_keyframes[0].time_sec - 2.0).abs() < 1e-2);
    assert!((v.opacity_keyframes[1].time_sec - 4.0).abs() < 1e-2);
    // 3. Opacity mask survived round-trip
    assert!(
        v.effects
            .iter()
            .any(|e| e.match_name == "AE.ADBE Opacity" && !e.masks.is_empty()),
        "expected Opacity mask to round-trip"
    );
    // 4. Stereo audio clip on Ch 3-4 stayed stereo (not forced to Mono)
    assert_eq!(reread.sequences[0].audio_tracks[0].audio_channels, 2);
}

#[test]
fn premiere_roundtrips_edge_titles_adj_crop_mono_on_stereo_and_remap_kfs() {
    use nle_core::*;
    use std::collections::BTreeMap;
    let fps = Rational::FPS_25;
    let mut proj = Project {
        name: "Premiere_Fixes".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            MediaAsset {
                id: "vid-1".into(),
                name: "vid.mov".into(),
                path: "/media/vid.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                frame_rate: fps,
                width: 1080,
                height: 1920,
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
            },
            MediaAsset {
                id: "mono-1".into(),
                name: "voice.wav".into(),
                path: "/media/voice.wav".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                frame_rate: fps,
                width: 0,
                height: 0,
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
            id: "seq-1".into(),
            name: "Vertical_Test".into(),
            kind: SequenceKind::Timeline,
            width: 1080,
            height: 1920,
            frame_rate: fps,
            duration_frames: 200,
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
                        id: "clip-ramp".into(),
                        name: "RampClip".into(),
                        media_id: "vid-1".into(),
                        media_path: "/media/vid.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 100, // 4.0s
                        source_in_frame: 0,
                        source_out_frame: 200, // 8.0s -> 200% avg speed
                        source_fps: fps,
                        source_width: 1080,
                        source_height: 1920,
                        speed_percent: 200.0,
                        speed_keyframes: vec![
                            SpeedKeyframe::linear(0.0, 0.0),
                            SpeedKeyframe::linear(2.0, 2.0),
                            SpeedKeyframe::linear(4.0, 8.0),
                        ],
                        opacity: 0.0,
                        opacity_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 100.0,
                                interpolation: Default::default(),
                            },
                        ],
                        enabled: true,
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
                    clips: vec![
                        Clip {
                            id: "title-edge".into(),
                            name: "EdgeTitle".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Title,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: fps,
                            source_width: 1080,
                            source_height: 1920,
                            enabled: true,
                            opacity: 100.0,
                            title_data: Some(TitleData {
                                text: "Left Edge".into(),
                                kind: TitleKind::EssentialGraphic,
                                style: TextStyle {
                                    position_x: Some(0.20),
                                    position_y: Some(0.15),
                                    ..Default::default()
                                },
                            }),
                            ..Default::default()
                        },
                        Clip {
                            id: "adj-crop".into(),
                            name: "AdjCrop".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::AdjustmentLayer,
                            start_frame: 50,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: fps,
                            source_width: 1080,
                            source_height: 1920,
                            enabled: true,
                            opacity: 100.0,
                            motion: MotionTransform {
                                crop_left: 12.5,
                                crop_bottom: 20.0,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                    ],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 2, // Stereo track hosting a 1-channel mono WAV
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "aud-mono".into(),
                    name: "voice.wav".into(),
                    media_id: "mono-1".into(),
                    media_path: "/media/voice.wav".into(),
                    media_kind: MediaKind::Audio,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: fps,
                    audio_channel: 1,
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
        ..Default::default()
    };

    let (xml, _rep) =
        build_prproj_xml(&proj, &ConversionOptions::default()).expect("generate xml");
    // Mono WAV on Stereo track must NOT emit a 2nd SecondaryContentItem (out-of-bounds channel 1)
    let aud_clip_section = xml
        .split("<AudioClipTrackItem")
        .nth(1)
        .and_then(|s| s.split("</AudioClipTrackItem>").next())
        .expect("AudioClipTrackItem present");
    assert!(
        !aud_clip_section.contains("<SecondaryContentItem Index=\"1\""),
        "1-channel mono asset should not emit out-of-bounds SecondaryContentItem Index=1"
    );
    let rt = parse_prproj_xml(&xml, "Premiere_Fixes").expect("parse generated xml");
    let seq = &rt.sequences[0];

    // 1. Time-remapped clip keeps full 4.0s opacity fade (not squashed to 2.0s by 200% avg speed)
    let ramp_clip = &seq.video_tracks[0].clips[0];
    assert_eq!(ramp_clip.opacity_keyframes.len(), 2);
    assert!(
        (ramp_clip.opacity_keyframes[1].time_sec - 4.0).abs() < 0.05,
        "expected opacity keyframe at 4.0s, got {}",
        ramp_clip.opacity_keyframes[1].time_sec
    );

    // 2. Vertical sequence left-edge title preserves (0.20, 0.15) without clamping to box origin 0.0
    let title_clip = &seq.video_tracks[1].clips[0];
    let st = &title_clip.title_data.as_ref().expect("title_data").style;
    assert!(
        (st.position_x.unwrap() - 0.20).abs() < 0.01,
        "expected title x=0.20, got {:?}",
        st.position_x
    );
    assert!(
        (st.position_y.unwrap() - 0.15).abs() < 0.01,
        "expected title y=0.15, got {:?}",
        st.position_y
    );

    // 3. Adjustment Layer crop round-trips via AE.ADBE AECrop
    let adj_clip = &seq.video_tracks[1].clips[1];
    assert!((adj_clip.motion.crop_left - 12.5).abs() < 0.05);
    assert!((adj_clip.motion.crop_bottom - 20.0).abs() < 0.05);
    let _ = &mut proj;
}

#[test]
fn premiere_audio_rate_crop_softness_ellipse_rotation_freeze_and_channel_routing() {
    use nle_core::*;
    use std::collections::BTreeMap;
    // 1. Standalone audio clip in 25fps sequence keeps source_fps=25 and sample_rate from MediaFrameRate
    let sample_xml = sample_prproj_xml();
    let parsed = parse_prproj_xml(&sample_xml, "Sample_AudioRate").expect("parse sample");
    let audio_clip = parsed.sequences[0]
        .audio_tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .find(|c| c.name.contains("Dialogue_Lav"))
        .expect("Dialogue_Lav audio clip");
    assert_eq!(
        audio_clip.source_fps, parsed.sequences[0].frame_rate,
        "standalone audio clip should keep sequence fps rather than defaulting to 30fps"
    );
    let audio_asset = parsed
        .media_assets
        .iter()
        .find(|a| a.path.contains("Dialogue_Lav"))
        .expect("Dialogue_Lav asset");
    assert_eq!(audio_asset.audio_sample_rate, 48_000);

    // 2. Roundtrip inward negative crop_softness, rotated Ellipse mask, freeze frame,
    //    Windows/POSIX mismatched path casing, and explicit audio_source_channels [(1,2),(1,1)]
    let fps = Rational::FPS_25;
    let proj = Project {
        name: "PremiereReviewFixes".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "ClipA.mov".into(),
            path: "C:\\Media\\ClipA.mov".into(),
            proxy_path: None,
            audio_stream_channels: vec![2],
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: fps,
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
        }],
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Main".into(),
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
                        id: "adj".into(),
                        name: "AdjCrop".into(),
                        source_kind: ClipSourceKind::AdjustmentLayer,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
                        motion: MotionTransform {
                            crop_left: 10.0,
                            crop_softness: -25.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    Clip {
                        id: "freeze-mask".into(),
                        name: "FreezeMasked".into(),
                        media_path: "c:/media/clipa.mov".into(),
                        start_frame: 50,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 26,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: Some(fps.frames_to_adobe_ticks(25)),
                        source_out_ticks: Some(fps.frames_to_adobe_ticks(25) + 1),
                        source_fps: fps,
                        speed_percent: 0.0,
                        effects: vec![EffectInstance {
                            id: "blur".into(),
                            match_name: "AE.ADBE Gaussian Blur 2".into(),
                            display_name: "Gaussian Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: Vec::new(),
                            masks: vec![MaskLayer {
                                name: "RotEllipse".into(),
                                blend_mode: MaskBlendMode::Add,
                                inverted: false,
                                enabled: true,
                                opacity: 100.0,
                                feather: 0.0,
                                expansion: 0.0,
                                geometry: MaskGeometry::Ellipse {
                                    center_x: 0.5,
                                    center_y: 0.5,
                                    radius_x: 0.25,
                                    radius_y: 0.15,
                                    rotation_deg: 35.0,
                                },
                                keyframes: Vec::new(),
                            }],
                        }],
                        ..Default::default()
                    },
                ],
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
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "aud-swapped".into(),
                    name: "ClipA.mov".into(),
                    media_id: "m1".into(),
                    media_path: "c:/media/clipa.mov".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
                    audio_channel: 0,
                    audio_source_channels: vec![(1, 2), (1, 1)],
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

    let (xml, _rep) =
        build_prproj_xml(&proj, &ConversionOptions::default()).expect("build prproj");
    // Normalized path keys must not synthesize a duplicate stub MediaAsset
    assert_eq!(
        xml.matches("<FilePath>C:\\Media\\ClipA.mov</FilePath>").count()
            + xml.matches("<FilePath>c:/media/clipa.mov</FilePath>").count(),
        1,
        "expected only 1 Media FilePath for ClipA (no duplicate stub for mixed-slash/case path)"
    );
    // Freeze frame must emit OutPoint = InPoint + round(dur_ticks * 0.005), not InPoint + 1
    let expected_in = fps.frames_to_adobe_ticks(25);
    let expected_span =
        ((fps.frames_to_adobe_ticks(50) as f64) * 0.005).round() as i64;
    assert!(
        xml.contains(&format!("<OutPoint>{}</OutPoint>", expected_in + expected_span)),
        "freeze frame should compute OutPoint from 0.005 playback speed span"
    );
    // Swapped stereo audio_source_channels [(1,2), (1,1)] must emit SecondaryContent channels 1 then 0
    let rt = parse_prproj_xml(&xml, "RT").expect("parse prproj");
    let rt_adj = &rt.sequences[0].video_tracks[0].clips[0];
    assert!(
        (rt_adj.motion.crop_softness - (-25.0)).abs() < 0.05,
        "expected inward crop_softness -25.0, got {}",
        rt_adj.motion.crop_softness
    );
    let rt_mask = &rt.sequences[0].video_tracks[0].clips[1].effects[0].masks[0];
    match rt_mask.geometry {
        MaskGeometry::Ellipse { rotation_deg, .. } => {
            assert!(
                (rotation_deg - 35.0).abs() < 0.5,
                "expected ellipse rotation_deg ~35.0, got {rotation_deg}"
            );
        }
        ref other => panic!("expected Ellipse geometry, got {other:?}"),
    }
    let rt_aud = &rt.sequences[0].audio_tracks[0].clips[0];
    assert_eq!(
        rt_aud.audio_source_channels,
        vec![(1, 2), (1, 1)],
        "explicit swapped stereo channels should roundtrip"
    );
}
