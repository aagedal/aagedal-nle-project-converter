use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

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

