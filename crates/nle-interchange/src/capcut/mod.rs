//! Pure-Rust CapCut / JianyingPro project discovery and reader (`draft_info.json` / `draft_content.json`).
//!
//! Reads local CapCut desktop draft folders directly without requiring a Pro account or
//! manual export, preserving:
//! - Multi-track video, linked audio, and standalone audio tracks
//! - Nested Compound Clips (`materials.drafts` combinations)
//! - Subtitle / caption tracks (`flag == 1` / `type == "subtitle"`) with language & styling
//! - Basic text titles with typography, colors, alignment, and position
//! - Transform, scale, rotation, flip, crop, opacity, and clip-local keyframes (`common_keyframes`)
//! - Constant speed, reverse, freeze frames, and curve speed ramps (`curve_speed`)
//! - Video transitions (`Mix` / `Black Fade` / `Superimpose` / etc.), audio fades, gain, pan, pitch
//! - Color adjustments (`LumetriData`), effects, chroma key, vocal separation, and loudness normalization
//! - Timeline markers (`time_marks`) and Media Pool bins (`draft_meta_info.json` + `draft_virtual_store.json`)

pub mod discover;
pub mod reader;

pub use discover::{
    CAPCUT_DRAFT_JSON_FILENAMES, CapCutDiscoveryResult, CapCutProjectEntry,
    default_capcut_draft_roots, discover_capcut_projects_in_root, discover_local_capcut_projects,
    inspect_capcut_project_dir, is_capcut_draft_file, is_capcut_draft_root, is_capcut_project_dir,
    resolve_capcut_draft_json,
};
pub use reader::{CapCutReader, parse_capcut_draft_str, read_capcut_project};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{ClipSourceKind, MediaKind, NleFormat, SequenceKind, TextAlignment};

    fn sample_capcut_draft_json() -> &'static str {
        r##"{
          "canvas_config": { "width": 1920, "height": 1080, "ratio": "original" },
          "color_space": 0,
          "duration": 10000000,
          "fps": 30.0,
          "id": "SEQ-MAIN-1",
          "name": "CapCut Demo",
          "new_version": "195.0.0",
          "platform": { "app_version": "9.9.0", "os": "mac" },
          "time_marks": {
            "id": "TM-1",
            "mark_items": [
              {
                "color": "#00c1cd",
                "id": "M-1",
                "time_range": { "start": 2000000, "duration": 0 },
                "title": "Beat Drop"
              }
            ]
          },
          "materials": {
            "videos": [
              {
                "id": "V1",
                "material_name": "ClipA.mov",
                "path": "/Media/ClipA.mov",
                "type": "video",
                "width": 3840,
                "height": 2160,
                "duration": 20000000,
                "has_audio": true,
                "has_sound_separated": false,
                "crop": { "upper_left_x": 0.1, "upper_left_y": 0.0, "lower_right_x": 0.9, "lower_right_y": 1.0 }
              },
              {
                "id": "V2",
                "material_name": "Compound 1",
                "path": "",
                "type": "video",
                "width": 1920,
                "height": 1080,
                "duration": 5000000,
                "has_audio": true,
                "has_sound_separated": false
              }
            ],
            "audios": [
              {
                "id": "A1",
                "name": "Music.wav",
                "path": "/Media/Music.wav",
                "duration": 10000000
              }
            ],
            "speeds": [
              { "id": "SPD1", "mode": 0, "speed": 0.5, "curve_speed": null }
            ],
            "audio_fades": [
              { "id": "FADE1", "fade_in_duration": 500000, "fade_out_duration": 1000000 }
            ],
            "transitions": [
              { "id": "TR1", "name": "Mix", "duration": 1000000, "is_overlap": true }
            ],
            "effects": [
              { "id": "ADJ1", "type": "adjust", "name": "contrast", "value": 0.25 }
            ],
            "texts": [
              {
                "id": "TXT-SUB",
                "type": "subtitle",
                "language": "en-US",
                "alignment": 1,
                "font_size": 6.0,
                "text_color": "#FFFFFF",
                "content": "{\"text\":\"Hello CapCut\",\"styles\":[{\"fill\":{\"content\":{\"solid\":{\"color\":[1.0,1.0,0.0]}}},\"size\":6.0}]}"
              },
              {
                "id": "TXT-TITLE",
                "type": "text",
                "alignment": 0,
                "font_title": "Helvetica",
                "font_size": 14.0,
                "text_color": "#FF0000",
                "has_shadow": true,
                "content": "{\"text\":\"Opening Title\",\"styles\":[]}"
              }
            ],
            "drafts": [
              {
                "id": "DR1",
                "name": "Compound 1",
                "type": "combination",
                "draft": {
                  "id": "SEQ-COMP-1",
                  "fps": 30.0,
                  "duration": 5000000,
                  "canvas_config": { "width": 1920, "height": 1080 },
                  "materials": {
                    "videos": [
                      {
                        "id": "CV1",
                        "material_name": "Inner.mp4",
                        "path": "/Media/Inner.mp4",
                        "type": "video",
                        "width": 1920,
                        "height": 1080,
                        "duration": 10000000,
                        "has_audio": true
                      }
                    ]
                  },
                  "tracks": [
                    {
                      "type": "video",
                      "flag": 0,
                      "segments": [
                        {
                          "id": "CS1",
                          "material_id": "CV1",
                          "target_timerange": { "start": 0, "duration": 5000000 },
                          "source_timerange": { "start": 1000000, "duration": 5000000 },
                          "visible": true,
                          "volume": 1.0
                        }
                      ]
                    }
                  ]
                }
              }
            ]
          },
          "tracks": [
            {
              "type": "video",
              "flag": 0,
              "segments": [
                {
                  "id": "SEG-1",
                  "material_id": "V1",
                  "target_timerange": { "start": 0, "duration": 5000000 },
                  "source_timerange": { "start": 1000000, "duration": 2500000 },
                  "speed": 0.5,
                  "reverse": false,
                  "visible": true,
                  "volume": 0.5,
                  "clip": {
                    "alpha": 0.8,
                    "rotation": -10.0,
                    "scale": { "x": 1.2, "y": 1.2 },
                    "transform": { "x": 0.2, "y": -0.1 },
                    "flip": { "horizontal": true, "vertical": false }
                  },
                  "extra_material_refs": ["SPD1", "FADE1", "TR1", "ADJ1"]
                },
                {
                  "id": "SEG-2",
                  "material_id": "V2",
                  "target_timerange": { "start": 5000000, "duration": 5000000 },
                  "source_timerange": { "start": 0, "duration": 5000000 },
                  "visible": true,
                  "volume": 1.0,
                  "extra_material_refs": ["DR1"]
                }
              ]
            },
            {
              "type": "audio",
              "flag": 0,
              "segments": [
                {
                  "id": "ASEG-1",
                  "material_id": "A1",
                  "target_timerange": { "start": 0, "duration": 10000000 },
                  "source_timerange": { "start": 0, "duration": 10000000 },
                  "visible": true,
                  "volume": 1.0
                }
              ]
            },
            {
              "type": "text",
              "flag": 1,
              "segments": [
                {
                  "id": "SUB-1",
                  "material_id": "TXT-SUB",
                  "target_timerange": { "start": 1000000, "duration": 2000000 },
                  "visible": true,
                  "clip": { "transform": { "x": 0.0, "y": -0.78 } }
                }
              ]
            },
            {
              "type": "text",
              "flag": 0,
              "segments": [
                {
                  "id": "TIT-1",
                  "material_id": "TXT-TITLE",
                  "target_timerange": { "start": 0, "duration": 3000000 },
                  "visible": true,
                  "clip": { "transform": { "x": 0.0, "y": 0.0 } }
                }
              ]
            }
          ]
        }"##
    }

    #[test]
    fn parses_capcut_timeline_compound_subtitles_titles_transitions_and_markers() {
        let project = parse_capcut_draft_str(sample_capcut_draft_json(), "Fallback").unwrap();
        assert_eq!(project.source_format, NleFormat::CapCut);
        assert_eq!(project.name, "CapCut Demo");
        assert_eq!(project.sequences.len(), 2);

        let main = &project.sequences[0];
        assert_eq!(main.kind, SequenceKind::Timeline);
        assert_eq!(main.width, 1920);
        assert_eq!(main.height, 1080);
        assert_eq!(main.duration_frames, 300);
        assert_eq!(main.markers.len(), 1);
        assert_eq!(main.markers[0].name, "Beat Drop");
        assert_eq!(main.markers[0].frame, 60);
        assert_eq!(main.markers[0].color, "Cyan");

        // Video track V1 (2 clips) + Title track V2 (1 title clip)
        assert_eq!(main.video_tracks.len(), 2);
        let v1 = &main.video_tracks[0];
        assert_eq!(v1.clips.len(), 2);
        let c0 = &v1.clips[0];
        assert_eq!(c0.start_frame, 0);
        assert_eq!(c0.end_frame, 150);
        assert!((c0.speed_percent - 50.0).abs() < 1e-4);
        assert!((c0.opacity - 80.0).abs() < 1e-4);
        assert!((c0.motion.scale - 120.0).abs() < 1e-4);
        assert!((c0.motion.position_x - 0.1).abs() < 1e-4);
        assert!((c0.motion.position_y - (-0.05)).abs() < 1e-4);
        assert!((c0.motion.rotation - (-10.0)).abs() < 1e-4);
        assert!((c0.motion.crop_left - 10.0).abs() < 1e-4);
        assert!((c0.motion.crop_right - 10.0).abs() < 1e-4);
        assert!(c0.motion.flip_h);
        assert_eq!(c0.lumetri_effects.len(), 1);
        assert!((c0.lumetri_effects[0].contrast.unwrap() - 25.0).abs() < 1e-4);

        // Transition on V1
        assert_eq!(v1.transitions.len(), 1);
        assert_eq!(v1.transitions[0].effect_id, "AE.ADBE Cross Dissolve");
        assert_eq!(v1.transitions[0].start_frame, 135);
        assert_eq!(v1.transitions[0].end_frame, 165);

        // Compound clip on V1[1]
        let c1 = &v1.clips[1];
        assert_eq!(c1.source_kind, ClipSourceKind::CompoundClip);
        assert_eq!(c1.media_id, "SEQ-COMP-1");
        assert_eq!(project.sequences[1].kind, SequenceKind::CompoundClip);
        assert_eq!(project.sequences[1].video_tracks[0].clips.len(), 1);

        // Linked audio track A1 + standalone audio track A2
        assert_eq!(main.audio_tracks.len(), 2);
        let a0 = &main.audio_tracks[0].clips[0];
        assert_eq!(a0.media_kind, MediaKind::Audio);
        assert_eq!(a0.link_group_id, c0.link_group_id);
        assert_eq!(a0.fade_in_frames, 15);
        assert_eq!(a0.fade_out_frames, 30);
        assert!((a0.volume_db - (-6.0206)).abs() < 0.05);

        // Title track V2
        let t0 = &main.video_tracks[1].clips[0];
        assert_eq!(t0.source_kind, ClipSourceKind::Title);
        let td = t0.title_data.as_ref().unwrap();
        assert_eq!(td.text, "Opening Title");
        assert_eq!(td.style.alignment, TextAlignment::Left);
        assert_eq!(td.style.color_rgb, Some([255, 0, 0]));
        assert!(td.style.shadow_enabled);

        // Subtitle track
        assert_eq!(main.subtitle_tracks.len(), 1);
        let st = &main.subtitle_tracks[0];
        assert_eq!(st.language.as_deref(), Some("en-US"));
        assert_eq!(st.cues.len(), 1);
        assert_eq!(st.cues[0].text, "Hello CapCut");
        assert_eq!(st.cues[0].start_frame, 30);
        assert_eq!(st.cues[0].end_frame, 90);
        assert!((st.style.position_y.unwrap() - 0.89).abs() < 0.01);
        assert_eq!(st.style.color_rgb, Some([255, 255, 0]));
    }

    #[test]
    fn discovers_projects_and_detects_encrypted_drafts() {
        let dir = std::env::temp_dir().join("aagedal_capcut_discover_test");
        let _ = std::fs::remove_dir_all(&dir);
        let p_plain = dir.join("ProjectAlpha");
        let p_enc = dir.join("ProjectEncrypted");
        std::fs::create_dir_all(&p_plain).unwrap();
        std::fs::create_dir_all(&p_enc).unwrap();

        std::fs::write(p_plain.join("draft_info.json"), sample_capcut_draft_json()).unwrap();
        std::fs::write(
            p_plain.join("draft_meta_info.json"),
            r#"{"draft_name":"Alpha Edit","draft_id":"ID-ALPHA","tm_duration":10000000,"tm_draft_modified":2000000}"#,
        )
        .unwrap();

        // Simulate an encrypted/non-JSON draft_content.json
        std::fs::write(p_enc.join("draft_content.json"), b"ENC_BINARY_PAYLOAD").unwrap();
        std::fs::write(
            p_enc.join("draft_meta_info.json"),
            r#"{"draft_name":"Encrypted Edit","draft_id":"ID-ENC","tm_duration":5000000,"tm_draft_modified":1000000}"#,
        )
        .unwrap();

        let found = discover_capcut_projects_in_root(&dir);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "Alpha Edit");
        assert!(!found[0].is_encrypted);
        assert_eq!(found[0].width, Some(1920));
        assert_eq!(found[0].height, Some(1080));

        assert_eq!(found[1].name, "Encrypted Edit");
        assert!(found[1].is_encrypted);

        // Reading encrypted draft returns a clear error
        assert!(read_capcut_project(&p_enc).is_err());
        // Reading plain draft succeeds
        let loaded = read_capcut_project(&p_plain).unwrap();
        assert_eq!(loaded.name, "Alpha Edit");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capcut_handles_non_ascii_color_and_non_30fps_meta_info_and_blocks_traversal() {
        let dir = std::env::temp_dir().join("aagedal_capcut_hardening_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let draft = r###"{
            "id": "SEQ-24",
            "name": "24fps Draft",
            "fps": 24.0,
            "duration": 10000000,
            "canvas_config": { "width": 1920, "height": 1080 },
            "time_marks": {
                "mark_items": [
                    { "time_range": { "start": 1000000, "duration": 0 }, "title": "CJK Color", "color": "红色" }
                ]
            },
            "materials": {
                "videos": [
                    {
                        "id": "V1",
                        "material_name": "Clip24.mov",
                        "path": "/Media/Clip24.mov",
                        "type": "video",
                        "width": 1920,
                        "height": 1080,
                        "duration": 10000000,
                        "has_audio": true
                    },
                    {
                        "id": "V2",
                        "material_name": "Evil.mov",
                        "path": "##_draftpath_placeholder_1234_##/../../etc/passwd",
                        "type": "video",
                        "width": 1920,
                        "height": 1080,
                        "duration": 2000000,
                        "has_audio": false
                    }
                ]
            },
            "tracks": [
                {
                    "type": "video",
                    "segments": [
                        {
                            "id": "S1",
                            "material_id": "V1",
                            "target_timerange": { "start": 0, "duration": 10000000 },
                            "source_timerange": { "start": 0, "duration": 10000000 }
                        },
                        {
                            "id": "S2",
                            "material_id": "V2",
                            "target_timerange": { "start": 10000000, "duration": 2000000 },
                            "source_timerange": { "start": 0, "duration": 2000000 }
                        }
                    ]
                }
            ]
        }"###;
        let meta = r##"{
            "draft_name": "24fps Draft",
            "draft_materials": [
                {
                    "type": 0,
                    "value": [
                        {
                            "id": "L1",
                            "file_Path": "/Media/Clip24.mov",
                            "metetype": "video",
                            "width": 1920,
                            "height": 1080,
                            "duration": 10000000,
                            "extra_info": "Clip24.mov"
                        }
                    ]
                }
            ]
        }"##;
        std::fs::write(dir.join("draft_info.json"), draft).unwrap();
        std::fs::write(dir.join("draft_meta_info.json"), meta).unwrap();

        let proj = read_capcut_project(&dir).unwrap();
        let asset = proj
            .media_assets
            .iter()
            .find(|a| a.path == "/Media/Clip24.mov")
            .unwrap();
        assert_eq!(asset.frame_rate, nle_core::Rational::new(24, 1));
        assert_eq!(asset.duration_frames, 240);
        // Placeholder traversal must not resolve to any path containing `..` or `passwd`
        assert!(proj.media_assets.iter().all(|a| !a.path.contains("passwd")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capcut_title_position_is_not_double_applied_and_compound_source_fps_matches() {
        let dir = std::env::temp_dir().join(format!(
            "nle_capcut_title_comp_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let draft = r##"{
            "fps": 30.0,
            "canvas_config": { "width": 1920, "height": 1080 },
            "materials": {
                "videos": [
                    { "id": "V_COMP", "material_name": "Nested50", "path": "", "type": "video", "width": 1920, "height": 1080, "duration": 2000000, "has_audio": true }
                ],
                "drafts": [
                    {
                        "id": "D_COMP",
                        "draft": {
                            "fps": 50.0,
                            "canvas_config": { "width": 1920, "height": 1080 },
                            "materials": {
                                "videos": [
                                    { "id": "INNER_V", "material_name": "Inner.mov", "path": "/Media/Inner.mov", "type": "video", "width": 1920, "height": 1080, "duration": 4000000, "has_audio": true }
                                ]
                            },
                            "tracks": [
                                {
                                    "type": "video",
                                    "segments": [
                                        {
                                            "id": "IS1",
                                            "material_id": "INNER_V",
                                            "target_timerange": { "start": 0, "duration": 2000000 },
                                            "source_timerange": { "start": 0, "duration": 2000000 }
                                        }
                                    ]
                                }
                            ]
                        }
                    }
                ],
                "texts": [
                    { "id": "T1", "content": "{\"text\":\"Centered\"}", "type": "text" }
                ]
            },
            "tracks": [
                {
                    "type": "video",
                    "segments": [
                        {
                            "id": "SEG_COMP",
                            "material_id": "V_COMP",
                            "extra_material_refs": ["D_COMP"],
                            "target_timerange": { "start": 0, "duration": 1000000 },
                            "source_timerange": { "start": 1000000, "duration": 1000000 }
                        }
                    ]
                },
                {
                    "type": "text",
                    "segments": [
                        {
                            "id": "SEG_TXT",
                            "material_id": "T1",
                            "target_timerange": { "start": 0, "duration": 1000000 },
                            "clip": { "transform": { "x": 0.4, "y": -0.2 } }
                        }
                    ]
                }
            ]
        }"##;
        std::fs::write(dir.join("draft_content.json"), draft).unwrap();

        let proj = read_capcut_project(&dir).unwrap();
        let main_seq = proj
            .sequences
            .iter()
            .find(|s| s.kind == nle_core::SequenceKind::Timeline)
            .unwrap();
        // Compound clip at 50fps with 1.0s source_in -> 50 frames (not 30!)
        let comp_v = &main_seq.video_tracks[0].clips[0];
        assert_eq!(comp_v.source_fps, nle_core::Rational::new(50, 1));
        assert_eq!(comp_v.source_in_frame, 50);
        assert_eq!(comp_v.source_out_frame, 100);
        let comp_a = &main_seq.audio_tracks[0].clips[0];
        assert_eq!(comp_a.source_fps, nle_core::Rational::new(50, 1));
        assert_eq!(comp_a.source_in_frame, 50);

        // Title static position lives on title_data.style, NOT duplicated on motion.position_{x,y}
        let title_clip = &main_seq.video_tracks[1].clips[0];
        assert!((title_clip.motion.position_x).abs() < 1e-6);
        assert!((title_clip.motion.position_y).abs() < 1e-6);
        let style = &title_clip.title_data.as_ref().unwrap().style;
        assert!((style.position_x.unwrap() - 0.7).abs() < 1e-4);
        assert!((style.position_y.unwrap() - 0.6).abs() < 1e-4);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capcut_discover_excludes_removed_and_invisible_drafts_in_pass2() {
        let root = std::env::temp_dir().join(format!(
            "nle_capcut_hidden_removed_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let active_dir = root.join("ActiveProj");
        let removed_dir = root.join("RemovedProj");
        let hidden_dir = root.join("HiddenProj");
        for d in [&active_dir, &removed_dir, &hidden_dir] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("draft_content.json"), r#"{"duration":1000000,"tracks":[]}"#)
                .unwrap();
        }
        let meta = serde_json::json!({
            "all_draft_store": [
                {
                    "draft_name": "Active",
                    "draft_fold_path": active_dir.to_string_lossy(),
                    "draft_is_invisible": false,
                    "tm_draft_removed": 0
                },
                {
                    "draft_name": "Removed",
                    "draft_fold_path": removed_dir.to_string_lossy(),
                    "draft_is_invisible": false,
                    "tm_draft_removed": 1700000000u64
                },
                {
                    "draft_name": "Hidden",
                    "draft_fold_path": hidden_dir.to_string_lossy(),
                    "draft_is_invisible": true,
                    "tm_draft_removed": 0
                }
            ]
        });
        std::fs::write(
            root.join("root_meta_info.json"),
            serde_json::to_string(&meta).unwrap(),
        )
        .unwrap();

        let found = discover_capcut_projects_in_root(&root);
        assert_eq!(found.len(), 1, "removed and invisible drafts must not resurface in Pass 2");
        assert_eq!(found[0].name, "Active");
        let _ = std::fs::remove_dir_all(&root);
    }
}
