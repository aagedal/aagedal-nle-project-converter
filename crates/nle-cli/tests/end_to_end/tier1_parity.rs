use nle_core::{ConversionOptions, NleFormat};
use nle_effects::{UserEffectDecisions, analyze_project_effects, apply_effect_decisions};

#[test]
fn tier1_premiere_resolve_df_interlaced_subframe_solid_morph_keyframes_roundtrip() {
    use nle_core::{
        ADOBE_TICKS_PER_SECOND, AlphaMode, Clip, ClipSourceKind, ConversionOptions, DataLevels,
        KeyframeInterpolation, MediaAsset, MediaKind, MotionTransform, NleFormat, PointKeyframe,
        Project, Rational, ScalarKeyframe, Sequence, SequenceKind, SolidColorData, Track,
        TrackKind, Transition,
    };
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join(format!(
        "aagedal_nle_tier1_parity_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let fps_25 = Rational::FPS_25;
    let frame_ticks_25 = fps_25.frames_to_adobe_ticks(1); // 10_160_640_000
    // Sub-frame audio cut: starts at frame 10 + 0.375 frames, ends at frame 60 + 0.625 frames
    let sub_start_ticks = 10 * frame_ticks_25 + (frame_ticks_25 * 3) / 8;
    let sub_end_ticks = 60 * frame_ticks_25 + (frame_ticks_25 * 5) / 8;

    let mut seq_main = Sequence {
        id: "seq-main".into(),
        name: "Main25p".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: fps_25,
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
                    name: "ShotA.mov".into(),
                    media_id: "m-vid".into(),
                    media_path: "/Media/ShotA.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 80,
                    source_in_frame: 0,
                    source_out_frame: 80,
                    source_fps: fps_25,
                    source_width: 1920,
                    source_height: 1080,
                    motion: MotionTransform {
                        scale: 100.0,
                        scale_keyframes: vec![
                            ScalarKeyframe::with_interpolation(
                                0.0,
                                100.0,
                                KeyframeInterpolation::Bezier,
                            ),
                            ScalarKeyframe::with_interpolation(
                                2.0,
                                150.0,
                                KeyframeInterpolation::Bezier,
                            ),
                        ],
                        position_keyframes: vec![
                            PointKeyframe::with_interpolation(
                                0.0,
                                0.0,
                                0.0,
                                KeyframeInterpolation::Hold,
                            ),
                            PointKeyframe::with_interpolation(
                                2.0,
                                0.25,
                                0.0,
                                KeyframeInterpolation::Linear,
                            ),
                        ],
                        has_keyframes: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Clip {
                    id: "v2".into(),
                    name: "Red Matte".into(),
                    source_kind: ClipSourceKind::SolidColor,
                    solid_color: Some(SolidColorData {
                        color_rgb: [0xAD, 0x1A, 0x1A],
                        alpha: 1.0,
                    }),
                    media_kind: MediaKind::Video,
                    start_frame: 80,
                    end_frame: 140,
                    source_in_frame: 0,
                    source_out_frame: 60,
                    source_fps: fps_25,
                    ..Default::default()
                },
            ],
            transitions: vec![Transition {
                name: "Morph Cut".into(),
                effect_id: "AE.ADBE MorphCut".into(),
                start_frame: 70,
                end_frame: 90,
                alignment: "center".into(),
                parameters: BTreeMap::new(),
            }],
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
            audio_channels: 1,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: -35.0,
            clips: vec![Clip {
                id: "a1".into(),
                name: "Voice.wav".into(),
                media_id: "m-aud".into(),
                media_path: "/Media/Voice.wav".into(),
                media_kind: MediaKind::Audio,
                source_kind: ClipSourceKind::Media,
                start_frame: 10,
                end_frame: 61,
                start_ticks: Some(sub_start_ticks),
                end_ticks: Some(sub_end_ticks),
                source_in_frame: 0,
                source_out_frame: 51,
                source_fps: fps_25,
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
    };
    seq_main.set_audio_sample_rate(Some(96_000));

    let mut seq_2997_ndf = Sequence {
        id: "seq-2997-ndf".into(),
        name: "NTSC_2997_NDF".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_29_97,
        duration_frames: 90,
        start_tc_frame: 107_892,
        mark_in: None,
        mark_out: None,
        video_tracks: Vec::new(),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    seq_2997_ndf.set_drop_frame(Some(false));

    let mut seq_5994_i_df = Sequence {
        id: "seq-5994-i-df".into(),
        name: "NTSC_5994i_DF".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_59_94,
        duration_frames: 120,
        start_tc_frame: 215_784,
        mark_in: None,
        mark_out: None,
        video_tracks: Vec::new(),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    seq_5994_i_df.set_drop_frame(Some(true));
    seq_5994_i_df.set_interlaced(true);

    let proj = Project {
        name: "Tier1Parity".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            MediaAsset {
                id: "m-vid".into(),
                name: "ShotA.mov".into(),
                path: "/Media/ShotA.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps_25,
                duration_frames: 200,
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
                id: "m-aud".into(),
                name: "Voice.wav".into(),
                path: "/Media/Voice.wav".into(),
                proxy_path: None,
                audio_stream_channels: vec![1],
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: fps_25,
                duration_frames: 200,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 1,
                audio_sample_rate: 96_000,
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
        sequences: vec![seq_main, seq_2997_ndf, seq_5994_i_df],
        ..Default::default()
    };

    // 1. Write Premiere (.prproj) -> Read back -> Verify 96kHz, DF/NDF, Interlaced, SolidColor, Mono Pan, Sub-frame ticks, Bezier/Hold, MorphCut
    let pr1 = dir.join("tier1_in.prproj");
    nle_premiere::write_prproj_file(
        &proj,
        &pr1,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write pr1");
    let p_in = nle_premiere::read_prproj_file(&pr1).expect("read pr1");

    let p_main = p_in.sequences.iter().find(|s| s.name == "Main25p").unwrap();
    assert_eq!(p_main.audio_sample_rate(), Some(96_000));
    assert!((p_main.audio_tracks[0].pan - (-35.0)).abs() < 0.2);
    assert_eq!(p_main.audio_tracks[0].clips[0].start_ticks, Some(sub_start_ticks));
    assert_eq!(p_main.audio_tracks[0].clips[0].end_ticks, Some(sub_end_ticks));
    assert_eq!(p_main.video_tracks[0].clips[1].source_kind, ClipSourceKind::SolidColor);
    assert_eq!(
        p_main.video_tracks[0].clips[1].solid_color.map(|c| c.color_rgb),
        Some([0xAD, 0x1A, 0x1A])
    );
    assert_eq!(p_main.video_tracks[0].transitions[0].effect_id, "AE.ADBE MorphCut");
    assert_eq!(
        p_main.video_tracks[0].clips[0].motion.scale_keyframes[0].interpolation,
        KeyframeInterpolation::Bezier
    );
    assert_eq!(
        p_main.video_tracks[0].clips[0].motion.position_keyframes[0].interpolation,
        KeyframeInterpolation::Hold
    );

    let p_ndf = p_in
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_2997_NDF")
        .unwrap();
    assert_eq!(p_ndf.drop_frame(), Some(false));
    assert!(!p_ndf.is_interlaced());

    let p_idf = p_in
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_5994i_DF")
        .unwrap();
    assert_eq!(p_idf.drop_frame(), Some(true));
    assert!(p_idf.is_interlaced());

    // 2. Convert Premiere -> Resolve (.drp) -> Read back
    let drp_path = dir.join("tier1_mid.drp");
    nle_resolve::write_drp_file(&p_in, &drp_path, &ConversionOptions::default())
        .expect("write drp");
    let d_mid = nle_resolve::read_drp_file(&drp_path).expect("read drp");

    let d_main = d_mid.sequences.iter().find(|s| s.name == "Main25p").unwrap();
    assert_eq!(d_main.video_tracks[0].clips[1].source_kind, ClipSourceKind::SolidColor);
    assert_eq!(
        d_main.video_tracks[0].clips[1].solid_color.map(|c| c.color_rgb),
        Some([0xAD, 0x1A, 0x1A])
    );
    assert_eq!(d_main.video_tracks[0].transitions[0].name, "Smooth Cut");
    assert_eq!(
        d_main.video_tracks[0].clips[0].motion.scale_keyframes[0].interpolation,
        KeyframeInterpolation::Bezier
    );
    // Hold step synthesized at frame 49 (before frame 50)
    assert!(
        d_main.video_tracks[0].clips[0].motion.position_keyframes.len() >= 3,
        "Hold keyframe should emit step hold point before transition in Resolve"
    );
    let d_aud = &d_main.audio_tracks[0].clips[0];
    let d_st = d_aud.start_ticks.expect("Resolve should preserve sub-frame start_ticks");
    let d_en = d_aud.end_ticks.expect("Resolve should preserve sub-frame end_ticks");
    let tol_ticks = ADOBE_TICKS_PER_SECOND / 10_000; // 0.1ms tolerance
    assert!(
        (d_st - sub_start_ticks).abs() < tol_ticks,
        "sub-frame start_ticks drifted: expected {sub_start_ticks}, got {d_st}"
    );
    assert!(
        (d_en - sub_end_ticks).abs() < tol_ticks,
        "sub-frame end_ticks drifted: expected {sub_end_ticks}, got {d_en}"
    );

    let d_ndf = d_mid
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_2997_NDF")
        .unwrap();
    assert_eq!(d_ndf.drop_frame(), Some(false));
    assert!(!d_ndf.is_interlaced());

    let d_idf = d_mid
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_5994i_DF")
        .unwrap();
    assert_eq!(d_idf.drop_frame(), Some(true));
    assert!(d_idf.is_interlaced());

    // 3. Convert Resolve -> Premiere (.prproj) -> Read back
    let pr2 = dir.join("tier1_out.prproj");
    nle_premiere::write_prproj_file(
        &d_mid,
        &pr2,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write pr2");
    let p_out = nle_premiere::read_prproj_file(&pr2).expect("read pr2");

    let p2_main = p_out.sequences.iter().find(|s| s.name == "Main25p").unwrap();
    assert_eq!(p2_main.video_tracks[0].clips[1].source_kind, ClipSourceKind::SolidColor);
    assert_eq!(
        p2_main.video_tracks[0].clips[1].solid_color.map(|c| c.color_rgb),
        Some([0xAD, 0x1A, 0x1A])
    );
    assert_eq!(p2_main.video_tracks[0].transitions[0].effect_id, "AE.ADBE MorphCut");
    assert_eq!(
        p2_main.video_tracks[0].clips[0].motion.scale_keyframes[0].interpolation,
        KeyframeInterpolation::Bezier
    );
    let p2_st = p2_main.audio_tracks[0].clips[0].start_ticks.expect("sub-frame start_ticks back in Premiere");
    assert!((p2_st - sub_start_ticks).abs() < tol_ticks);

    let p2_ndf = p_out
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_2997_NDF")
        .unwrap();
    assert_eq!(p2_ndf.drop_frame(), Some(false));
    let p2_idf = p_out
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_5994i_DF")
        .unwrap();
    assert_eq!(p2_idf.drop_frame(), Some(true));
    assert!(p2_idf.is_interlaced());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tier1_parity_review_regressions_unused_still_working_cs_transparent_video_and_openshot_mapping() {
    use nle_core::{
        Clip, ClipSourceKind, ColorConfig, EffectCategory, EffectInstance, EffectParameter,
        MediaAsset, MediaKind, Project, Rational, Sequence, SequenceKind, SolidColorData, Track,
        TrackKind,
    };

    let dir = crate::common::fresh_temp_dir("aagedal_nle_tier1_review_regressions");

    let fps = Rational::FPS_25;
    let proj = Project {
        name: "Tier1ReviewRegressions".into(),
        source_format: NleFormat::DaVinciResolve,
        color_config: ColorConfig {
            working_space: Some("ACEScct".into()),
            ..Default::default()
        },
        media_assets: vec![
            MediaAsset {
                id: "m_unused_still".into(),
                name: "UnusedLogo.png".into(),
                path: "/media/UnusedLogo.png".into(),
                proxy_path: None,
                media_kind: MediaKind::Image,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 125,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 0,
                audio_sample_rate: 0,
                audio_stream_channels: vec![],
                audio_track_mappings: vec![],
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: Default::default(),
                data_levels: Default::default(),
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: vec![],
                metadata: Default::default(),
                custom_metadata: Default::default(),
            },
            MediaAsset {
                id: "m_vid".into(),
                name: "Shot.mov".into(),
                path: "/media/Shot.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![2],
                audio_track_mappings: vec![],
                color_space: None,
                video_codec: Some("apcn".into()),
                audio_codec: Some("pcm".into()),
                alpha_mode: Default::default(),
                data_levels: Default::default(),
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: vec![],
                metadata: Default::default(),
                custom_metadata: Default::default(),
            },
        ],
        sequences: vec![Sequence {
            id: "seq_main".into(),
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
                kind: TrackKind::Video,
                name: "V1".into(),
                clips: vec![
                    Clip {
                        id: "c_vid".into(),
                        name: "Shot.mov".into(),
                        media_id: "m_vid".into(),
                        media_path: "/media/Shot.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
                        source_width: 1920,
                        source_height: 1080,
                        enabled: true,
                        effects: vec![EffectInstance {
                            id: "fx_rblur".into(),
                            match_name: "com.blackmagicdesign.resolvefx.gaussianblur".into(),
                            display_name: "Gaussian Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: vec![EffectParameter {
                                id: "radius".into(),
                                name: "Radius".into(),
                                value: "7.5".into(),
                                is_animated: false,
                            }],
                            masks: vec![],
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c_trnv".into(),
                        name: "Transparent Overlay".into(),
                        media_kind: MediaKind::Image,
                        source_kind: ClipSourceKind::SolidColor,
                        start_frame: 50,
                        end_frame: 100,
                        source_fps: fps,
                        enabled: true,
                        solid_color: Some(SolidColorData {
                            color_rgb: [0, 0, 0],
                            alpha: 0.0,
                        }),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: Default::default(),
        }],
        ..Default::default()
    };

    // 1. Unused still image in .drp must stay MediaKind::Image on round-trip
    let drp_path = dir.join("unused_still.drp");
    nle_resolve::write_drp_file(
        &proj,
        &drp_path,
        &ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            include_unused_media: true,
            ..Default::default()
        },
    )
    .expect("write drp");
    let drp_rt = nle_resolve::read_drp_file(&drp_path).expect("read drp");
    let unused_still = drp_rt
        .media_assets
        .iter()
        .find(|a| a.name == "UnusedLogo.png")
        .expect("unused still preserved");
    assert_eq!(unused_still.media_kind, MediaKind::Image);

    // 2. Resolve color_config.working_space -> Premiere <WorkingColorSpace>, and Transparent Video alpha == 0.0
    let pr_path = dir.join("from_resolve.prproj");
    nle_premiere::write_prproj_file(
        &proj,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write prproj");
    let pr_rt = nle_premiere::read_prproj_file(&pr_path).expect("read prproj");
    assert_eq!(
        pr_rt.sequences[0]
            .metadata
            .get(nle_core::META_SEQ_COLOR_SPACE)
            .map(String::as_str),
        Some("ACEScct")
    );
    let trnv_rt = &pr_rt.sequences[0].video_tracks[0].clips[1];
    assert_eq!(trnv_rt.source_kind, ClipSourceKind::SolidColor);
    assert!(
        trnv_rt
            .solid_color
            .is_some_and(|s| s.alpha.abs() < 1e-4),
        "Transparent Video should round-trip with alpha == 0.0, got {:?}",
        trnv_rt.solid_color
    );

    // 3. Resolve OFX Gaussian Blur mapped to OpenShot through effect mapper -> OpenShot Blur effect
    let mut for_osp = proj.clone();
    let plan = analyze_project_effects(&for_osp, &[], NleFormat::OpenShot);
    apply_effect_decisions(&mut for_osp, &plan, &UserEffectDecisions::default(), true);
    let osp_path = dir.join("from_resolve.osp");
    nle_pipeline::write_project(
        &for_osp,
        NleFormat::OpenShot,
        &osp_path,
        &ConversionOptions {
            target_format: NleFormat::OpenShot,
            ..Default::default()
        },
    )
    .expect("write osp");
    let osp_rt = nle_pipeline::load_project(&osp_path).expect("read osp");
    assert!(
        osp_rt.sequences[0].video_tracks[0].clips[0]
            .effects
            .iter()
            .any(|e| e.match_name == "openshot.Blur"),
        "Resolve OFX Gaussian Blur should map and write as openshot.Blur"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
