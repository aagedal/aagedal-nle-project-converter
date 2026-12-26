use nle_core::{ConversionOptions, NleFormat};
use nle_effects::{UserEffectDecisions, analyze_project_effects, apply_effect_decisions};

#[test]
fn roundtrips_tracked_masks_negative_wall_masks_censoring_fx_and_ofx_across_all_nles() {
    use nle_core::{
        AiMaskKind, AiMaskPrompt, AlphaMode, Clip, DataLevels, EffectCategory, EffectInstance,
        EffectParameter, MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset,
        MediaKind, Project, Rational, Sequence, SequenceKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;

    let dir = crate::common::fresh_temp_dir("aagedal_nle_masks_e2e_test");

    // Build a project with:
    // - Clip 1: Gaussian Blur with a manually-keyframed Ellipse face mask (Add)
    //           + a 4-corner perspective Quad wall mask (Subtract via Intersect+Inverted)
    // - Clip 2: Mosaic with a 3×3 homography-tracked Ellipse mask + AI Object Mask
    // - Clip 3: Third-party Redact Anonymizer (OFX) with parameters + Subtract wall mask
    let homography_t1 = [1.05, 0.02, 0.08, -0.01, 0.98, -0.04, 0.0, 0.0, 1.0];
    let project = Project {
        name: "Masks_And_Tracking_E2E".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "FaceTrack_Sample.MOV".into(),
            path: "/Media/FaceTrack_Sample.MOV".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_50,
            duration_frames: 2000,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: Some("hvc1".into()),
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
            id: "seq-mask".into(),
            name: "MaskSeq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 600,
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
                        id: "c-blur".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 200,
                        source_in_frame: 100,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        effects: vec![EffectInstance {
                            id: "fx-blur".into(),
                            match_name: "AE.Impact_Blur_FX".into(),
                            display_name: "Gaussian Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: true,
                            parameters: vec![EffectParameter {
                                id: "3".into(),
                                name: "Amount".into(),
                                value: "24".into(),
                                is_animated: false,
                            }],
                            masks: vec![
                                MaskLayer {
                                    name: "Face".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.01,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.35,
                                        center_y: 0.30,
                                        radius_x: 0.06,
                                        radius_y: 0.12,
                                        rotation_deg: -3.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.35,
                                            center_y: 0.30,
                                            radius_x: 0.06,
                                            radius_y: 0.12,
                                            rotation_deg: -3.0,
                                            feather: Some(0.01),
                                            homography: None,
                                        },
                                        MaskKeyframe {
                                            time_sec: 2.0,
                                            center_x: 0.62,
                                            center_y: 0.34,
                                            radius_x: 0.08,
                                            radius_y: 0.15,
                                            rotation_deg: 5.0,
                                            feather: Some(0.01),
                                            homography: None,
                                        },
                                    ],
                                },
                                MaskLayer {
                                    name: "Wall".into(),
                                    blend_mode: MaskBlendMode::Intersect,
                                    inverted: true, // Equivalent to Subtract!
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.005,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Quad {
                                        corners: [
                                            (0.52, 0.22),
                                            (0.84, 0.17),
                                            (0.83, 0.78),
                                            (0.50, 0.77),
                                        ],
                                    },
                                    keyframes: Vec::new(),
                                },
                            ],
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c-mosaic".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 200,
                        end_frame: 400,
                        source_in_frame: 100,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        effects: vec![EffectInstance {
                            id: "fx-mos".into(),
                            match_name: "AE.Impact_Mosaic_FX".into(),
                            display_name: "Mosaic".into(),
                            category: EffectCategory::Stylize,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: true,
                            parameters: vec![EffectParameter {
                                id: "4".into(),
                                name: "Num. Tiles".into(),
                                value: "48".into(),
                                is_animated: false,
                            }],
                            masks: vec![
                                MaskLayer {
                                    name: "HomographyFace".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.008,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.40,
                                        center_y: 0.35,
                                        radius_x: 0.07,
                                        radius_y: 0.11,
                                        rotation_deg: 0.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.40,
                                            center_y: 0.35,
                                            radius_x: 0.07,
                                            radius_y: 0.11,
                                            rotation_deg: 0.0,
                                            feather: Some(0.008),
                                            homography: Some([
                                                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
                                            ]),
                                        },
                                        MaskKeyframe {
                                            time_sec: 1.0,
                                            center_x: 0.48,
                                            center_y: 0.31,
                                            radius_x: 0.073,
                                            radius_y: 0.108,
                                            rotation_deg: -1.0,
                                            feather: Some(0.008),
                                            homography: Some(homography_t1),
                                        },
                                    ],
                                },
                                MaskLayer {
                                    name: "Object Mask".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.0,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::AiMask {
                                        ai_kind: AiMaskKind::ObjectMask,
                                        prompts: vec![AiMaskPrompt {
                                            time_sec: 0.5,
                                            x: 0.28,
                                            y: 0.57,
                                            positive: true,
                                        }],
                                        subject_hint: None,
                                    },
                                    keyframes: Vec::new(),
                                },
                            ],
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c-redact".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 400,
                        end_frame: 600,
                        source_in_frame: 100,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        effects: vec![EffectInstance {
                            id: "fx-redact".into(),
                            match_name: "me.aagedal.ofx.MultiLayerAnonymizer".into(),
                            display_name: "Redact Anonymizer".into(),
                            category: EffectCategory::Plugin,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: vec![
                                EffectParameter {
                                    id: "blurRadius".into(),
                                    name: "Blur Radius".into(),
                                    value: "35".into(),
                                    is_animated: false,
                                },
                                EffectParameter {
                                    id: "frostedGlass".into(),
                                    name: "Frosted Glass".into(),
                                    value: "true".into(),
                                    is_animated: false,
                                },
                            ],
                            masks: vec![MaskLayer {
                                name: "WallMask".into(),
                                blend_mode: MaskBlendMode::Subtract,
                                inverted: false,
                                enabled: true,
                                opacity: 100.0,
                                feather: 0.0,
                                expansion: 0.0,
                                geometry: MaskGeometry::Quad {
                                    corners: [
                                        (0.55, 0.25),
                                        (0.85, 0.25),
                                        (0.85, 0.75),
                                        (0.55, 0.75),
                                    ],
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
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    // 1. Apply effect decisions -> verify AI Mask triggers a review marker while Blur/Mosaic stay enabled!
    let mut mapped_for_drp = project.clone();
    let plan = analyze_project_effects(&mapped_for_drp, &[], NleFormat::DaVinciResolve);
    let summary = apply_effect_decisions(
        &mut mapped_for_drp,
        &plan,
        &UserEffectDecisions::default(),
        true,
    );
    assert!(summary.markers_injected >= 1);
    assert!(
        mapped_for_drp.sequences[0]
            .markers
            .iter()
            .any(|m| m.name.contains("AI Mask") && m.comment.contains("0.28,0.57"))
    );

    // 2. Write DaVinci Resolve .drp & re-read -> verify Power Windows, Subtract flag, tracking, homography, & third-party OFX!
    let drp_path = dir.join("masks.drp");
    nle_resolve::write_drp_file(&project, &drp_path, &ConversionOptions::default())
        .expect("write masks.drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read masks.drp");
    let drp_clips = &from_drp.sequences[0].video_tracks[0].clips;
    assert_eq!(drp_clips.len(), 3);

    // Clip 1: Gaussian Blur + tracked Circle (Add) + Quad wall mask (Subtract!)
    let blur_fx = &drp_clips[0].effects[0];
    assert_eq!(
        blur_fx.match_name,
        "com.blackmagicdesign.resolvefx.gaussianblur"
    );
    assert_eq!(blur_fx.masks.len(), 2);
    assert_eq!(blur_fx.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(blur_fx.masks[0].keyframes.len(), 2);
    assert!((blur_fx.masks[0].keyframes[0].center_x - 0.35).abs() < 0.01);
    assert!((blur_fx.masks[0].keyframes[1].center_x - 0.62).abs() < 0.01);
    assert_eq!(blur_fx.masks[1].blend_mode, MaskBlendMode::Subtract);
    assert!(!blur_fx.masks[1].inverted);
    assert!(matches!(
        blur_fx.masks[1].geometry,
        MaskGeometry::Quad { .. }
    ));

    // Clip 2: Mosaic Blur + Cloud-Tracker 3×3 homography keyframes!
    let mos_fx = &drp_clips[1].effects[0];
    assert_eq!(
        mos_fx.match_name,
        "com.blackmagicdesign.resolvefx.mosaicblur"
    );
    assert_eq!(mos_fx.masks.len(), 1);
    assert_eq!(mos_fx.masks[0].keyframes.len(), 2);
    assert!(mos_fx.masks[0].keyframes[1].homography.is_some());
    assert!((mos_fx.masks[0].keyframes[1].center_x - 0.50).abs() < 0.05);

    // Clip 3: Third-party Redact Anonymizer OFX (lowercased ID) + translated params + Subtract Quad!
    let red_fx = &drp_clips[2].effects[0];
    assert_eq!(red_fx.match_name, "me.aagedal.ofx.multilayeranonymizer");
    assert!(red_fx.parameters.iter().any(|p| p.name == "blurRadius"));
    assert!(
        red_fx
            .parameters
            .iter()
            .any(|p| p.name == "frostedGlass" && p.value == "true")
    );
    assert_eq!(red_fx.masks.len(), 1);
    assert_eq!(red_fx.masks[0].blend_mode, MaskBlendMode::Subtract);

    // 3. Write Premiere .prproj from Resolve IR & re-read -> verify AEMask2 Path, Tracker, BlendMode=Subtract, Impact Blur/Mosaic!
    let pr_path = dir.join("from_drp.prproj");
    nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write from_drp.prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read from_drp.prproj");
    let pr_clips = &from_pr.sequences[0].video_tracks[0].clips;
    let pr_blur = &pr_clips[0].effects[0];
    assert_eq!(pr_blur.match_name, "AE.Impact_Blur_FX");
    assert_eq!(pr_blur.masks.len(), 2);
    assert_eq!(pr_blur.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(pr_blur.masks[0].keyframes.len(), 2);
    assert!((pr_blur.masks[0].keyframes[1].center_x - 0.62).abs() < 0.02);
    assert_eq!(pr_blur.masks[1].blend_mode, MaskBlendMode::Subtract);
    let pr_mos = &pr_clips[1].effects[0];
    assert_eq!(pr_mos.match_name, "AE.Impact_Mosaic_FX");
    assert_eq!(pr_mos.masks.len(), 1);
    assert_eq!(pr_mos.masks[0].keyframes.len(), 2);
    assert!(pr_mos.masks[0].keyframes[1].homography.is_some());

    // 4. Write FCPXML .fcpxml & re-read -> verify <filter-video-mask>, blendMode="subtract", & tracked keyframes!
    let fcpxml_path = dir.join("from_pr.fcpxml");
    nle_interchange::write_fcpxml_file(
        &from_pr,
        &fcpxml_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write from_pr.fcpxml");
    let from_fcp = nle_interchange::read_fcpxml_file(&fcpxml_path).expect("read from_pr.fcpxml");
    let fcp_blur = &from_fcp.sequences[0].video_tracks[0].clips[0].effects[0];
    assert_eq!(fcp_blur.masks.len(), 2);
    assert_eq!(fcp_blur.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(fcp_blur.masks[0].keyframes.len(), 2);
    assert!((fcp_blur.masks[0].keyframes[1].center_x - 0.62).abs() < 0.02);
    assert_eq!(fcp_blur.masks[1].blend_mode, MaskBlendMode::Subtract);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_color_grade_power_windows_and_lumetri_effect_masks_across_resolve_and_premiere() {
    use nle_core::{
        AiMaskKind, AiMaskPrompt, Clip, ConversionOptions, LumetriData, MaskBlendMode,
        MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset, MediaKind, NleFormat, Project, Rational,
        Sequence, SequenceKind, Track, TrackKind,
    };
    use nle_effects::{UserEffectDecisions, analyze_project_effects, apply_effect_decisions};
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_color_power_windows_lumetri_masks_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Homography translating the subject mask +0.15 in X and -0.05 in Y across 2 seconds.
    let h_identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let h_shifted = [1.0, 0.0, 0.15, 0.0, 1.0, -0.05, 0.0, 0.0, 1.0];

    let project = Project {
        name: "PowerWindowLumetriMasks".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Interview.mov".into(),
            path: "/Media/Interview.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::new(25, 1),
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: Some("avc1".into()),
            audio_codec: Some("Linear PCM".into()),
            alpha_mode: Default::default(),
            data_levels: Default::default(),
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
            name: "ColorMaskSeq".into(),
            kind: SequenceKind::Timeline,
            frame_rate: Rational::new(25, 1),
            width: 1920,
            height: 1080,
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
                    // Clip 1: Primary grade + manually keyframed Circle Power Window + Subtract Linear Window
                    Clip {
                        id: "c1".into(),
                        name: "Interview.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_width: 1920,
                        source_height: 1080,
                        lumetri_effects: vec![LumetriData {
                            order: 0,
                            display_name: "Subject Pop".into(),
                            exposure: Some(0.55),
                            contrast: Some(18.0),
                            saturation: Some(112.0),
                            masks: vec![
                                MaskLayer {
                                    name: "Face Window".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.03,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.36,
                                        center_y: 0.42,
                                        radius_x: 0.12,
                                        radius_y: 0.20,
                                        rotation_deg: 0.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.36,
                                            center_y: 0.42,
                                            radius_x: 0.12,
                                            radius_y: 0.20,
                                            rotation_deg: 0.0,
                                            feather: Some(0.03),
                                            homography: None,
                                        },
                                        MaskKeyframe {
                                            time_sec: 2.0,
                                            center_x: 0.60,
                                            center_y: 0.48,
                                            radius_x: 0.14,
                                            radius_y: 0.22,
                                            rotation_deg: 0.0,
                                            feather: Some(0.03),
                                            homography: None,
                                        },
                                    ],
                                },
                                MaskLayer {
                                    name: "Foreground Cutout".into(),
                                    blend_mode: MaskBlendMode::Subtract,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.01,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Quad {
                                        corners: [
                                            (0.65, 0.15),
                                            (0.90, 0.15),
                                            (0.90, 0.85),
                                            (0.65, 0.85),
                                        ],
                                    },
                                    keyframes: Vec::new(),
                                },
                                // Also include a cache-backed AI mask to verify review-marker injection.
                                MaskLayer {
                                    name: "Magic Mask".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.0,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::AiMask {
                                        ai_kind: AiMaskKind::MagicMask,
                                        prompts: vec![AiMaskPrompt {
                                            time_sec: 0.5,
                                            x: 0.40,
                                            y: 0.50,
                                            positive: true,
                                        }],
                                        subject_hint: None,
                                    },
                                    keyframes: Vec::new(),
                                },
                            ],
                            is_animated: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    // Clip 2: Primary grade + 3×3 homography Cloud-Tracked Power Window
                    Clip {
                        id: "c2".into(),
                        name: "Interview.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_width: 1920,
                        source_height: 1080,
                        lumetri_effects: vec![LumetriData {
                            order: 0,
                            display_name: "Tracked Sky".into(),
                            temperature: Some(-12.0),
                            masks: vec![MaskLayer {
                                name: "Tracked Circle".into(),
                                blend_mode: MaskBlendMode::Add,
                                inverted: false,
                                enabled: true,
                                opacity: 100.0,
                                feather: 0.02,
                                expansion: 0.0,
                                geometry: MaskGeometry::Ellipse {
                                    center_x: 0.35,
                                    center_y: 0.50,
                                    radius_x: 0.10,
                                    radius_y: 0.15,
                                    rotation_deg: 0.0,
                                },
                                keyframes: vec![
                                    MaskKeyframe {
                                        time_sec: 0.0,
                                        center_x: 0.35,
                                        center_y: 0.50,
                                        radius_x: 0.10,
                                        radius_y: 0.15,
                                        rotation_deg: 0.0,
                                        feather: Some(0.02),
                                        homography: Some(h_identity),
                                    },
                                    MaskKeyframe {
                                        time_sec: 2.0,
                                        center_x: 0.50,
                                        center_y: 0.45,
                                        radius_x: 0.10,
                                        radius_y: 0.15,
                                        rotation_deg: 0.0,
                                        feather: Some(0.02),
                                        homography: Some(h_shifted),
                                    },
                                ],
                            }],
                            is_animated: true,
                            ..Default::default()
                        }],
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

    // 0. Effect planner flags the AI Magic Mask on the color grade node with a review marker.
    let mut mapped = project.clone();
    let plan = analyze_project_effects(&mapped, &[], NleFormat::PremierePro);
    let summary = apply_effect_decisions(&mut mapped, &plan, &UserEffectDecisions::default(), true);
    assert!(summary.markers_injected >= 1);
    assert!(mapped.sequences[0].markers.iter().any(|m| {
        m.name.contains("AI Mask")
            && m.comment.contains("Subject Pop")
            && m.comment.contains("0.40,0.50")
    }));

    // 1. Write DaVinci Resolve .drp & re-read -> Power Windows attach to lumetri_effects (no duplicate standalone effect).
    let drp_path = dir.join("color_windows.drp");
    nle_resolve::write_drp_file(&project, &drp_path, &ConversionOptions::default())
        .expect("write color_windows.drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read color_windows.drp");
    let drp_clips = &from_drp.sequences[0].video_tracks[0].clips;
    assert_eq!(drp_clips.len(), 2);

    assert!(
        drp_clips[0].effects.is_empty(),
        "graded Power Windows should not emit duplicate resolve.color.power_window"
    );
    let drp_g1 = &drp_clips[0].lumetri_effects[0];
    assert!((drp_g1.exposure.unwrap() - 0.55).abs() < 0.05);
    assert_eq!(drp_g1.masks.len(), 2);
    assert_eq!(drp_g1.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(drp_g1.masks[0].keyframes.len(), 2);
    assert!((drp_g1.masks[0].keyframes[0].center_x - 0.36).abs() < 0.01);
    assert!((drp_g1.masks[0].keyframes[1].center_x - 0.60).abs() < 0.01);
    assert_eq!(drp_g1.masks[1].blend_mode, MaskBlendMode::Subtract);
    assert!(matches!(drp_g1.masks[1].geometry, MaskGeometry::Quad { .. }));

    let drp_g2 = &drp_clips[1].lumetri_effects[0];
    assert_eq!(drp_g2.masks.len(), 1);
    assert_eq!(drp_g2.masks[0].keyframes.len(), 2);
    assert!(drp_g2.masks[0].keyframes[1].homography.is_some());
    assert!((drp_g2.masks[0].keyframes[1].center_x - 0.50).abs() < 0.05);

    // 2. Convert Resolve IR -> Premiere .prproj & re-read -> Lumetri Color carries AE.ADBE AEMask2 effect masks!
    let pr_path = dir.join("color_masks.prproj");
    nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write color_masks.prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read color_masks.prproj");
    let pr_clips = &from_pr.sequences[0].video_tracks[0].clips;
    assert_eq!(pr_clips.len(), 2);

    let pr_g1 = &pr_clips[0].lumetri_effects[0];
    assert!((pr_g1.exposure.unwrap() - 0.55).abs() < 0.05);
    assert_eq!(pr_g1.masks.len(), 2);
    assert_eq!(pr_g1.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(pr_g1.masks[0].keyframes.len(), 2);
    assert!((pr_g1.masks[0].keyframes[1].center_x - 0.60).abs() < 0.02);
    assert_eq!(pr_g1.masks[1].blend_mode, MaskBlendMode::Subtract);
    assert!(matches!(pr_g1.masks[1].geometry, MaskGeometry::Quad { .. }));

    let pr_g2 = &pr_clips[1].lumetri_effects[0];
    assert!((pr_g2.temperature.unwrap() - (-12.0)).abs() < 0.5);
    assert_eq!(pr_g2.masks.len(), 1);
    assert_eq!(pr_g2.masks[0].keyframes.len(), 2);
    assert!(pr_g2.masks[0].keyframes[1].homography.is_some());
    assert!((pr_g2.masks[0].keyframes[1].center_x - 0.50).abs() < 0.05);

    // 3. Round-trip Premiere IR -> DaVinci Resolve .drp & re-read -> Power Windows preserved back on the Color nodes!
    let drp_back_path = dir.join("color_windows_back.drp");
    nle_resolve::write_drp_file(&from_pr, &drp_back_path, &ConversionOptions::default())
        .expect("write color_windows_back.drp");
    let drp_back =
        nle_resolve::read_drp_file(&drp_back_path).expect("read color_windows_back.drp");
    let back_clips = &drp_back.sequences[0].video_tracks[0].clips;
    let back_g1 = &back_clips[0].lumetri_effects[0];
    assert_eq!(back_g1.masks.len(), 2);
    assert_eq!(back_g1.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(back_g1.masks[0].keyframes.len(), 2);
    assert!((back_g1.masks[0].keyframes[1].center_x - 0.60).abs() < 0.02);
    assert_eq!(back_g1.masks[1].blend_mode, MaskBlendMode::Subtract);

    let back_g2 = &back_clips[1].lumetri_effects[0];
    assert_eq!(back_g2.masks.len(), 1);
    assert_eq!(back_g2.masks[0].keyframes.len(), 2);
    assert!(back_g2.masks[0].keyframes[1].homography.is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_masked_color_curves_and_hue_sat_across_premiere_fcp_and_resolve() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_nle_pr_fcp_drp_curves_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let fps = Rational::FPS_25;
    let project = Project {
        name: "TriNleColorCurvesSuite".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "GradeShot.mov".into(),
            path: "/Media/GradeShot.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 250,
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
            id: "seq1".into(),
            name: "TriNleCurves".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 125,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 0,
                name: "V1".into(),
                kind: TrackKind::Video,
                audio_channels: 0,
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "GradeShot".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/GradeShot.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 125,
                    source_in_frame: 0,
                    source_out_frame: 125,
                    source_fps: fps,
                    source_width: 1920,
                    source_height: 1080,
                    enabled: true,
                    lumetri_effects: vec![LumetriData {
                        display_name: "Primary + Curves + HSL".into(),
                        exposure: Some(0.6),
                        contrast: Some(18.0),
                        saturation: Some(112.0),
                        curves: Some(ColorCurves {
                            luma: vec![
                                ColorCurvePoint { x: 0.0, y: 0.0 },
                                ColorCurvePoint { x: 0.25, y: 0.16 },
                                ColorCurvePoint { x: 0.75, y: 0.86 },
                                ColorCurvePoint { x: 1.0, y: 1.0 },
                            ],
                            red: vec![
                                ColorCurvePoint { x: 0.0, y: 0.0 },
                                ColorCurvePoint { x: 0.5, y: 0.60 },
                                ColorCurvePoint { x: 1.0, y: 1.0 },
                            ],
                            green: Vec::new(),
                            blue: Vec::new(),
                        }),
                        hue_sat_curves: Some(HueSatCurves {
                            hue_vs_sat: vec![
                                ColorCurvePoint { x: 0.15, y: 0.24 },
                                ColorCurvePoint { x: 0.65, y: -0.18 },
                            ],
                            hue_vs_hue: vec![ColorCurvePoint { x: 0.4, y: 0.10 }],
                            hue_vs_luma: Vec::new(),
                            luma_vs_sat: vec![
                                ColorCurvePoint { x: 0.0, y: 0.0 },
                                ColorCurvePoint { x: 0.5, y: 0.15 },
                                ColorCurvePoint { x: 1.0, y: 0.0 },
                            ],
                            sat_vs_sat: Vec::new(),
                            sat_vs_luma: Vec::new(),
                        }),
                        masks: vec![MaskLayer {
                            name: "Tracked Circle".into(),
                            enabled: true,
                            blend_mode: MaskBlendMode::Add,
                            inverted: false,
                            opacity: 1.0,
                            feather: 0.04,
                            expansion: 0.0,
                            geometry: MaskGeometry::Ellipse {
                                center_x: 0.40,
                                center_y: 0.50,
                                radius_x: 0.16,
                                radius_y: 0.20,
                                rotation_deg: 0.0,
                            },
                            keyframes: vec![
                                MaskKeyframe {
                                    time_sec: 0.0,
                                    center_x: 0.40,
                                    center_y: 0.50,
                                    radius_x: 0.16,
                                    radius_y: 0.20,
                                    rotation_deg: 0.0,
                                    feather: None,
                                    homography: None,
                                },
                                MaskKeyframe {
                                    time_sec: 3.0,
                                    center_x: 0.62,
                                    center_y: 0.46,
                                    radius_x: 0.16,
                                    radius_y: 0.20,
                                    rotation_deg: 0.0,
                                    feather: None,
                                    homography: None,
                                },
                            ],
                        }],
                        is_animated: true,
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
        }],
        ..Default::default()
    };

    // 1. Premiere .prproj write -> read preserves Primary, RGB Curves (PID 39), Hue/Sat Curves (PID 42..112), and tracked AEMask2!
    let pr_path = dir.join("tri.prproj");
    nle_premiere::write_prproj_file(&project, &pr_path, &ConversionOptions::default())
        .expect("write prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read prproj");
    let pr_lum = &from_pr.sequences[0].video_tracks[0].clips[0].lumetri_effects[0];
    assert!(pr_lum.curves.as_ref().is_some_and(|c| c.luma.len() == 4));
    assert!(
        pr_lum
            .hue_sat_curves
            .as_ref()
            .is_some_and(|h| h.hue_vs_sat.len() == 2 && h.luma_vs_sat.len() == 3)
    );
    assert_eq!(pr_lum.masks[0].keyframes.len(), 2);

    // 2. Premiere IR -> Final Cut Pro .fcpxml -> read preserves Color Adjustments, Color Curves, Hue/Sat Curves, and tracked Shape Mask!
    let fcp_path = dir.join("tri.fcpxml");
    nle_interchange::fcpxml::write_fcpxml_file(&from_pr, &fcp_path, &ConversionOptions::default())
        .expect("write fcpxml");
    let from_fcp = nle_interchange::fcpxml::read_fcpxml_file(&fcp_path).expect("read fcpxml");
    let fcp_lums = &from_fcp.sequences[0].video_tracks[0].clips[0].lumetri_effects;
    assert_eq!(fcp_lums.len(), 3);
    assert!((fcp_lums[0].exposure.unwrap() - 0.6).abs() < 0.05);
    assert_eq!(fcp_lums[0].masks[0].keyframes.len(), 2);
    assert!(
        fcp_lums[1]
            .curves
            .as_ref()
            .is_some_and(|c| c.luma.len() == 4 && (c.luma[1].y - 0.16).abs() < 0.01)
    );
    assert!(
        fcp_lums[2]
            .hue_sat_curves
            .as_ref()
            .is_some_and(|h| h.hue_vs_sat.len() == 2 && (h.hue_vs_sat[0].y - 0.24).abs() < 0.02)
    );

    // 3. FCP IR -> DaVinci Resolve .drp -> read preserves primary + RGB Curves + Hue/Sat/Luma Curves + tracked Power Windows!
    let drp_path = dir.join("tri.drp");
    nle_resolve::write_drp_file(&from_fcp, &drp_path, &ConversionOptions::default())
        .expect("write drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read drp");
    let drp_lums = &from_drp.sequences[0].video_tracks[0].clips[0].lumetri_effects;
    assert_eq!(drp_lums.len(), 3);
    assert!(
        drp_lums
            .iter()
            .any(|l| l.exposure.is_some_and(|e| (e - 0.6).abs() < 0.08)
                && l.masks.first().is_some_and(|m| m.keyframes.len() == 2))
    );
    assert!(
        drp_lums
            .iter()
            .any(|l| l.curves.as_ref().is_some_and(|c| c.luma.len() == 4
                && (c.luma[1].y - 0.16).abs() < 0.01))
    );
    assert!(
        drp_lums
            .iter()
            .any(|l| l.hue_sat_curves.as_ref().is_some_and(|h| {
                h.hue_vs_sat.len() == 2
                    && (h.hue_vs_sat[0].y - 0.24).abs() < 0.02
                    && h.luma_vs_sat.len() == 3
                    && (h.luma_vs_sat[1].y - 0.15).abs() < 0.02
            }))
    );

    let _ = std::fs::remove_dir_all(&dir);
}
