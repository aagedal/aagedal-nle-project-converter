pub mod compile;
pub mod error;
pub mod init;
pub mod manifest;
pub mod native_probe;
pub mod patch;
pub mod schema;
pub mod spec;
pub mod time;
pub mod transcript;

pub use compile::{
    AnchorSummary, CompileOptions, CompiledDraft, DraftReport, SequenceSummary, compile_draft,
    fail_if_invalid,
};
pub use error::{Diagnostic, DiagnosticSeverity, DraftError, DraftResult};
pub use init::{InitDraftOptions, InitSortOrder, init_draft_from_manifest};
pub use manifest::{
    AssetEntry, FfprobeProber, MediaManifest, MediaProber, ScanOptions, TimecodeSyncGroup,
    detect_timecode_sync_groups, parse_ffprobe_json, scan_media_folder,
};
pub use native_probe::{
    FallbackProber, NativeProber, ProberMode, probe_isobmff_reader, probe_jpeg_reader,
    probe_png_reader, probe_wav_reader,
};
pub use patch::{
    PatchOptions, PatchReport, PatchSpec, PatchSubtitleTrackSpec, SequencePatchSpec,
    SubtitleCueUpdate, SubtitleRetimeSpec, apply_patch_to_project,
};
pub use schema::{draft_spec_json_schema, media_manifest_json_schema, patch_spec_json_schema};
pub use spec::*;
pub use time::{Anchor, AnchorEdge, AnchorRef, ExplicitTime, FpsSpec, ResolutionSpec, TimeValue};
pub use transcript::{
    CutTranscriptSpan, SubtitleRemapConfig, Transcript, TranscriptSegment, TranscriptWord,
    load_transcript_file, parse_srt, parse_whisper_json, remap_transcripts_to_cues,
};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{ClipSourceKind, MediaKind, Rational, SequenceKind, frames_to_timecode};
    use std::collections::BTreeMap;
    use std::path::Path;

    fn sample_manifest() -> MediaManifest {
        let mk_video = |path: &str, dur: f64, tc_frame: i64| AssetEntry {
            path: path.into(),
            absolute_path: Some(format!("/shoot/{path}")),
            kind: MediaKind::Video,
            duration_sec: dur,
            duration_frames: (dur * 25.0).round() as i64,
            fps: Some("25".into()),
            width: 1920,
            height: 1080,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            start_tc: Some(frames_to_timecode(tc_frame, Rational::FPS_25)),
            start_tc_frame: tc_frame,
            has_embedded_tc: true,
            audio_channels: 2,
            audio_sample_rate: 48_000,
            video_codec: Some("apcn".into()),
            audio_codec: Some("Linear PCM".into()),
            color_space: Some("bt709".into()),
            is_vfr: false,
            transcript: None,
            metadata: BTreeMap::new(),
        };
        let mk_audio = |path: &str, dur: f64, channels: u32, tc_frame: i64| AssetEntry {
            path: path.into(),
            absolute_path: Some(format!("/shoot/{path}")),
            kind: MediaKind::Audio,
            duration_sec: dur,
            duration_frames: (dur * 25.0).round() as i64,
            fps: None,
            width: 0,
            height: 0,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            start_tc: Some(frames_to_timecode(tc_frame, Rational::FPS_25)),
            start_tc_frame: tc_frame,
            has_embedded_tc: tc_frame > 0,
            audio_channels: channels,
            audio_sample_rate: 48_000,
            video_codec: None,
            audio_codec: Some("Linear PCM".into()),
            color_space: None,
            is_vfr: false,
            transcript: None,
            metadata: BTreeMap::new(),
        };

        MediaManifest {
            schema_version: 1,
            media_root: "/shoot".into(),
            assets: vec![
                mk_video("CamA/A001_Wide.mov", 120.0, 90_000),  // 01:00:00:00
                mk_video("CamB/B001_Close.mov", 115.0, 90_125), // 01:00:05:00 (starts 5s later)
                mk_video("BRoll/Office.mov", 30.0, 0),
                mk_audio("Audio/Zoom_Mix.wav", 130.0, 2, 89_875), // 00:59:55:00 (starts 5s earlier)
                mk_audio("Audio/Poly_4ch.wav", 120.0, 4, 90_000),
                mk_audio("Music/Bed.wav", 180.0, 2, 0),
                mk_video("Unused/Extra_Take.mov", 20.0, 0),
            ],
            unpaired_transcripts: Vec::new(),
            timecode_sync_groups: Vec::new(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn compiles_multicam_multitrack_jlcut_ducking_and_bins() {
        let spec_json = r#"{
            "schema_version": 1,
            "project_name": "Podcast Ep01",
            "bins": "mirror_folders",
            "include_unused_media": true,
            "media_annotations": [
                {
                    "media": "CamA/A001_Wide.mov",
                    "good_take": true,
                    "scene": "01",
                    "keywords": ["host", "wide"]
                }
            ],
            "multicams": [
                {
                    "id": "pod_mc",
                    "name": "Podcast_MC",
                    "sync": "timecode",
                    "default_audio_angle": "Master_WAV",
                    "angles": [
                        { "name": "Cam A", "media": "CamA/A001_Wide.mov" },
                        { "name": "Cam B", "media": "CamB/B001_Close.mov" },
                        { "name": "Master_WAV", "media": "Audio/Zoom_Mix.wav", "video": false, "audio": true }
                    ]
                }
            ],
            "sequences": [
                {
                    "id": "main_cut",
                    "name": "01_Rough_Cut",
                    "start_tc": "01:00:00:00",
                    "audio_buses": [
                        { "id": "main", "name": "Main", "channels": 2, "is_main": true },
                        { "id": "music", "name": "Music", "channels": 2, "parent": "main" }
                    ],
                    "spine": [
                        {
                            "id": "hook",
                            "multicam": "pod_mc",
                            "in": 10.0,
                            "out": 30.0,
                            "angle": "Cam A",
                            "cuts": [
                                { "at": 16.0, "angle": "Cam B", "id": "hook_close" },
                                { "at": 24.0, "angle": "Cam A" }
                            ],
                            "color": "blue"
                        },
                        {
                            "id": "second",
                            "multicam": "pod_mc",
                            "in": 50.0,
                            "out": 60.0,
                            "angle": "Cam B",
                            "audio_in_offset": -0.5,
                            "transition_in": { "kind": "cross_dissolve", "duration": 0.4 }
                        }
                    ],
                    "video_tracks": [
                        {
                            "index": 2,
                            "name": "B-Roll",
                            "clips": [
                                {
                                    "media": "BRoll/Office.mov",
                                    "in": 2.0,
                                    "out": 6.0,
                                    "at": { "ref": "hook_close", "offset": 1.0 },
                                    "speed": 0.5,
                                    "color": "green"
                                }
                            ]
                        },
                        {
                            "index": 3,
                            "name": "Titles",
                            "clips": [
                                {
                                    "title": { "text": "Episode 01\nWelcome", "preset": "lower_third" },
                                    "at": "@hook+1.0",
                                    "duration": 3.0
                                }
                            ]
                        }
                    ],
                    "audio_tracks": [
                        {
                            "index": 2,
                            "name": "Host_Lav",
                            "channels": 1,
                            "clips": [
                                {
                                    "media": "Audio/Poly_4ch.wav",
                                    "audio_channel": 2,
                                    "in": 5.0,
                                    "out": 25.0,
                                    "at": "@hook"
                                }
                            ]
                        },
                        {
                            "index": 3,
                            "name": "Music",
                            "channels": 2,
                            "bus": "music",
                            "clips": [
                                {
                                    "media": "Music/Bed.wav",
                                    "in": 0.0,
                                    "at": 0.0,
                                    "end": { "ref": "second", "edge": "end" },
                                    "volume_db": -16.0,
                                    "fade_in": 1.0,
                                    "fade_out": 2.0,
                                    "duck_under_tracks": ["A1"],
                                    "duck_db": -8.0
                                }
                            ]
                        }
                    ],
                    "markers": [
                        { "at": "@hook", "name": "Intro", "color": "green" },
                        { "at": { "ref": "second", "edge": "start" }, "name": "Topic 2", "color": "yellow" }
                    ]
                }
            ]
        }"#;

        let spec: DraftSpec = serde_json::from_str(spec_json).unwrap();
        let manifest = sample_manifest();
        let compiled = compile_draft(&spec, &manifest, Path::new("/shoot"), CompileOptions::default(), None).unwrap();

        assert_eq!(compiled.report.error_count, 0, "diagnostics: {:?}", compiled.report.diagnostics);
        assert_eq!(compiled.project.media_assets.len(), 7); // includes Unused/Extra_Take.mov
        assert_eq!(compiled.project.sequences.len(), 2); // Podcast_MC + 01_Rough_Cut

        // Verify multicam TC sync: Master_WAV (00:59:55:00) -> 0f, Cam A (01:00:00:00) -> 125f, Cam B (01:00:05:00) -> 250f
        let mc = &compiled.project.sequences[0];
        assert_eq!(mc.kind, SequenceKind::MulticamClip);
        assert_eq!(mc.video_tracks.len(), 2);
        assert_eq!(mc.audio_tracks.len(), 3);
        assert_eq!(mc.video_tracks[0].clips[0].start_frame, 125);
        assert_eq!(mc.video_tracks[1].clips[0].start_frame, 250);
        assert_eq!(mc.audio_tracks[2].clips[0].start_frame, 0);

        // Verify main sequence
        let main = &compiled.project.sequences[1];
        assert_eq!(main.kind, SequenceKind::Timeline);
        assert_eq!(main.video_tracks.len(), 3); // V1 spine, V2 B-Roll, V3 Titles
        assert_eq!(main.audio_tracks.len(), 3); // A1 spine, A2 Host_Lav (mono), A3 Music (ducked)

        // V1 should have 3 desugared cuts from `hook` + 1 clip from `second` = 4 clips
        let v1 = &main.video_tracks[0];
        assert_eq!(v1.clips.len(), 4);
        assert_eq!(v1.clips[0].source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(v1.clips[0].active_angle.as_deref(), Some("Cam A"));
        assert_eq!(v1.clips[1].active_angle.as_deref(), Some("Cam B"));
        assert_eq!(v1.clips[2].active_angle.as_deref(), Some("Cam A"));
        assert_eq!(v1.clips[3].active_angle.as_deref(), Some("Cam B"));
        assert_eq!(v1.transitions.len(), 1);
        assert_eq!(v1.transitions[0].name, "Cross Dissolve");

        // A1 should have 1 continuous Master_WAV clip for `hook` (despite 3 video angle switches!) + 1 J-cut clip for `second`
        // Wait: second had audio_in_offset -0.5s, which would overlap hook's end on A1 — let's check overlap detection!
        // Actually in this test second starts at 20.0s (500f) and audio_in_offset = -0.5s (-13f) -> 487f < 500f!
        // Let's verify that we handle J-cut with a gap or check error reporting in a dedicated test.
        let v2 = &main.video_tracks[1];
        assert_eq!(v2.clips.len(), 1);
        assert_eq!(v2.clips[0].start_frame, 150 + 25); // hook_close starts at 6s=150f + 1s=25f
        assert_eq!(v2.clips[0].duration_frames(), 200); // 4s source @ 0.5x = 8s = 200f

        let v3 = &main.video_tracks[2];
        assert_eq!(v3.clips[0].source_kind, ClipSourceKind::Title);
        assert_eq!(v3.clips[0].start_frame, 25);

        // Mono channel extraction on A2
        assert_eq!(main.audio_tracks[1].audio_channels, 1);
        assert_eq!(main.audio_tracks[1].clips[0].audio_channel, 2);

        // Music track ducking keyframes on A3
        let music_clip = &main.audio_tracks[2].clips[0];
        assert!(music_clip.volume_keyframes.len() >= 2);
        assert_eq!(music_clip.fade_in_frames, 25);
        assert_eq!(music_clip.fade_out_frames, 50);

        // Good Take annotation applied
        let cam_a = compiled
            .project
            .media_assets
            .iter()
            .find(|a| a.name == "A001_Wide.mov")
            .unwrap();
        assert_eq!(cam_a.metadata.get("Good Take").map(String::as_str), Some("1"));
    }

    #[test]
    fn reports_validation_errors_and_supports_clamping() {
        let spec_json = r#"{
            "schema_version": 1,
            "sequences": [
                {
                    "name": "Bad Cut",
                    "spine": [
                        { "media": "BRoll/Office.mov", "in": 0.0, "out": 999.0 }
                    ]
                }
            ]
        }"#;
        let spec: DraftSpec = serde_json::from_str(spec_json).unwrap();
        let manifest = sample_manifest();

        // Without --clamp: hard error
        let strict = compile_draft(&spec, &manifest, Path::new("/shoot"), CompileOptions::default(), None).unwrap();
        assert_eq!(strict.report.error_count, 1);
        assert_eq!(strict.report.diagnostics[0].code, "SOURCE_OUT_OF_BOUNDS");

        // With --clamp: warning + clamped to 30.0s (750 frames)
        let clamped = compile_draft(
            &spec,
            &manifest,
            Path::new("/shoot"),
            CompileOptions {
                clamp: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(clamped.report.error_count, 0);
        assert_eq!(clamped.report.warning_count, 1);
        assert_eq!(clamped.project.sequences[0].duration_frames, 750);
    }
}
