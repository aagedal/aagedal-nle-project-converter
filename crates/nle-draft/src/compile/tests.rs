use super::audio::{apply_jl_cut_offsets, roll_trim_spine_audio};
use super::styling::parse_speed;
use super::*;
use crate::time::TimeValue;
use nle_core::Clip;

#[test]
fn parse_speed_rejects_out_of_range_values() {
    let mut diags = Vec::new();
    let (pct, rev, abs) = parse_speed(0.0001, "clip", &mut diags);
    assert_eq!((pct, rev, abs), (100.0, false, 1.0));
    assert!(diags.iter().any(|d| d.code == "INVALID_SPEED"));

    diags.clear();
    let (pct2, _, _) = parse_speed(5000.0, "clip", &mut diags);
    assert_eq!(pct2, 100.0);
    assert!(diags.iter().any(|d| d.code == "INVALID_SPEED"));

    diags.clear();
    let (pct3, rev3, abs3) = parse_speed(-2.0, "clip", &mut diags);
    assert!(diags.is_empty());
    assert_eq!((pct3, rev3, abs3), (200.0, true, 2.0));
}

#[test]
fn roll_trim_spine_audio_trims_correct_edge_for_reversed_clips() {
    // J-cut into reversed prev clip -> must advance prev.source_in_frame (not decrement source_out_frame)
    let mut clips = vec![
        Clip {
            id: "a1".into(),
            start_frame: 0,
            end_frame: 100,
            source_in_frame: 20,
            source_out_frame: 120,
            source_fps: Rational::FPS_25,
            speed_percent: 100.0,
            reversed: true,
            ..Default::default()
        },
        Clip {
            id: "a2".into(),
            start_frame: 80,
            end_frame: 180,
            source_in_frame: 0,
            source_out_frame: 100,
            source_fps: Rational::FPS_25,
            speed_percent: 100.0,
            reversed: true,
            ..Default::default()
        },
    ];
    roll_trim_spine_audio(&mut clips, Rational::FPS_25, &BTreeSet::new());
    assert_eq!(clips[0].end_frame, 80);
    assert_eq!(clips[0].source_in_frame, 40);
    assert_eq!(clips[0].source_out_frame, 120);

    // L-cut from prev into reversed cur clip -> must decrement cur.source_out_frame
    let mut l_clips = vec![
        Clip {
            id: "l1".into(),
            start_frame: 0,
            end_frame: 120,
            source_in_frame: 0,
            source_out_frame: 120,
            source_fps: Rational::FPS_25,
            speed_percent: 100.0,
            reversed: false,
            ..Default::default()
        },
        Clip {
            id: "l2".into(),
            start_frame: 100,
            end_frame: 200,
            source_in_frame: 0,
            source_out_frame: 100,
            source_fps: Rational::FPS_25,
            speed_percent: 100.0,
            reversed: true,
            ..Default::default()
        },
    ];
    let l_ids = BTreeSet::from(["l1".to_string()]);
    roll_trim_spine_audio(&mut l_clips, Rational::FPS_25, &l_ids);
    assert_eq!(l_clips[1].start_frame, 120);
    assert_eq!(l_clips[1].source_in_frame, 0);
    assert_eq!(l_clips[1].source_out_frame, 80);
}

#[test]
fn apply_jl_cut_offsets_adjusts_reversed_head_and_tail_handles() {
    let mut diags = Vec::new();
    // 20s (500f) clip @ 25fps, reversed, using [0..250] on timeline [100..350].
    // J-cut -1.0s (-25f) must extend source_out_frame from 250 -> 275 (not fail on source_in=0).
    let (a_start, a_end, a_in, a_out) = apply_jl_cut_offsets(
        100,
        350,
        0,
        250,
        500,
        Rational::FPS_25,
        Rational::FPS_25,
        1.0,
        true,
        Some(&TimeValue::Seconds(-1.0)),
        None,
        "seq.spine[0]",
        false,
        &mut diags,
    );
    assert!(diags.is_empty(), "expected no errors, got {diags:?}");
    assert_eq!((a_start, a_end, a_in, a_out), (75, 350, 0, 275));

    // L-cut +1.0s (+25f) on reversed [125..375] must extend source_in_frame from 125 -> 100.
    let (l_start, l_end, l_in, l_out) = apply_jl_cut_offsets(
        100,
        350,
        125,
        375,
        500,
        Rational::FPS_25,
        Rational::FPS_25,
        1.0,
        true,
        None,
        Some(&TimeValue::Seconds(1.0)),
        "seq.spine[0]",
        false,
        &mut diags,
    );
    assert!(diags.is_empty(), "expected no errors, got {diags:?}");
    assert_eq!((l_start, l_end, l_in, l_out), (100, 375, 100, 375));
}

#[test]
fn compile_fixes_clamped_negative_in_auto_track_collision_and_bwf_non25fps_tc() {
    let mut bwf_meta = BTreeMap::new();
    // 01:00:00.800 @ 48kHz = 172_838_400 samples
    bwf_meta.insert("BWF TimeReference".to_string(), "172838400".to_string());
    let manifest = MediaManifest {
        schema_version: 1,
        media_root: "/media".into(),
        assets: vec![
            AssetEntry {
                path: "ShotA.mov".into(),
                absolute_path: Some("/media/ShotA.mov".into()),
                kind: MediaKind::Video,
                duration_sec: 10.0,
                duration_frames: 300,
                fps: Some("30".into()),
                width: 1920,
                height: 1080,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                start_tc: Some("01:00:00:24".into()),
                start_tc_frame: 108_024,
                has_embedded_tc: true,
                audio_channels: 2,
                audio_sample_rate: 48_000,
                video_codec: None,
                audio_codec: None,
                color_space: None,
                is_vfr: false,
                transcript: None,
                metadata: BTreeMap::new(),
            },
            AssetEntry {
                path: "Zoom.wav".into(),
                absolute_path: Some("/media/Zoom.wav".into()),
                kind: MediaKind::Audio,
                duration_sec: 10.0,
                duration_frames: 250,
                fps: None,
                width: 0,
                height: 0,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                // 25fps-formatted BWF TC from prober (01:00:00.800 = :20 @ 25fps)
                start_tc: Some("01:00:00:20".into()),
                start_tc_frame: 90_020,
                has_embedded_tc: true,
                audio_channels: 2,
                audio_sample_rate: 48_000,
                video_codec: None,
                audio_codec: None,
                color_space: None,
                is_vfr: false,
                transcript: None,
                metadata: bwf_meta,
            },
        ],
        ..Default::default()
    };

    let spec_json = r#"{
        "name": "Fixes30p",
        "fps": "30",
        "sequences": [{
            "name": "Main",
            "spine": [
                { "media": "ShotA.mov", "in": -2.0, "duration": 5.0 }
            ],
            "video_tracks": [
                {
                    "name": "AutoOverlay",
                    "clips": [{ "media": "ShotA.mov", "at": 0.0, "in": 0.0, "out": 2.0 }]
                },
                {
                    "index": 2,
                    "name": "ExplicitV2",
                    "clips": [{ "title": { "text": "Hi" }, "at": 0.0, "duration": 2.0 }]
                }
            ],
            "audio_tracks": [
                {
                    "name": "AutoAudio",
                    "clips": [{ "media": "Zoom.wav", "at": 0.0, "in": 0.0, "out": 2.0 }]
                },
                {
                    "index": 2,
                    "name": "ExplicitA2",
                    "clips": [{ "media": "Zoom.wav", "at": 0.0, "in": 0.0, "out": 2.0 }]
                }
            ]
        }]
    }"#;
    let spec: DraftSpec = serde_json::from_str(spec_json).expect("parse spec");
    let opts = CompileOptions {
        clamp: true,
        ..Default::default()
    };
    let compiled = compile_draft(&spec, &manifest, Path::new("/media"), opts, None)
        .expect("compile draft");
    assert!(
        !compiled
            .report
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error),
        "expected no errors, got: {:?}",
        compiled.report.diagnostics
    );
    let proj = compiled.project;

    // 1. Clamped negative source_in (-2s, dur 5s -> [0..3s] = 90 frames @ 30fps) must have timeline dur 90f, not 150f!
    let spine_clip = &proj.sequences[0].video_tracks[0].clips[0];
    assert_eq!(spine_clip.source_in_frame, 0);
    assert_eq!(spine_clip.source_out_frame, 90);
    assert_eq!(spine_clip.duration_frames(), 90);

    // 2. Auto-assigned video & audio tracks must skip explicit index 2 -> V3 and A3 (no overlap/clobber!)
    assert_eq!(proj.sequences[0].video_tracks.len(), 3);
    assert_eq!(proj.sequences[0].video_tracks[1].index, 2);
    assert_eq!(proj.sequences[0].video_tracks[1].name, "ExplicitV2");
    assert_eq!(proj.sequences[0].video_tracks[2].index, 3);
    assert_eq!(proj.sequences[0].video_tracks[2].name, "AutoOverlay");
    assert_eq!(proj.sequences[0].audio_tracks.len(), 3);
    assert_eq!(proj.sequences[0].audio_tracks[1].index, 2);
    assert_eq!(proj.sequences[0].audio_tracks[1].name, "ExplicitA2");
    assert_eq!(proj.sequences[0].audio_tracks[2].index, 3);
    assert_eq!(proj.sequences[0].audio_tracks[2].name, "AutoAudio");

    // 3. BWF WAV at 01:00:00.800 in 30fps project must resolve to 108_024 frames ("01:00:00:24"), matching ShotA!
    let wav_asset = proj
        .media_assets
        .iter()
        .find(|a| a.name == "Zoom.wav")
        .expect("Zoom.wav asset");
    assert_eq!(wav_asset.source_tc_frame, 108_024);
    assert_eq!(wav_asset.source_tc_string, "01:00:00:24");
}

#[test]
fn clip_symbolic_marker_is_clip_local_and_invalid_fade_emits_diagnostic() {
    let manifest = MediaManifest {
        schema_version: 1,
        media_root: "/media".into(),
        assets: vec![AssetEntry {
            path: "A.mov".into(),
            absolute_path: Some("/media/A.mov".into()),
            kind: MediaKind::Video,
            duration_sec: 30.0,
            duration_frames: 750,
            fps: Some("25/1".into()),
            width: 1920,
            height: 1080,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            start_tc: None,
            start_tc_frame: 0,
            has_embedded_tc: false,
            audio_channels: 2,
            audio_sample_rate: 48_000,
            video_codec: None,
            audio_codec: None,
            color_space: None,
            is_vfr: false,
            transcript: None,
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };
    let spec: DraftSpec = serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "sequences": [
            {
                "name": "Edit",
                "fps": 25,
                "spine": [
                    { "id": "clip_a", "media": "A.mov", "in": 0.0, "out": 10.0 },
                    {
                        "id": "clip_b",
                        "media": "A.mov",
                        "in": 0.0,
                        "out": 10.0,
                        "fade_in": "1.5x",
                        "markers": [
                            { "at": "@clip_b+2.0", "name": "SymbolicBeat", "duration": "bad-dur" },
                            { "at": 1.0, "name": "LocalBeat" }
                        ]
                    }
                ]
            }
        ]
    }))
    .unwrap();
    let compiled = compile_draft(
        &spec,
        &manifest,
        Path::new("/media"),
        CompileOptions::default(),
        None,
    )
    .expect("compile");
    let clip_b = &compiled.project.sequences[0].video_tracks[0].clips[1];
    assert_eq!(clip_b.start_frame, 250);
    assert_eq!(clip_b.markers.len(), 2);
    // @clip_b+2.0 resolves to sequence frame 300 -> clip-local frame 50 (not 300!)
    assert_eq!(clip_b.markers[0].name, "SymbolicBeat");
    assert_eq!(clip_b.markers[0].frame, 50);
    assert_eq!(clip_b.markers[1].name, "LocalBeat");
    assert_eq!(clip_b.markers[1].frame, 25);

    assert!(
        compiled
            .report
            .diagnostics
            .iter()
            .any(|d| d.code == "INVALID_TIME" && d.path.as_deref().unwrap_or("").ends_with(".fade_in")),
        "expected INVALID_TIME for fade_in, got: {:?}",
        compiled.report.diagnostics
    );
    assert!(
        compiled
            .report
            .diagnostics
            .iter()
            .any(|d| d.code == "INVALID_TIME" && d.path.as_deref().unwrap_or("").ends_with(".duration")),
        "expected INVALID_TIME for marker duration, got: {:?}",
        compiled.report.diagnostics
    );
}
