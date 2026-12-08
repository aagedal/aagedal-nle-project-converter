pub mod reader;
pub mod writer;

pub use reader::{EdlReader, parse_edl_str, read_edl_file};
pub use writer::{EdlWriter, write_edl_file};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;
    use std::fs;

    #[test]
    fn roundtrips_cmx3600_edl_with_dissolves_m2_speed_markers_and_source_paths() {
        let dir = std::env::temp_dir().join("aagedal_edl_roundtrip_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let edl_path = dir.join("conform.edl");

        let mut asset1_meta = BTreeMap::new();
        asset1_meta.insert("Tape Name".to_string(), "A001R1".to_string());

        let proj = Project {
            name: "EDL_Conform".into(),
            source_format: NleFormat::FinalCutPro,
            media_assets: vec![
                MediaAsset {
                    id: "m1".into(),
                    name: "A001_C001.mov".into(),
                    path: "/Volumes/RAID/Dailies/A001_C001.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 1920,
                    height: 1080,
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
                    metadata: asset1_meta,
                    custom_metadata: BTreeMap::new(),
                },
                MediaAsset {
                    id: "m2".into(),
                    name: "B002_SlowMo.mov".into(),
                    path: "/Volumes/RAID/Dailies/B002_SlowMo.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 1920,
                    height: 1080,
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
                id: "s1".into(),
                name: "FCP_Conform_Cut".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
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
                            name: "A001_C001.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/RAID/Dailies/A001_C001.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 25,
                            source_out_frame: 125,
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
                            audio_source_channels: Vec::new(),
                            link_group_id: None,
                            label_name: Some("Blue".into()),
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
                            id: "c2".into(),
                            name: "B002_SlowMo.mov".into(),
                            media_id: "m2".into(),
                            media_path: "/Volumes/RAID/Dailies/B002_SlowMo.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 100,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            speed_percent: 50.0,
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
                audio_tracks: vec![],
                subtitle_tracks: Vec::new(),
                audio_buses: vec![],
                markers: vec![Marker {
                    frame: 50,
                    duration_frames: 1,
                    name: "VFX Check".into(),
                    comment: "Remove boom mic".into(),
                    color: "Red".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let rep = write_edl_file(&proj, &edl_path, &ConversionOptions::default()).unwrap();
        assert_eq!(rep.sequences_converted, 1);
        assert_eq!(rep.video_clips_converted, 2);
        assert_eq!(rep.markers_written, 1);

        let raw = fs::read_to_string(&edl_path).unwrap();
        assert!(raw.contains("TITLE: FCP_Conform_Cut"));
        assert!(raw.contains("FCM: NON-DROP FRAME"));
        assert!(raw.contains("M2"));
        assert!(raw.contains("* FROM CLIP NAME: A001_C001.mov"));
        assert!(raw.contains("D    020"));

        let read_back = read_edl_file(&edl_path).expect("read back EDL");
        assert_eq!(read_back.source_format, NleFormat::Edl);
        assert_eq!(read_back.sequences.len(), 1);
        let seq = &read_back.sequences[0];
        assert_eq!(seq.name, "FCP_Conform_Cut");
        assert_eq!(seq.frame_rate, Rational::FPS_25);
        assert_eq!(seq.start_tc_frame, 90_000);

        let v1 = &seq.video_tracks[0];
        assert_eq!(v1.clips.len(), 2);
        assert_eq!(v1.clips[0].name, "A001_C001.mov");
        assert_eq!(
            v1.clips[0].media_path,
            "/Volumes/RAID/Dailies/A001_C001.mov"
        );
        assert_eq!(v1.clips[0].start_frame, 0);
        assert_eq!(v1.clips[0].end_frame, 100);
        assert_eq!(v1.clips[0].label_name.as_deref(), Some("Blue"));

        assert_eq!(v1.clips[1].name, "B002_SlowMo.mov");
        assert_eq!(v1.clips[1].start_frame, 100);
        assert_eq!(v1.clips[1].end_frame, 200);
        assert!((v1.clips[1].speed_percent - 50.0).abs() < 0.2);

        assert_eq!(v1.transitions.len(), 1);
        assert_eq!(v1.transitions[0].start_frame, 90);
        assert_eq!(v1.transitions[0].end_frame, 110);

        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].frame, 50);
        assert_eq!(seq.markers[0].name, "VFX Check");
        assert_eq!(seq.markers[0].color, "Red");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_real_world_resolve_and_avid_edl_with_blanks_audio_reverse_and_locators() {
        let edl = r#"TITLE: AVID_CONFORM_REEL1
FCM: NON-DROP FRAME

001  AX       V     C        01:00:05:00 01:00:09:00 01:00:00:00 01:00:04:00
* FROM CLIP NAME: Scene01_Take03.mxf
* LOC: 01:00:02:00 GREEN   Good performance

002  BL       V     C        00:00:00:00 00:00:02:00 01:00:04:00 01:00:06:00

003  AX       V     C        01:00:10:00 01:00:14:00 01:00:06:00 01:00:10:00
M2   AX       -024.0          01:00:10:00
* FROM CLIP NAME: Reverse_Action.mov

004  A002     AA    C        00:00:00:00 00:00:10:00 01:00:00:00 01:00:10:00
* FROM CLIP NAME: ProductionMix.wav
"#;
        let proj = parse_edl_str(edl, "Fallback").expect("parse Avid EDL");
        let seq = &proj.sequences[0];
        assert_eq!(seq.name, "AVID_CONFORM_REEL1");
        assert_eq!(seq.frame_rate, Rational::FPS_24);
        assert_eq!(seq.start_tc_frame, 86_400);

        // Blank event 002 leaves a 48-frame gap between clip 1 (0..96) and clip 2 (144..240)
        assert_eq!(seq.video_tracks[0].clips.len(), 2);
        assert_eq!(seq.video_tracks[0].clips[0].start_frame, 0);
        assert_eq!(seq.video_tracks[0].clips[0].end_frame, 96);
        assert_eq!(seq.video_tracks[0].clips[1].start_frame, 144);
        assert_eq!(seq.video_tracks[0].clips[1].end_frame, 240);
        assert!(seq.video_tracks[0].clips[1].reversed);
        assert!((seq.video_tracks[0].clips[1].speed_percent - 100.0).abs() < 0.2);

        // Audio track AA -> stereo audio clip
        assert_eq!(seq.audio_tracks.len(), 1);
        assert_eq!(seq.audio_tracks[0].clips[0].name, "ProductionMix.wav");

        // Avid * LOC: marker at 01:00:02:00 -> frame 48
        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].frame, 48);
        assert_eq!(seq.markers[0].color, "Green");
        assert_eq!(seq.markers[0].comment, "Good performance");
    }

    #[test]
    fn handles_utf8_non_ascii_edl_lines_without_panicking() {
        let edl = "TITLE: Økt_Å_Test\nFCM: NON-DROP FRAME\n\n\
                   001  AX       V     C        00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n\
                   * FROM CLIP NAME: Søndag_Å_Klipp.mov\n\
                   * ÅÆØ comment that previously sliced mid-UTF8-char\n";
        let proj = parse_edl_str(edl, "utf8_test").expect("parse utf-8 edl");
        assert_eq!(
            proj.sequences[0].video_tracks[0].clips[0].name,
            "Søndag_Å_Klipp.mov"
        );
    }

    #[test]
    fn exports_multiple_selected_timelines_as_separate_edl_files() {
        let dir = std::env::temp_dir().join("aagedal_edl_multi_timeline_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let base_out = dir.join("ShowExport.edl");

        let mk_seq = |id: &str, name: &str, kind: SequenceKind, clip_name: &str| Sequence {
            id: id.into(),
            name: name.into(),
            kind,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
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
                clips: vec![Clip {
                    id: format!("c_{id}"),
                    name: clip_name.into(),
                    media_id: format!("m_{id}"),
                    media_path: format!("/Media/{clip_name}"),
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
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
            name: "MultiShow".into(),
            source_format: NleFormat::PremierePro,
            sequences: vec![
                mk_seq("s1", "Ep01 / Main", SequenceKind::Timeline, "A001.mov"),
                mk_seq("s2", "Ep01 / Main", SequenceKind::Timeline, "B002.mov"),
                mk_seq("s3", "Trailer", SequenceKind::Timeline, "C003.mov"),
                mk_seq(
                    "helper",
                    "UnusedCompound",
                    SequenceKind::CompoundClip,
                    "D004.mov",
                ),
            ],
            ..Default::default()
        };

        let rep = write_edl_file(
            &proj,
            &base_out,
            &ConversionOptions {
                target_format: NleFormat::Edl,
                ..Default::default()
            },
        )
        .expect("multi-timeline EDL export");

        // All 3 regular timelines exported; helper CompoundClip omitted when regular timelines exist
        assert_eq!(rep.sequences_converted, 3);
        assert_eq!(rep.video_clips_converted, 3);
        assert!(rep.messages.iter().any(|m| m.code == "EDL_MULTI_FILE_EXPORT"));

        let f1 = dir.join("ShowExport_Ep01 _ Main.edl");
        let f2 = dir.join("ShowExport_Ep01 _ Main_2.edl");
        let f3 = dir.join("ShowExport_Trailer.edl");
        assert!(f1.exists(), "expected {f1:?} to exist");
        assert!(f2.exists(), "expected {f2:?} to exist");
        assert!(f3.exists(), "expected {f3:?} to exist");
        assert!(!base_out.exists(), "single base stub should not be created");
        assert_eq!(rep.output_path, f1.to_string_lossy());

        let r1 = read_edl_file(&f1).expect("read f1");
        let r2 = read_edl_file(&f2).expect("read f2");
        let r3 = read_edl_file(&f3).expect("read f3");
        assert_eq!(r1.sequences[0].video_tracks[0].clips[0].name, "A001.mov");
        assert_eq!(r2.sequences[0].video_tracks[0].clips[0].name, "B002.mov");
        assert_eq!(r3.sequences[0].video_tracks[0].clips[0].name, "C003.mov");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn edl_fade_in_out_asset_upgrade_and_gap_marker_formatting() {
        let edl = r#"TITLE: FADE_AND_UPGRADE
FCM: NON-DROP FRAME
* FPS: 24

001  AX       A1    C        00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
* FROM CLIP NAME: SharedMedia.mov

002  AX       V     D    012 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
* FROM CLIP NAME: SharedMedia.mov

003  BL       V     D    012 00:00:00:00 00:00:00:12 01:00:02:00 01:00:02:12
"#;
        let mut proj = parse_edl_str(edl, "fade_test").expect("parse edl");
        // Audio-first SharedMedia.mov must upgrade to Video once V event references it
        assert_eq!(proj.media_assets.len(), 1);
        assert_eq!(proj.media_assets[0].media_kind, MediaKind::Video);
        assert_eq!(proj.media_assets[0].width, 1920);
        assert_eq!(proj.media_assets[0].audio_channels, 1);

        let v1 = &proj.sequences[0].video_tracks[0];
        assert_eq!(v1.clips.len(), 1);
        // Fade-In from Black: clip starts at 0 (no half-transition shift) and Fade-Out extends end to 60
        assert_eq!(v1.clips[0].start_frame, 0);
        assert_eq!(v1.clips[0].source_in_frame, 0);
        assert_eq!(v1.clips[0].end_frame, 60);
        assert_eq!(v1.transitions.len(), 2);
        assert_eq!(v1.transitions[0].alignment, "start");
        assert_eq!(v1.transitions[1].alignment, "end");

        // Writer normalizes empty marker color and emits full Resolve metadata for gap markers too
        proj.sequences[0].markers.push(Marker {
            frame: 100,
            duration_frames: 5,
            name: "GapNote".into(),
            comment: "Gap comment".into(),
            color: "  ".into(),
            scope: MarkerScope::Sequence,
            ..Default::default()
        });
        let out = std::env::temp_dir().join(format!("nle_edl_gap_marker_{}.edl", std::process::id()));
        let _ = write_edl_file(
            &proj,
            &out,
            &ConversionOptions {
                target_format: NleFormat::Edl,
                include_markers: true,
                ..Default::default()
            },
        )
        .expect("write edl");
        let edl_out = fs::read_to_string(&out).expect("read edl");
        let _ = fs::remove_file(&out);
        assert!(edl_out.contains("BLUE    Gap comment |C:ResolveColorBlue |M:GapNote |D:5"));
    }

    #[test]
    fn edl_aud_channels_tab_fadeout_gap_m2_dissolve_and_stereo_aa_slot() {
        // 1. NONE + tab-separated AUD\t3\t4 sets non-zero audio_channels on A3/A4 tracks and asset
        //    and freeze-frame M2 000.0 entering a dissolve keeps source_in unshifted
        let edl = "\
TITLE: EDLReviewFixes
FCM: NON-DROP FRAME

001  A001     NONE  C        00:00:00:00 00:00:02:00 00:00:00:00 00:00:02:00
AUD\t3\t4
* FROM CLIP NAME: Boom34.wav

002  B001     V     C        00:00:00:00 00:00:02:00 00:00:00:00 00:00:02:00
002  B002     V     D    020 00:00:05:00 00:00:05:00 00:00:02:00 00:00:04:00
M2   B002     000.0                      00:00:05:00
";
        let proj = parse_edl_str(edl, "EDLReviewFixes").expect("parse edl");
        let boom_asset = proj
            .media_assets
            .iter()
            .find(|a| a.name == "Boom34.wav")
            .expect("Boom34 asset");
        assert!(boom_asset.audio_channels >= 2);
        assert!(proj.sequences[0].audio_tracks.iter().all(|t| t.audio_channels >= 1));
        let freeze_clip = &proj.sequences[0].video_tracks[0].clips[1];
        assert!((freeze_clip.speed_percent).abs() < 0.01);
        assert_eq!(
            freeze_clip.source_in_frame, 125,
            "freeze-frame entering a dissolve must not shift source_in_frame by half dissolve"
        );

        // 2. Writer: Fade-Out before gap must NOT trim Clip 0, and stereo A1 (AA) + A2 must emit A3 (not colliding A2)
        let fps = Rational::FPS_25;
        let p = Project {
            name: "FadeGapAndAA".into(),
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 300,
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
                            id: "c1".into(),
                            name: "Shot1".into(),
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: fps,
                            ..Default::default()
                        },
                        Clip {
                            id: "c2".into(),
                            name: "Shot2".into(),
                            start_frame: 200,
                            end_frame: 300,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: fps,
                            ..Default::default()
                        },
                    ],
                    transitions: vec![Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "Cross Dissolve".into(),
                        start_frame: 80,
                        end_frame: 100,
                        alignment: "end".into(),
                        parameters: BTreeMap::new(),
                    }],
                    markers: Vec::new(),
                }],
                audio_tracks: vec![
                    Track {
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
                            id: "a1".into(),
                            name: "StereoDial".into(),
                            media_kind: MediaKind::Audio,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: fps,
                            ..Default::default()
                        }],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                    Track {
                        index: 2,
                        name: "A2".into(),
                        kind: TrackKind::Audio,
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
                            id: "a2".into(),
                            name: "MonoSfx".into(),
                            media_kind: MediaKind::Audio,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: fps,
                            ..Default::default()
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
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!("nle_edl_fade_gap_aa_{}.edl", std::process::id()));
        write_edl_file(&p, &out, &ConversionOptions::default()).expect("write edl");
        let text = fs::read_to_string(&out).unwrap();
        let _ = fs::remove_file(&out);
        // Shot1 must run to 00:00:04:00 (frame 100), not truncated to 00:00:03:05 (frame 80)
        assert!(
            text.contains("00:00:00:00 00:00:04:00 00:00:00:00 00:00:04:00"),
            "fade-out before gap must not drop frames 80..100:\n{text}"
        );
        // Stereo track 1 uses AA (channels 1-2), so track 2 must use A3 (not colliding A2)
        assert!(text.contains(" AA "), "expected AA for stereo track 1:\n{text}");
        assert!(text.contains(" A3 "), "expected A3 for track 2 after AA:\n{text}");
        assert!(!text.contains(" A2 "), "track 2 must not collide on A2 after AA:\n{text}");
    }

    #[test]
    fn edl_combined_b_dissolve_shifts_only_tracks_with_preceding_clip() {
        // Event 1: video-only 0..100 (00:00:00:00..00:00:04:00 @ 25fps)
        // Event 2: B (V + A) D 020 starting at 00:00:04:00 (100..200)
        // Video has preceding clip -> shifted to midpoint 110; Audio has NO preceding clip -> stays at 100!
        let edl = "\
TITLE: CombinedB
FCM: NON-DROP FRAME

001  AX       V     C        00:00:00:00 00:00:04:00 00:00:00:00 00:00:04:00
* FROM CLIP NAME: ShotA.mov
002  AX       B     D    020 00:00:00:00 00:00:04:00 00:00:04:00 00:00:08:00
* FROM CLIP NAME: ShotB.mov
";
        let proj = parse_edl_str(edl, "CombinedB").expect("parse edl");
        let seq = &proj.sequences[0];
        let v_shot_b = &seq.video_tracks[0].clips[1];
        assert_eq!(v_shot_b.start_frame, 110);
        assert_eq!(v_shot_b.source_in_frame, 10);
        let a_shot_b = &seq.audio_tracks[0].clips[0];
        assert_eq!(
            a_shot_b.start_frame, 100,
            "audio fade-in with no preceding audio clip must NOT be shifted to video dissolve midpoint"
        );
        assert_eq!(a_shot_b.source_in_frame, 0);
    }
}
