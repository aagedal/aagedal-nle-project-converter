use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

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

