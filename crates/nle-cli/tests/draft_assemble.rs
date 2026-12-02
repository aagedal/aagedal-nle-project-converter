use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn cli_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_nle-convert"))
}

fn temp_test_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nle_draft_test_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn cli_draft_schema_outputs_valid_json() {
    for kind in ["draft", "manifest", "nleproject"] {
        let out = Command::new(cli_bin())
            .args(["draft-schema", "--kind", kind])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "draft-schema --kind {kind} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(parsed.get("$schema").is_some());
        assert!(parsed.get("properties").is_some());
    }
}

#[test]
fn cli_assemble_multicam_multitrack_subtitles_roundtrips_to_native_nles() {
    let dir = temp_test_dir("roundtrip");

    // Write a Whisper JSON transcript with word timestamps for the multicam master audio
    let tr_dir = dir.join("Transcripts");
    std::fs::create_dir_all(&tr_dir).unwrap();
    let whisper_json = r#"{
        "language": "en",
        "segments": [
            {
                "start": 10.0,
                "end": 18.0,
                "text": "Welcome everyone to our multicam rough cut test.",
                "words": [
                    { "start": 10.2, "end": 10.8, "word": "Welcome" },
                    { "start": 10.8, "end": 11.4, "word": "everyone" },
                    { "start": 11.4, "end": 11.7, "word": "to" },
                    { "start": 11.7, "end": 12.0, "word": "our" },
                    { "start": 12.0, "end": 12.8, "word": "multicam" },
                    { "start": 12.8, "end": 13.3, "word": "rough" },
                    { "start": 13.3, "end": 13.7, "word": "cut" },
                    { "start": 13.7, "end": 14.3, "word": "test." }
                ]
            },
            {
                "start": 40.0,
                "end": 48.0,
                "text": "This second segment appears after the cut.",
                "words": [
                    { "start": 40.2, "end": 40.6, "word": "This" },
                    { "start": 40.6, "end": 41.1, "word": "second" },
                    { "start": 41.1, "end": 41.7, "word": "segment" },
                    { "start": 41.7, "end": 42.3, "word": "appears" },
                    { "start": 42.3, "end": 42.7, "word": "after" },
                    { "start": 42.7, "end": 43.0, "word": "the" },
                    { "start": 43.0, "end": 43.6, "word": "cut." }
                ]
            }
        ]
    }"#;
    std::fs::write(tr_dir.join("Master_WAV.whisper.json"), whisper_json).unwrap();

    // Write a pre-scanned MediaManifest (no ffprobe needed for this deterministic round-trip test)
    let manifest = nle_draft::MediaManifest {
        schema_version: 1,
        media_root: dir.to_string_lossy().into_owned(),
        assets: vec![
            nle_draft::AssetEntry {
                path: "CamA/A001_Wide.mov".into(),
                absolute_path: Some(dir.join("CamA/A001_Wide.mov").to_string_lossy().into_owned()),
                kind: nle_core::MediaKind::Video,
                duration_sec: 120.0,
                duration_frames: 3000,
                fps: Some("25".into()),
                width: 1920,
                height: 1080,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                start_tc: Some("01:00:00:00".into()),
                start_tc_frame: 90_000,
                has_embedded_tc: true,
                audio_channels: 2,
                audio_sample_rate: 48_000,
                video_codec: Some("apcn".into()),
                audio_codec: Some("Linear PCM".into()),
                color_space: Some("bt709".into()),
                is_vfr: false,
                transcript: None,
                metadata: BTreeMap::new(),
            },
            nle_draft::AssetEntry {
                path: "CamB/B001_Close.mov".into(),
                absolute_path: Some(dir.join("CamB/B001_Close.mov").to_string_lossy().into_owned()),
                kind: nle_core::MediaKind::Video,
                duration_sec: 120.0,
                duration_frames: 3000,
                fps: Some("25".into()),
                width: 1920,
                height: 1080,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                start_tc: Some("01:00:00:00".into()),
                start_tc_frame: 90_000,
                has_embedded_tc: true,
                audio_channels: 2,
                audio_sample_rate: 48_000,
                video_codec: Some("apcn".into()),
                audio_codec: Some("Linear PCM".into()),
                color_space: Some("bt709".into()),
                is_vfr: false,
                transcript: None,
                metadata: BTreeMap::new(),
            },
            nle_draft::AssetEntry {
                path: "Audio/Master_WAV.wav".into(),
                absolute_path: Some(dir.join("Audio/Master_WAV.wav").to_string_lossy().into_owned()),
                kind: nle_core::MediaKind::Audio,
                duration_sec: 120.0,
                duration_frames: 3000,
                fps: None,
                width: 0,
                height: 0,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                start_tc: Some("01:00:00:00".into()),
                start_tc_frame: 90_000,
                has_embedded_tc: true,
                audio_channels: 2,
                audio_sample_rate: 48_000,
                video_codec: None,
                audio_codec: Some("Linear PCM".into()),
                color_space: None,
                is_vfr: false,
                transcript: Some("Transcripts/Master_WAV.whisper.json".into()),
                metadata: BTreeMap::new(),
            },
            nle_draft::AssetEntry {
                path: "BRoll/Detail.mov".into(),
                absolute_path: Some(dir.join("BRoll/Detail.mov").to_string_lossy().into_owned()),
                kind: nle_core::MediaKind::Video,
                duration_sec: 30.0,
                duration_frames: 750,
                fps: Some("25".into()),
                width: 1920,
                height: 1080,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                start_tc: Some("00:00:00:00".into()),
                start_tc_frame: 0,
                has_embedded_tc: false,
                audio_channels: 0,
                audio_sample_rate: 0,
                video_codec: Some("apcn".into()),
                audio_codec: None,
                color_space: Some("bt709".into()),
                is_vfr: false,
                transcript: None,
                metadata: BTreeMap::new(),
            },
            nle_draft::AssetEntry {
                path: "Music/Bed.wav".into(),
                absolute_path: Some(dir.join("Music/Bed.wav").to_string_lossy().into_owned()),
                kind: nle_core::MediaKind::Audio,
                duration_sec: 180.0,
                duration_frames: 4500,
                fps: None,
                width: 0,
                height: 0,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                start_tc: Some("00:00:00:00".into()),
                start_tc_frame: 0,
                has_embedded_tc: false,
                audio_channels: 2,
                audio_sample_rate: 48_000,
                video_codec: None,
                audio_codec: Some("Linear PCM".into()),
                color_space: None,
                is_vfr: false,
                transcript: None,
                metadata: BTreeMap::new(),
            },
        ],
        unpaired_transcripts: Vec::new(),
        timecode_sync_groups: Vec::new(),
        warnings: Vec::new(),
    };
    let manifest_path = dir.join("manifest.json");
    std::fs::write(&manifest_path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();

    let draft_json = r#"{
        "schema_version": 1,
        "project_name": "Agent Rough Cut",
        "bins": "mirror_folders",
        "include_unused_media": true,
        "multicams": [
            {
                "id": "interview_mc",
                "name": "Interview_MC",
                "sync": "timecode",
                "default_audio_angle": "Master_WAV",
                "angles": [
                    { "name": "Cam A", "media": "CamA/A001_Wide.mov" },
                    { "name": "Cam B", "media": "CamB/B001_Close.mov" },
                    { "name": "Master_WAV", "media": "Audio/Master_WAV.wav", "video": false, "audio": true }
                ]
            }
        ],
        "sequences": [
            {
                "name": "Rough_Cut_v1",
                "start_tc": "01:00:00:00",
                "spine": [
                    {
                        "id": "part_1",
                        "multicam": "interview_mc",
                        "in": 10.0,
                        "out": 18.0,
                        "angle": "Cam A",
                        "cuts": [
                            { "at": 14.0, "angle": "Cam B" }
                        ],
                        "color": "blue"
                    },
                    {
                        "id": "part_2",
                        "multicam": "interview_mc",
                        "in": 40.0,
                        "out": 48.0,
                        "angle": "Cam B",
                        "color": "green"
                    }
                ],
                "video_tracks": [
                    {
                        "index": 2,
                        "name": "B-Roll",
                        "clips": [
                            {
                                "media": "BRoll/Detail.mov",
                                "in": 2.0,
                                "out": 6.0,
                                "at": { "ref": "part_2", "offset": 1.0 }
                            }
                        ]
                    },
                    {
                        "index": 3,
                        "name": "Titles",
                        "clips": [
                            {
                                "title": { "text": "Multicam Test", "preset": "lower_third" },
                                "at": "@part_1+0.5",
                                "duration": 3.0
                            }
                        ]
                    }
                ],
                "audio_tracks": [
                    {
                        "index": 2,
                        "name": "Music",
                        "channels": 2,
                        "clips": [
                            {
                                "media": "Music/Bed.wav",
                                "in": 0.0,
                                "at": 0.0,
                                "end": "@part_2.end",
                                "volume_db": -16.0,
                                "fade_in": 1.0,
                                "fade_out": 1.5,
                                "duck_under_spine_db": -8.0
                            }
                        ]
                    }
                ],
                "subtitles": {
                    "name": "English",
                    "language": "en-us",
                    "auto_from_transcripts": true
                },
                "markers": [
                    { "at": "@part_1", "name": "Intro", "color": "green" },
                    { "at": "@part_2", "name": "Section 2", "color": "yellow" }
                ]
            }
        ]
    }"#;
    let draft_path = dir.join("draft.json");
    std::fs::write(&draft_path, draft_json).unwrap();

    // 1. Validate via stdin (`-`) with --validate-only --json
    let mut child = Command::new(cli_bin())
        .args([
            "assemble",
            "-",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--validate-only",
            "--json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(draft_json.as_bytes()).unwrap();
    let val_out = child.wait_with_output().unwrap();
    assert!(
        val_out.status.success(),
        "validate-only failed: {}",
        String::from_utf8_lossy(&val_out.stderr)
    );
    let val_json: serde_json::Value = serde_json::from_slice(&val_out.stdout).unwrap();
    assert_eq!(val_json["valid"], true);
    assert_eq!(val_json["draft_report"]["multicams_compiled"], 1);
    assert_eq!(val_json["draft_report"]["sequences"][1]["subtitle_cues"], 2);

    // 2. Assemble directly to .drp, .prproj, .fcpxml, .kdenlive, .otio, .nleproject, .nleprojz and read back!
    let drp_out = dir.join("rough.drp");
    let prproj_out = dir.join("rough.prproj");
    let fcpxml_out = dir.join("rough.fcpxml");
    let kdenlive_out = dir.join("rough.kdenlive");
    let otio_out = dir.join("rough.otio");
    let nleproj_out = dir.join("rough.nleproject");
    let nleprojz_out = dir.join("rough.nleprojz");

    for out_path in [
        &drp_out,
        &prproj_out,
        &fcpxml_out,
        &kdenlive_out,
        &otio_out,
        &nleproj_out,
        &nleprojz_out,
    ] {
        let out = Command::new(cli_bin())
            .args([
                "assemble",
                draft_path.to_str().unwrap(),
                "--manifest",
                manifest_path.to_str().unwrap(),
                "-o",
                out_path.to_str().unwrap(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "assemble to {} failed:\nstdout: {}\nstderr: {}",
            out_path.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out_path.exists(), "missing output {}", out_path.display());
        let resp: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(resp["valid"], true);
        assert!(resp["conversion_report"].is_object());
    }

    // Read back .drp and verify multicam, tracks, titles, subtitles, markers
    let drp_proj = nle_resolve::read_drp_file(&drp_out).unwrap();
    assert!(
        drp_proj
            .sequences
            .iter()
            .any(|s| s.kind == nle_core::SequenceKind::MulticamClip)
    );
    let drp_main = drp_proj
        .sequences
        .iter()
        .find(|s| s.name == "Rough_Cut_v1")
        .expect("Rough_Cut_v1 in .drp");
    assert_eq!(drp_main.video_tracks.len(), 3);
    assert_eq!(drp_main.video_tracks[0].clips.len(), 3); // 2 cuts from part_1 + 1 from part_2
    assert_eq!(drp_main.subtitle_tracks.len(), 1);
    assert_eq!(drp_main.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(drp_main.markers.len(), 2);

    // Read back .prproj and verify multicam, tracks, subtitles, markers
    let pr_proj = nle_premiere::read_prproj_file(&prproj_out).unwrap();
    let pr_main = pr_proj
        .sequences
        .iter()
        .find(|s| s.name == "Rough_Cut_v1")
        .expect("Rough_Cut_v1 in .prproj");
    assert_eq!(pr_main.video_tracks.len(), 3);
    assert_eq!(pr_main.subtitle_tracks.len(), 1);
    assert_eq!(pr_main.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(pr_main.markers.len(), 2);

    // Read back .fcpxml and verify timeline + subtitles
    let fcp_proj = nle_interchange::read_fcpxml_file(&fcpxml_out).unwrap();
    let fcp_main = fcp_proj
        .sequences
        .iter()
        .find(|s| s.name == "Rough_Cut_v1")
        .expect("Rough_Cut_v1 in .fcpxml");
    assert!(!fcp_main.video_tracks.is_empty());
    assert_eq!(fcp_main.subtitle_tracks[0].cues.len(), 2);

    // Read back .kdenlive and verify flattened clips
    let kd_proj = nle_interchange::read_kdenlive_file(&kdenlive_out).unwrap();
    assert!(!kd_proj.sequences.is_empty());

    // Read back .nleproject & .nleprojz and verify lossless draft provenance + convert .nleproject -> .drp
    let doc = nle_interchange::read_nleproject_document(&nleprojz_out).unwrap();
    assert!(doc.extensions.contains_key("aagedal.draft"));
    let nle_main = doc
        .project
        .sequences
        .iter()
        .find(|s| s.name == "Rough_Cut_v1")
        .expect("Rough_Cut_v1 in .nleprojz");
    assert_eq!(nle_main.video_tracks.len(), 3);
    assert_eq!(nle_main.subtitle_tracks[0].cues.len(), 2);

    let via_nleproj_drp = dir.join("via_nleproj.drp");
    let conv_out = Command::new(cli_bin())
        .args([
            "convert",
            nleproj_out.to_str().unwrap(),
            "-o",
            via_nleproj_drp.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        conv_out.status.success(),
        "convert .nleproject -> .drp failed: {}",
        String::from_utf8_lossy(&conv_out.stderr)
    );
    let via_drp = nle_resolve::read_drp_file(&via_nleproj_drp).unwrap();
    assert!(
        via_drp
            .sequences
            .iter()
            .any(|s| s.name == "Rough_Cut_v1" && s.subtitle_tracks[0].cues.len() == 2)
    );

    // Also test lossless Premiere (.prproj) -> .nleproject -> Resolve (.drp) via CLI
    let demo_prproj = dir.join("demo.prproj");
    assert!(
        Command::new(cli_bin())
            .args(["demo", demo_prproj.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    let demo_nleproj = dir.join("demo.nleproject");
    let demo_conv1 = Command::new(cli_bin())
        .args([
            "convert",
            demo_prproj.to_str().unwrap(),
            "-o",
            demo_nleproj.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        demo_conv1.status.success(),
        "convert demo.prproj -> demo.nleproject failed: {}",
        String::from_utf8_lossy(&demo_conv1.stderr)
    );
    let demo_doc = nle_interchange::read_nleproject_document(&demo_nleproj).unwrap();
    assert_eq!(demo_doc.origin_format, Some(nle_core::NleFormat::PremierePro));
    let demo_drp = dir.join("demo_from_nleproj.drp");
    let demo_conv2 = Command::new(cli_bin())
        .args([
            "convert",
            demo_nleproj.to_str().unwrap(),
            "-o",
            demo_drp.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        demo_conv2.status.success(),
        "convert demo.nleproject -> demo.drp failed: {}",
        String::from_utf8_lossy(&demo_conv2.stderr)
    );
    let demo_drp_proj = nle_resolve::read_drp_file(&demo_drp).unwrap();
    assert!(!demo_drp_proj.sequences.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_scan_real_ffprobe_folder_with_transcripts_and_timecode() {
    // Only run live media synthesis when ffmpeg + ffprobe are available on PATH
    let has_ffmpeg = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    let has_ffprobe = Command::new("ffprobe")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_ffmpeg || !has_ffprobe {
        return;
    }

    let dir = temp_test_dir("ffprobe_scan");
    let cam_a_dir = dir.join("CamA");
    let cam_b_dir = dir.join("CamB");
    let tr_dir = dir.join("Transcripts");
    std::fs::create_dir_all(&cam_a_dir).unwrap();
    std::fs::create_dir_all(&cam_b_dir).unwrap();
    std::fs::create_dir_all(&tr_dir).unwrap();

    // Generate two tiny 2-second 25fps MOV clips with overlapping embedded timecode (01:00:00:00 and 01:00:00:12)
    for (out_path, tc) in [
        (cam_a_dir.join("A001.mov"), "01:00:00:00"),
        (cam_b_dir.join("B001.mov"), "01:00:00:12"),
    ] {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=320x180:r=25:d=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-timecode",
                tc,
            ])
            .arg(&out_path)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg failed generating {}", out_path.display());
    }

    // Add a sidecar .srt for A001 in Transcripts/
    std::fs::write(
        tr_dir.join("A001.srt"),
        "1\n00:00:00,200 --> 00:00:01,800\nHello from real ffprobe scan.\n",
    )
    .unwrap();

    // Run `nle-convert scan <dir> --json`
    let scan_out = Command::new(cli_bin())
        .args(["scan", dir.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(
        scan_out.status.success(),
        "scan failed: {}",
        String::from_utf8_lossy(&scan_out.stderr)
    );
    let mf: nle_draft::MediaManifest = serde_json::from_slice(&scan_out.stdout).unwrap();
    assert_eq!(mf.assets.len(), 2);
    let a001 = mf.find_asset("CamA/A001.mov").expect("A001 in manifest");
    assert_eq!(a001.kind, nle_core::MediaKind::Video);
    assert_eq!(a001.width, 320);
    assert_eq!(a001.height, 180);
    assert_eq!(a001.fps.as_deref(), Some("25"));
    assert_eq!(a001.start_tc.as_deref(), Some("01:00:00:00"));
    assert_eq!(a001.transcript.as_deref(), Some("Transcripts/A001.srt"));
    assert_eq!(
        mf.timecode_sync_groups.len(),
        1,
        "Expected overlapping TC sync group for A001 + B001: {:?}",
        mf.timecode_sync_groups
    );

    // Now run `nle-convert assemble` WITHOUT --manifest (probing on the fly!)
    let draft_json = serde_json::json!({
        "schema_version": 1,
        "project_name": "Live Scan Assemble",
        "media_root": dir.to_string_lossy(),
        "sequences": [
            {
                "name": "Main",
                "spine": [
                    { "media": "CamA/A001.mov", "in": 0.0, "out": 1.8 }
                ],
                "subtitles": { "auto_from_transcripts": true }
            }
        ]
    });
    let draft_path = dir.join("draft.json");
    std::fs::write(&draft_path, serde_json::to_string_pretty(&draft_json).unwrap()).unwrap();
    let drp_out = dir.join("live.drp");

    let asm = Command::new(cli_bin())
        .args([
            "assemble",
            draft_path.to_str().unwrap(),
            "-o",
            drp_out.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        asm.status.success(),
        "live assemble failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&asm.stdout),
        String::from_utf8_lossy(&asm.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&asm.stdout).unwrap();
    assert_eq!(parsed["valid"], true);
    assert_eq!(parsed["draft_report"]["sequences"][0]["subtitle_cues"], 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_assemble_validation_failure_emits_structured_json_diagnostics() {
    let dir = temp_test_dir("invalid_diag");
    let manifest = nle_draft::MediaManifest {
        schema_version: 1,
        media_root: dir.to_string_lossy().into_owned(),
        assets: Vec::new(),
        unpaired_transcripts: Vec::new(),
        timecode_sync_groups: Vec::new(),
        warnings: Vec::new(),
    };
    let manifest_path = dir.join("manifest.json");
    std::fs::write(&manifest_path, serde_json::to_string(&manifest).unwrap()).unwrap();

    let bad_draft = r#"{
        "schema_version": 1,
        "sequences": [
            {
                "name": "Broken",
                "spine": [
                    { "media": "DoesNotExist.mov", "in": 0.0, "out": 5.0 }
                ]
            }
        ]
    }"#;
    let draft_path = dir.join("bad.json");
    std::fs::write(&draft_path, bad_draft).unwrap();

    let out = Command::new(cli_bin())
        .args([
            "assemble",
            draft_path.to_str().unwrap(),
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--validate-only",
            "--json",
        ])
        .output()
        .unwrap();

    assert!(!out.status.success(), "expected non-zero exit code");
    let payload: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(payload["valid"], false);
    assert_eq!(payload["draft_report"]["error_count"], 1);
    assert_eq!(
        payload["draft_report"]["diagnostics"][0]["code"],
        "MEDIA_NOT_FOUND"
    );
    assert_eq!(
        payload["draft_report"]["diagnostics"][0]["path"],
        "sequences[0].spine[0].media"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
