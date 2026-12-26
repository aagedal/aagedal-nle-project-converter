#[test]
fn roundtrips_titles_subtitles_and_adjustment_layers_across_resolve_premiere_and_fcpxml() {
    use nle_core::{
        Clip, ClipSourceKind, ConversionOptions, LumetriData, MediaAsset, MediaKind, NleFormat,
        Project, Rational, Sequence, SequenceKind, SubtitleCue, SubtitleTrack, TextAlignment,
        TextStyle, TitleData, TitleKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_titles_subs_adj_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let project = Project {
        name: "TitlesSubsAdj".into(),
        source_format: NleFormat::DaVinciResolve,
        source_path: None,
        color_config: Default::default(),
        scale_to_frame_size: true,
        bins: Vec::new(),
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Interview.mxf".into(),
            path: "/Media/Interview.mxf".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 2000,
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
            id: "seq-1".into(),
            name: "Main_Timeline".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 600,
            start_tc_frame: 180_000,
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
                        id: "c1".into(),
                        name: "Interview.mxf".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mxf".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 600,
                        source_in_frame: 0,
                        source_out_frame: 600,
                        source_fps: Rational::FPS_50,
                        source_width: 1920,
                        source_height: 1080,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 2,
                    kind: TrackKind::Video,
                    name: "Adjustment Layer".into(),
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
                        id: "adj-1".into(),
                        name: "Adjustment Clip".into(),
                        source_kind: ClipSourceKind::AdjustmentLayer,
                        start_frame: 100,
                        end_frame: 400,
                        source_in_frame: 0,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 1920,
                        source_height: 1080,
                        opacity: 65.0,
                        lumetri_effects: vec![LumetriData {
                            order: 0,
                            display_name: "Lumetri Color".into(),
                            contrast: Some(25.0),
                            saturation: Some(120.0),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 3,
                    kind: TrackKind::Video,
                    name: "Titles".into(),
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
                            id: "t-basic".into(),
                            name: "Basic Title Text".into(),
                            source_kind: ClipSourceKind::Title,
                            start_frame: 0,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 200,
                            source_fps: Rational::FPS_50,
                            source_width: 1920,
                            source_height: 1080,
                            title_data: Some(TitleData {
                                text: "Basic Title Text".into(),
                                kind: TitleKind::Basic,
                                style: TextStyle {
                                    font_family: Some("Open Sans".into()),
                                    font_style: Some("Semibold".into()),
                                    font_size: Some(96.0),
                                    color_rgb: Some([255, 255, 255]),
                                    ..Default::default()
                                },
                            }),
                            ..Default::default()
                        },
                        Clip {
                            id: "t-fusion".into(),
                            name: "Text+ Title".into(),
                            source_kind: ClipSourceKind::Title,
                            start_frame: 250,
                            end_frame: 500,
                            source_in_frame: 0,
                            source_out_frame: 250,
                            source_fps: Rational::FPS_50,
                            source_width: 1920,
                            source_height: 1080,
                            title_data: Some(TitleData {
                                text: "Fusion Title\nLine Two æøå".into(),
                                kind: TitleKind::FusionTextPlus,
                                style: TextStyle {
                                    font_family: Some("Open Sans".into()),
                                    font_style: Some("Bold".into()),
                                    font_size: Some(72.0),
                                    color_rgb: Some([255, 255, 64]),
                                    alignment: TextAlignment::Left,
                                    position_x: Some(0.5),
                                    position_y: Some(0.25),
                                    shadow_enabled: true,
                                    ..Default::default()
                                },
                            }),
                            ..Default::default()
                        },
                    ],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
            audio_tracks: Vec::new(),
            subtitle_tracks: vec![SubtitleTrack {
                index: 1,
                name: "ST1".into(),
                language: Some("nb-no".into()),
                enabled: true,
                locked: false,
                style: TextStyle {
                    font_family: Some("Open Sans".into()),
                    font_style: Some("Bold".into()),
                    font_size: Some(48.0),
                    color_rgb: Some([255, 255, 64]),
                    alignment: TextAlignment::Center,
                    position_x: Some(0.5),
                    position_y: Some(0.89),
                    shadow_enabled: true,
                    template_name: Some("Yellow with Solid Shadow".into()),
                    ..Default::default()
                },
                cues: vec![
                    SubtitleCue {
                        id: "sub-1".into(),
                        start_frame: 46,
                        end_frame: 94,
                        text: "Kjører på med sitt.".into(),
                        enabled: true,
                        style_override: None,
                    },
                    SubtitleCue {
                        id: "sub-2".into(),
                        start_frame: 100,
                        end_frame: 220,
                        text: "Ingen tør å stille\nkritiske spørsmål.".into(),
                        enabled: true,
                        style_override: None,
                    },
                ],
            }],
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    // 1. Write & re-read Resolve .drp
    let drp_path = dir.join("test.drp");
    nle_resolve::write_drp_file(
        &project,
        &drp_path,
        &ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            ..Default::default()
        },
    )
    .expect("write .drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read .drp");
    let dseq = &from_drp.sequences[0];
    assert_eq!(dseq.video_tracks[1].clips[0].source_kind, ClipSourceKind::AdjustmentLayer);
    assert!((dseq.video_tracks[1].clips[0].opacity - 65.0).abs() < 0.5);
    assert!(!dseq.video_tracks[1].clips[0].lumetri_effects.is_empty());
    assert_eq!(dseq.video_tracks[2].clips.len(), 2);
    assert_eq!(dseq.video_tracks[2].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(
        dseq.video_tracks[2].clips[0]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Basic Title Text")
    );
    assert_eq!(
        dseq.video_tracks[2].clips[1]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Fusion Title\nLine Two æøå")
    );
    assert_eq!(dseq.subtitle_tracks.len(), 1);
    assert_eq!(dseq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(dseq.subtitle_tracks[0].cues[0].text, "Kjører på med sitt.");
    assert_eq!(
        dseq.subtitle_tracks[0].cues[1].text,
        "Ingen tør å stille\nkritiske spørsmål."
    );
    assert_eq!(
        dseq.subtitle_tracks[0].style.color_rgb,
        Some([255, 255, 64])
    );

    // 2. Convert Resolve IR -> Premiere Pro .prproj & re-read
    let pr_path = dir.join("from_drp.prproj");
    nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read .prproj");
    let pseq = &from_pr.sequences[0];
    // Synthetic clips should NOT pollute media_assets
    assert_eq!(from_pr.media_assets.len(), 1);
    assert_eq!(pseq.video_tracks[1].clips[0].source_kind, ClipSourceKind::AdjustmentLayer);
    assert!(!pseq.video_tracks[1].clips[0].lumetri_effects.is_empty());
    assert_eq!(pseq.video_tracks[2].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(
        pseq.video_tracks[2].clips[0]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Basic Title Text")
    );
    assert_eq!(
        pseq.video_tracks[2].clips[1]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Fusion Title\nLine Two æøå")
    );
    assert_eq!(pseq.subtitle_tracks.len(), 1);
    assert_eq!(pseq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(pseq.subtitle_tracks[0].cues[0].text, "Kjører på med sitt.");
    assert_eq!(
        pseq.subtitle_tracks[0].cues[1].text,
        "Ingen tør å stille\nkritiske spørsmål."
    );
    assert_eq!(
        pseq.subtitle_tracks[0].style.color_rgb,
        Some([255, 255, 64])
    );

    // 3. Convert Premiere IR -> FCPXML .fcpxml & re-read
    let fcp_path = dir.join("from_pr.fcpxml");
    nle_interchange::write_fcpxml_file(
        &from_pr,
        &fcp_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write .fcpxml");
    let from_fcp = nle_interchange::read_fcpxml_file(&fcp_path).expect("read .fcpxml");
    let fseq = &from_fcp.sequences[0];
    assert_eq!(fseq.video_tracks[1].clips[0].source_kind, ClipSourceKind::AdjustmentLayer);
    assert_eq!(fseq.video_tracks[2].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(
        fseq.video_tracks[2].clips[0]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Basic Title Text")
    );
    assert_eq!(fseq.subtitle_tracks.len(), 1);
    assert_eq!(fseq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(fseq.subtitle_tracks[0].cues[0].text, "Kjører på med sitt.");

    let _ = std::fs::remove_dir_all(&dir);
}
