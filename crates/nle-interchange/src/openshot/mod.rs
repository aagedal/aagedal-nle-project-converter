pub mod reader;
pub mod schema;
pub mod writer;

pub use reader::{OpenShotReader, parse_openshot_str, read_openshot_file};
pub use schema::{LIBOPENSHOT_VERSION, OPENSHOT_QT_VERSION};
pub use writer::{OpenShotWriter, encode_openshot_str, write_openshot_file};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;

    #[test]
    fn parses_minimal_default_osp() {
        let raw = r#"{
          "id": "T0",
          "fps": { "num": 24, "den": 1 },
          "display_ratio": { "num": 16, "den": 9 },
          "pixel_ratio": { "num": 1, "den": 1 },
          "width": 1280,
          "height": 720,
          "sample_rate": 48000,
          "channels": 2,
          "channel_layout": 3,
          "clips": [],
          "effects": [],
          "files": [],
          "duration": 300,
          "profile": "HD 720p 24 fps",
          "layers": [
            { "id": "L1", "label": "", "number": 1000000, "y": 0, "lock": false },
            { "id": "L2", "label": "", "number": 2000000, "y": 0, "lock": true }
          ],
          "markers": [],
          "history": { "undo": [], "redo": [] },
          "version": { "openshot-qt": "4.3.0", "libopenshot": "1.3.0" }
        }"#;

        let proj = parse_openshot_str(raw, "DefaultProj").expect("default .osp should parse");
        assert_eq!(proj.source_format, NleFormat::OpenShot);
        assert_eq!(proj.name, "DefaultProj");
        assert_eq!(
            proj.metadata.get("source_version").map(String::as_str),
            Some("OpenShot 4.3.0")
        );
        assert_eq!(proj.sequences.len(), 1);
        let seq = &proj.sequences[0];
        assert_eq!(seq.width, 1280);
        assert_eq!(seq.height, 720);
        assert_eq!(seq.frame_rate, Rational::FPS_24);
        assert_eq!(seq.audio_sample_rate(), Some(48_000));
        assert_eq!(seq.duration_frames, 300 * 24);
    }

    #[test]
    fn rejects_legacy_v1_pickle_osp() {
        let err = parse_openshot_str("(dp0\nS'name'\np1\n.", "OldV1")
            .expect_err("pickle should fail cleanly");
        let msg = err.to_string();
        assert!(msg.contains("pickle") || msg.contains("JSON"));
    }

    #[test]
    fn parses_rich_openshot_project_all_features() {
        let raw = r##"{
          "id": "T0",
          "fps": { "num": 24, "den": 1 },
          "display_ratio": { "num": 16, "den": 9 },
          "pixel_ratio": { "num": 1, "den": 1 },
          "width": 1920,
          "height": 1080,
          "sample_rate": 48000,
          "channels": 2,
          "channel_layout": 3,
          "profile": "FHD 1080p 24 fps",
          "layers": [
            { "id": "L1", "label": "Main Video", "number": 1000000, "y": 0, "lock": true },
            { "id": "L2", "label": "Overlay", "number": 2000000, "y": 0, "lock": false },
            { "id": "L3", "label": "Titles", "number": 3000000, "y": 0, "lock": false }
          ],
          "files": [
            {
              "id": "F1",
              "type": "FFmpegReader",
              "path": "/media/interview.mov",
              "media_type": "video",
              "has_video": true,
              "has_audio": true,
              "has_single_image": false,
              "width": 1920,
              "height": 1080,
              "fps": { "num": 24, "den": 1 },
              "duration": 20.0,
              "video_length": 480,
              "sample_rate": 48000,
              "channels": 2,
              "vcodec": "prores",
              "acodec": "pcm_s24le",
              "tags": "Interview, A-Cam",
              "proxy_reader": {
                "type": "FFmpegReader",
                "path": "/proxies/interview_proxy.mp4"
              }
            },
            {
              "id": "F2",
              "type": "FFmpegReader",
              "path": "/media/music.wav",
              "media_type": "audio",
              "has_video": false,
              "has_audio": true,
              "duration": 30.0,
              "sample_rate": 48000,
              "channels": 2,
              "acodec": "pcm_s16le"
            }
          ],
          "clips": [
            {
              "id": "C1",
              "file_id": "F1",
              "title": "Interview Take 1",
              "layer": 1000000,
              "position": 0.0,
              "start": 2.0,
              "end": 6.0,
              "gravity": 4,
              "scale": 1,
              "composite": 14,
              "scale_x": { "Points": [{ "co": { "X": 1, "Y": -0.8 }, "interpolation": 2 }] },
              "scale_y": { "Points": [{ "co": { "X": 1, "Y": 0.9 }, "interpolation": 2 }] },
              "location_x": {
                "Points": [
                  { "co": { "X": 49, "Y": 0.1 }, "interpolation": 0 },
                  { "co": { "X": 145, "Y": 0.25 }, "interpolation": 1 }
                ]
              },
              "location_y": {
                "Points": [
                  { "co": { "X": 49, "Y": -0.15 }, "interpolation": 0 },
                  { "co": { "X": 145, "Y": 0.05 }, "interpolation": 1 }
                ]
              },
              "rotation": { "Points": [{ "co": { "X": 1, "Y": 12.5 }, "interpolation": 2 }] },
              "origin_x": { "Points": [{ "co": { "X": 1, "Y": 0.6 }, "interpolation": 2 }] },
              "origin_y": { "Points": [{ "co": { "X": 1, "Y": 0.4 }, "interpolation": 2 }] },
              "alpha": {
                "Points": [
                  { "co": { "X": 49, "Y": 0.0 }, "interpolation": 0 },
                  { "co": { "X": 73, "Y": 1.0 }, "interpolation": 1 }
                ]
              },
              "volume": {
                "Points": [
                  { "co": { "X": 49, "Y": 0.5 }, "interpolation": 1 },
                  { "co": { "X": 145, "Y": 1.0 }, "interpolation": 1 }
                ]
              },
              "channel_filter": { "Points": [{ "co": { "X": 1, "Y": 0 }, "interpolation": 2 }] },
              "has_video": { "Points": [{ "co": { "X": 1, "Y": -1 }, "interpolation": 2 }] },
              "has_audio": { "Points": [{ "co": { "X": 1, "Y": -1 }, "interpolation": 2 }] },
              "effects": [
                {
                  "id": "E1",
                  "type": "Crop",
                  "left": { "Points": [{ "co": { "X": 1, "Y": 0.1 }, "interpolation": 2 }] },
                  "right": { "Points": [{ "co": { "X": 1, "Y": 0.05 }, "interpolation": 2 }] },
                  "top": { "Points": [{ "co": { "X": 1, "Y": 0.0 }, "interpolation": 2 }] },
                  "bottom": { "Points": [{ "co": { "X": 1, "Y": 0.15 }, "interpolation": 2 }] }
                },
                {
                  "id": "E2",
                  "type": "ColorGrade",
                  "temperature": { "Points": [{ "co": { "X": 1, "Y": 0.3 }, "interpolation": 2 }] },
                  "tint": { "Points": [{ "co": { "X": 1, "Y": -0.1 }, "interpolation": 2 }] },
                  "exposure": { "Points": [{ "co": { "X": 1, "Y": 0.75 }, "interpolation": 2 }] },
                  "contrast": { "Points": [{ "co": { "X": 1, "Y": 0.25 }, "interpolation": 2 }] },
                  "highlights": { "Points": [{ "co": { "X": 1, "Y": 0.2 }, "interpolation": 2 }] },
                  "shadows": { "Points": [{ "co": { "X": 1, "Y": -0.2 }, "interpolation": 2 }] },
                  "saturation": { "Points": [{ "co": { "X": 1, "Y": 1.3 }, "interpolation": 2 }] },
                  "vibrance": { "Points": [{ "co": { "X": 1, "Y": 0.4 }, "interpolation": 2 }] },
                  "wheels": {
                    "enabled": true,
                    "shadows": { "color": "#0000ff", "amount": 0.5, "luma": -0.2 }
                  },
                  "curve_all": {
                    "enabled": { "Points": [{ "co": { "X": 1, "Y": 1.0 } }] },
                    "nodes": [
                      { "id": 0, "x": { "Points": [{ "co": { "X": 1, "Y": 0.0 } }] }, "y": { "Points": [{ "co": { "X": 1, "Y": 0.05 } }] } },
                      { "id": 1, "x": { "Points": [{ "co": { "X": 1, "Y": 0.5 } }] }, "y": { "Points": [{ "co": { "X": 1, "Y": 0.6 } }] } },
                      { "id": 2, "x": { "Points": [{ "co": { "X": 1, "Y": 1.0 } }] }, "y": { "Points": [{ "co": { "X": 1, "Y": 1.0 } }] } }
                    ]
                  },
                  "lut_path": "/luts/rec709.cube",
                  "lut_intensity": { "Points": [{ "co": { "X": 1, "Y": 0.8 } }] }
                },
                {
                  "id": "E3",
                  "type": "Blur",
                  "name": "Face Blur",
                  "horizontal_radius": { "Points": [{ "co": { "X": 1, "Y": 12.0 } }] },
                  "vertical_radius": { "Points": [{ "co": { "X": 1, "Y": 12.0 } }] },
                  "left": { "Points": [{ "co": { "X": 1, "Y": 0.2 } }] },
                  "top": { "Points": [{ "co": { "X": 1, "Y": 0.1 } }] },
                  "right": { "Points": [{ "co": { "X": 1, "Y": 0.3 } }] },
                  "bottom": { "Points": [{ "co": { "X": 1, "Y": 0.2 } }] }
                },
                {
                  "id": "E4",
                  "type": "PitchShift",
                  "pitch": { "Points": [{ "co": { "X": 1, "Y": 4.0 } }] }
                },
                {
                  "id": "E5",
                  "type": "Compressor",
                  "name": "Voice Comp",
                  "has_video": false,
                  "has_audio": true,
                  "threshold": { "Points": [{ "co": { "X": 1, "Y": -18.0 } }] },
                  "ratio": { "Points": [{ "co": { "X": 1, "Y": 4.0 } }] }
                }
              ],
              "reader": {
                "type": "FFmpegReader",
                "path": "/media/interview.mov",
                "has_video": true,
                "has_audio": true,
                "width": 1920,
                "height": 1080,
                "fps": { "num": 24, "den": 1 },
                "duration": 20.0
              }
            },
            {
              "id": "C2",
              "file_id": "F1",
              "title": "Speed Ramp Clip",
              "layer": 1000000,
              "position": 4.0,
              "start": 0.0,
              "end": 4.0,
              "time": {
                "Points": [
                  { "co": { "X": 1, "Y": 1 }, "interpolation": 1 },
                  { "co": { "X": 49, "Y": 97 }, "interpolation": 0 },
                  { "co": { "X": 97, "Y": 121 }, "interpolation": 1 }
                ]
              },
              "has_audio": { "Points": [{ "co": { "X": 1, "Y": 0 } }] },
              "reader": {
                "type": "FFmpegReader",
                "path": "/media/interview.mov",
                "has_video": true,
                "has_audio": true,
                "width": 1920,
                "height": 1080,
                "fps": { "num": 24, "den": 1 }
              }
            },
            {
              "id": "C3",
              "file_id": "F2",
              "title": "Background Music",
              "layer": 2000000,
              "position": 0.0,
              "start": 0.0,
              "end": 8.0,
              "volume": { "Points": [{ "co": { "X": 1, "Y": 0.25 } }] },
              "reader": {
                "type": "FFmpegReader",
                "path": "/media/music.wav",
                "has_video": false,
                "has_audio": true,
                "sample_rate": 48000,
                "channels": 2
              }
            },
            {
              "id": "C4",
              "title": "Opening Title",
              "layer": 3000000,
              "position": 0.5,
              "start": 0.0,
              "end": 3.5,
              "direct_text": {
                "version": 1,
                "text": "Hello OpenShot",
                "font_family": "Helvetica Neue",
                "font_bold": true,
                "font_italic": false,
                "font_size": 72,
                "color": "#ffcc00",
                "background": "#ff102030",
                "alignment": "left",
                "width": 960,
                "height": 180
              },
              "reader": {
                "type": "QtTextReader",
                "path": "",
                "has_video": true,
                "has_audio": false,
                "has_single_image": true,
                "width": 960,
                "height": 180,
                "text": "Hello OpenShot"
              }
            }
          ],
          "effects": [
            {
              "id": "TR1",
              "type": "Mask",
              "title": "Transition",
              "layer": 1000000,
              "position": 3.5,
              "start": 0.0,
              "end": 1.0,
              "fade_audio_hint": true,
              "brightness": {
                "Points": [
                  { "co": { "X": 1, "Y": 1.0 }, "interpolation": 0 },
                  { "co": { "X": 25, "Y": -1.0 }, "interpolation": 0 }
                ]
              },
              "contrast": { "Points": [{ "co": { "X": 1, "Y": 3.0 } }] },
              "mask_reader": { "type": "QtImageReader", "path": "@transitions/common/fade.svg" }
            },
            {
              "id": "CAP1",
              "type": "Caption",
              "layer": 3000000,
              "position": 0.0,
              "start": 0.0,
              "end": 8.0,
              "caption_font": "Arial",
              "font_size": { "Points": [{ "co": { "X": 1, "Y": 20.0 } }] },
              "caption_text": "00:00:01.000 --> 00:00:03.500\nWelcome to the show!\n\n00:00:04.000 --> 00:00:06.000\nSecond line here"
            }
          ],
          "markers": [
            { "id": "M1", "position": 2.0, "icon": "green.png", "vector": "green", "name": "Intro Beat" },
            { "id": "M2", "position": 5.5, "icon": "red.png", "vector": "red" }
          ],
          "version": { "openshot-qt": "4.3.0", "libopenshot": "1.3.0" }
        }"##;

        let proj = parse_openshot_str(raw, "RichOpenShot").expect("rich .osp should parse");
        assert_eq!(proj.media_assets.len(), 2);
        assert_eq!(
            proj.media_assets[0].proxy_path.as_deref(),
            Some("/proxies/interview_proxy.mp4")
        );
        assert_eq!(
            proj.media_assets[0].metadata.get("Keywords").map(String::as_str),
            Some("Interview, A-Cam")
        );

        let seq = &proj.sequences[0];
        assert_eq!(seq.video_tracks.len(), 2); // Layer 1 (Main Video) and Layer 3 (Titles)
        assert_eq!(seq.audio_tracks.len(), 2); // Layer 1 linked audio + Layer 2 Music
        assert!(seq.video_tracks[0].locked);
        assert_eq!(seq.video_tracks[0].name, "Main Video");

        // Clip 1 video assertions
        let c1 = &seq.video_tracks[0].clips[0];
        assert_eq!(c1.name, "Interview Take 1");
        assert_eq!(c1.start_frame, 0);
        assert_eq!(c1.end_frame, 96);
        assert_eq!(c1.source_in_frame, 48);
        assert_eq!(c1.source_out_frame, 144);
        assert_eq!(c1.blend_mode, BlendMode::Screen);
        assert!(c1.motion.flip_h);
        assert!(!c1.motion.flip_v);
        assert!((c1.motion.scale - 80.0).abs() < 1e-3);
        assert!((c1.motion.scale_y.unwrap() - 90.0).abs() < 1e-3);
        assert!((c1.motion.position_x - 0.1).abs() < 1e-3);
        // OpenShot location_y = -0.15 (+down) => IR position_y = +0.15 (+up)
        assert!((c1.motion.position_y - 0.15).abs() < 1e-3);
        assert_eq!(c1.motion.position_keyframes.len(), 2);
        assert!((c1.motion.rotation - 12.5).abs() < 1e-3);
        assert!((c1.motion.anchor_x - 0.1).abs() < 1e-3);
        assert!((c1.motion.anchor_y - (-0.1)).abs() < 1e-3);
        assert_eq!(c1.opacity_keyframes.len(), 2);
        assert!((c1.opacity_keyframes[0].value - 0.0).abs() < 1e-3);
        assert!((c1.opacity_keyframes[1].value - 100.0).abs() < 1e-3);

        // Crop effect
        assert!((c1.motion.crop_left - 10.0).abs() < 1e-3);
        assert!((c1.motion.crop_right - 5.0).abs() < 1e-3);
        assert!((c1.motion.crop_bottom - 15.0).abs() < 1e-3);

        // ColorGrade -> LumetriData
        assert_eq!(c1.lumetri_effects.len(), 1);
        let g = &c1.lumetri_effects[0];
        assert!((g.exposure.unwrap() - 0.75).abs() < 1e-3);
        assert!((g.contrast.unwrap() - 25.0).abs() < 1e-3);
        assert!((g.temperature.unwrap() - 30.0).abs() < 1e-3);
        assert!((g.tint.unwrap() - (-10.0)).abs() < 1e-3);
        assert!((g.saturation.unwrap() - 130.0).abs() < 1e-3);
        assert!((g.vibrance.unwrap() - 40.0).abs() < 1e-3);
        assert!(g.shadows_wheel.is_some());
        assert_eq!(g.curves.as_ref().unwrap().luma.len(), 3);
        assert!(g.unmapped_controls.iter().any(|s| s.contains("/luts/rec709.cube")));

        // Blur effect with rectangular censoring mask
        let blur = c1
            .effects
            .iter()
            .find(|e| e.match_name == "openshot.Blur")
            .expect("Blur effect");
        assert_eq!(blur.masks.len(), 1);
        assert!(matches!(blur.masks[0].geometry, MaskGeometry::Quad { .. }));

        // Linked audio clip (volume keyframes, channel_filter, pitch_semitones, Compressor)
        let a1 = &seq.audio_tracks[0].clips[0];
        assert_eq!(a1.link_group_id, c1.link_group_id);
        assert_eq!(a1.audio_source_channels, vec![(1, 1)]);
        assert_eq!(a1.volume_keyframes.len(), 2);
        assert!((a1.pitch_semitones - 4.0).abs() < 1e-3);
        assert!(a1.effects.iter().any(|e| e.match_name == "openshot.Compressor"));

        // Speed ramp clip (C2)
        let c2 = &seq.video_tracks[0].clips[1];
        assert_eq!(c2.speed_keyframes.len(), 3);
        assert!(c2.speed_keyframes[1].ease_in_sec > 0.0);

        // Standalone audio clip (C3)
        let music = &seq.audio_tracks[1].clips[0];
        assert_eq!(music.name, "Background Music");
        assert!((music.volume_db - linear_to_db(0.25)).abs() < 0.05);

        // Native Title clip (C4)
        let title_clip = &seq.video_tracks[1].clips[0];
        assert_eq!(title_clip.source_kind, ClipSourceKind::Title);
        let td = title_clip.title_data.as_ref().expect("TitleData");
        assert_eq!(td.text, "Hello OpenShot");
        assert_eq!(td.style.font_family.as_deref(), Some("Helvetica Neue"));
        assert_eq!(td.style.font_style.as_deref(), Some("Bold"));
        assert_eq!(td.style.color_rgb, Some([0xff, 0xcc, 0x00]));
        assert!(td.style.background_enabled);
        assert_eq!(td.style.background_rgb, Some([0x10, 0x20, 0x30]));
        assert_eq!(td.style.alignment, TextAlignment::Left);

        // Transitions (video Cross Dissolve + audio Constant Power from fade_audio_hint)
        assert_eq!(seq.video_tracks[0].transitions.len(), 1);
        assert_eq!(seq.video_tracks[0].transitions[0].name, "Cross Dissolve");
        assert_eq!(seq.audio_tracks[0].transitions.len(), 1);
        assert_eq!(seq.audio_tracks[0].transitions[0].name, "Constant Power");

        // Subtitles from Caption effect
        assert_eq!(seq.subtitle_tracks.len(), 1);
        assert_eq!(seq.subtitle_tracks[0].cues.len(), 2);
        assert_eq!(seq.subtitle_tracks[0].cues[0].text, "Welcome to the show!");
        assert_eq!(seq.subtitle_tracks[0].cues[0].start_frame, 24);
        assert_eq!(seq.subtitle_tracks[0].cues[0].end_frame, 84);

        // Markers
        assert_eq!(seq.markers.len(), 2);
        assert_eq!(seq.markers[0].name, "Intro Beat");
        assert_eq!(seq.markers[0].color, "Green");
        assert_eq!(seq.markers[0].frame, 48);
        assert_eq!(seq.markers[1].color, "Red");
    }

    #[test]
    fn parses_legacy_25_crop_and_beta_inverted_alpha() {
        let raw = r#"{
          "id": "T0",
          "fps": { "num": 30, "den": 1 },
          "width": 1280,
          "height": 720,
          "layers": [{ "id": "L1", "number": 1000000, "lock": false }],
          "files": [],
          "clips": [{
            "id": "C1",
            "title": "LegacyClip",
            "layer": 1000000,
            "position": 0.0,
            "start": 0.0,
            "end": 2.0,
            "alpha": { "Points": [{ "co": { "X": 1, "Y": 0.25 } }] },
            "crop_x": { "Points": [{ "co": { "X": 1, "Y": 0.1 } }] },
            "crop_y": { "Points": [{ "co": { "X": 1, "Y": 0.2 } }] },
            "crop_width": { "Points": [{ "co": { "X": 1, "Y": 0.8 } }] },
            "crop_height": { "Points": [{ "co": { "X": 1, "Y": 0.9 } }] },
            "reader": { "type": "FFmpegReader", "path": "/media/old.mp4", "has_video": true, "has_audio": false }
          }],
          "effects": [],
          "markers": [],
          "version": { "openshot-qt": "0.0.0", "libopenshot": "0.1.0" }
        }"#;

        let proj = parse_openshot_str(raw, "BetaProj").expect("legacy project should parse");
        let clip = &proj.sequences[0].video_tracks[0].clips[0];
        assert!((clip.opacity - 75.0).abs() < 1e-3);
        assert!((clip.motion.crop_left - 10.0).abs() < 1e-3);
        assert!((clip.motion.crop_top - 20.0).abs() < 1e-3);
        assert!((clip.motion.crop_right - 20.0).abs() < 1e-3);
        assert!((clip.motion.crop_bottom - 10.0).abs() < 1e-3);
    }

    #[test]
    fn parses_assets_svg_title_from_disk() {
        let dir = std::env::temp_dir().join("aagedal_openshot_svg_title_test");
        let _ = std::fs::remove_dir_all(&dir);
        let title_dir = dir.join("MyShow_assets").join("title");
        std::fs::create_dir_all(&title_dir).unwrap();
        let svg_path = title_dir.join("intro.svg");
        std::fs::write(
            &svg_path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1920" height="1080">
              <text style="font-family:Inter;font-size:64px;fill:#00ff88"><tspan>Episode One</tspan></text>
            </svg>"##,
        )
        .unwrap();

        let osp_path = dir.join("MyShow.osp");
        std::fs::write(
            &osp_path,
            r#"{
              "id": "T0",
              "fps": { "num": 24, "den": 1 },
              "width": 1920,
              "height": 1080,
              "layers": [{ "id": "L1", "number": 1000000, "lock": false }],
              "files": [],
              "clips": [{
                "id": "C1",
                "title": "Intro SVG",
                "layer": 1000000,
                "position": 0.0,
                "start": 0.0,
                "end": 3.0,
                "reader": {
                  "type": "QtImageReader",
                  "path": "@assets/title/intro.svg",
                  "has_video": true,
                  "has_audio": false,
                  "has_single_image": true
                }
              }],
              "effects": [],
              "markers": []
            }"#,
        )
        .unwrap();

        let proj = read_openshot_file(&osp_path).expect("should read .osp with @assets SVG title");
        let clip = &proj.sequences[0].video_tracks[0].clips[0];
        assert_eq!(clip.source_kind, ClipSourceKind::Title);
        let td = clip.title_data.as_ref().expect("recovered SVG TitleData");
        assert_eq!(td.text, "Episode One");
        assert_eq!(td.style.font_family.as_deref(), Some("Inter"));
        assert_eq!(td.style.color_rgb, Some([0x00, 0xff, 0x88]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn openshot_write_and_roundtrip_fidelity() {
        let mut proj = Project {
            name: "RoundTripShow".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "A001.mov".into(),
                path: "/media/A001.mov".into(),
                proxy_path: Some("/proxies/A001_proxy.mp4".into()),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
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
                metadata: BTreeMap::from([("Keywords".into(), "Studio, Day1".into())]),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "seq1".into(),
                name: "Main Edit".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![
                    Track {
                        index: 1,
                        kind: TrackKind::Video,
                        name: "V1".into(),
                        locked: true,
                        clips: vec![
                            Clip {
                                id: "v1".into(),
                                name: "A001.mov".into(),
                                media_id: "m1".into(),
                                media_path: "/media/A001.mov".into(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::Media,
                                start_frame: 0,
                                end_frame: 100,
                                source_in_frame: 25,
                                source_out_frame: 125,
                                source_fps: Rational::FPS_25,
                                source_width: 1920,
                                source_height: 1080,
                                speed_percent: 100.0,
                                enabled: true,
                                link_group_id: Some("grp1".into()),
                                motion: MotionTransform {
                                    scale: 120.0,
                                    scale_y: Some(110.0),
                                    position_x: 0.15,
                                    position_y: -0.2,
                                    rotation: 8.5,
                                    anchor_x: 0.05,
                                    anchor_y: -0.05,
                                    crop_left: 5.0,
                                    crop_right: 10.0,
                                    flip_h: true,
                                    ..Default::default()
                                },
                                opacity: 85.0,
                                blend_mode: BlendMode::Multiply,
                                lumetri_effects: vec![LumetriData {
                                    order: 0,
                                    display_name: "Lumetri Color".into(),
                                    exposure: Some(0.5),
                                    contrast: Some(20.0),
                                    saturation: Some(125.0),
                                    temperature: Some(-15.0),
                                    shadows_wheel: Some(ColorWheel {
                                        hue_deg: 210.0,
                                        luma: 0.45,
                                        saturation: 0.3,
                                    }),
                                    curves: Some(ColorCurves {
                                        luma: vec![
                                            ColorCurvePoint { x: 0.0, y: 0.0 },
                                            ColorCurvePoint { x: 0.5, y: 0.62 },
                                            ColorCurvePoint { x: 1.0, y: 1.0 },
                                        ],
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                }],
                                effects: vec![EffectInstance {
                                    id: "fx1".into(),
                                    match_name: "AE.ADBE Gaussian Blur 2".into(),
                                    display_name: "Gaussian Blur".into(),
                                    category: EffectCategory::Blur,
                                    media_kind: TrackKind::Video,
                                    enabled: true,
                                    is_intrinsic: false,
                                    is_animated: false,
                                    parameters: vec![EffectParameter {
                                        id: "blurriness".into(),
                                        name: "Blurriness".into(),
                                        value: "14.0".into(),
                                        is_animated: false,
                                    }],
                                    masks: vec![MaskLayer {
                                        name: "Box".into(),
                                        enabled: true,
                                        inverted: false,
                                        blend_mode: MaskBlendMode::Add,
                                        feather: 0.0,
                                        opacity: 100.0,
                                        expansion: 0.0,
                                        geometry: MaskGeometry::Quad {
                                            corners: [
                                                (0.25, 0.25),
                                                (0.75, 0.25),
                                                (0.75, 0.75),
                                                (0.25, 0.75),
                                            ],
                                        },
                                        keyframes: Vec::new(),
                                    }],
                                }],
                                ..Default::default()
                            },
                            Clip {
                                id: "v2".into(),
                                name: "ReversedHalfSpeed".into(),
                                media_id: "m1".into(),
                                media_path: "/media/A001.mov".into(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::Media,
                                start_frame: 100,
                                end_frame: 200,
                                source_in_frame: 50,
                                source_out_frame: 100,
                                source_fps: Rational::FPS_25,
                                source_width: 1920,
                                source_height: 1080,
                                speed_percent: 50.0,
                                reversed: true,
                                enabled: true,
                                ..Default::default()
                            },
                        ],
                        transitions: vec![Transition {
                            name: "Wipe".into(),
                            effect_id: "AE.ADBE Wipe".into(),
                            start_frame: 90,
                            end_frame: 110,
                            alignment: "center".into(),
                            parameters: BTreeMap::from([(
                                "direction".into(),
                                "right_to_left".into(),
                            )]),
                        }],
                        ..Default::default()
                    },
                    Track {
                        index: 2,
                        kind: TrackKind::Video,
                        name: "Graphics".into(),
                        clips: vec![
                            Clip {
                                id: "t1".into(),
                                name: "Lower Third".into(),
                                source_kind: ClipSourceKind::Title,
                                media_kind: MediaKind::Image,
                                start_frame: 10,
                                end_frame: 85,
                                source_fps: Rational::FPS_25,
                                enabled: true,
                                title_data: Some(TitleData {
                                    text: "Jane Doe\nDirector".into(),
                                    kind: TitleKind::Basic,
                                    style: TextStyle {
                                        font_family: Some("Arial".into()),
                                        font_style: Some("Bold Italic".into()),
                                        font_size: Some(60.0),
                                        color_rgb: Some([255, 255, 255]),
                                        alignment: TextAlignment::Right,
                                        ..Default::default()
                                    },
                                }),
                                ..Default::default()
                            },
                            Clip {
                                id: "s1".into(),
                                name: "Red Matte".into(),
                                source_kind: ClipSourceKind::SolidColor,
                                media_kind: MediaKind::Image,
                                start_frame: 100,
                                end_frame: 150,
                                source_fps: Rational::FPS_25,
                                enabled: true,
                                solid_color: Some(SolidColorData {
                                    color_rgb: [220, 30, 40],
                                    alpha: 1.0,
                                }),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                ],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    audio_channels: 2,
                    clips: vec![Clip {
                        id: "a1".into(),
                        name: "A001.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/media/A001.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        enabled: true,
                        link_group_id: Some("grp1".into()),
                        volume_db: -6.0,
                        pitch_semitones: -3.0,
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                subtitle_tracks: vec![SubtitleTrack {
                    index: 1,
                    name: "English".into(),
                    language: Some("en".into()),
                    enabled: true,
                    locked: false,
                    style: TextStyle::default(),
                    cues: vec![SubtitleCue {
                        id: "sub1".into(),
                        start_frame: 25,
                        end_frame: 75,
                        text: "Action!".into(),
                        enabled: true,
                        style_override: None,
                    }],
                }],
                audio_buses: vec![],
                markers: vec![Marker {
                    frame: 50,
                    duration_frames: 1,
                    name: "Check VFX".into(),
                    comment: String::new(),
                    color: "Yellow".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        proj.sequences[0].set_audio_sample_rate(Some(48_000));

        let (osp_json, report) =
            encode_openshot_str(&proj, &ConversionOptions::default()).expect("encode .osp");
        assert_eq!(report.target_format, NleFormat::OpenShot);
        assert_eq!(report.sequences_converted, 1);
        assert_eq!(report.video_clips_converted, 4);
        assert_eq!(report.audio_clips_converted, 1);
        assert_eq!(report.grades_attached, 1);
        assert_eq!(report.markers_written, 1);

        // Validate OpenShot `project_recovery.py::validate_project` structural invariants
        let val: serde_json::Value = serde_json::from_str(&osp_json).unwrap();
        assert!(val["clips"].is_array());
        assert!(val["files"].is_array());
        assert!(val["layers"].is_array());
        assert!(val["effects"].is_array());
        assert!(val["markers"].is_array());
        assert_eq!(
            val["profile_settings"]["description"],
            val["profile"]
        );
        for c in val["clips"].as_array().unwrap() {
            assert!(c["position"].as_f64().unwrap().is_finite());
            let s = c["start"].as_f64().unwrap();
            let e = c["end"].as_f64().unwrap();
            assert!(s >= 0.0 && e >= s, "invalid range start={s} end={e}");
            assert!(!c["reader"]["type"].as_str().unwrap().is_empty());
        }

        // Parse back and verify round-trip fidelity
        let rt = parse_openshot_str(&osp_json, "RoundTripShow").expect("re-parse .osp");
        let seq = &rt.sequences[0];
        assert_eq!(seq.width, 1920);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.frame_rate, Rational::FPS_25);

        let v1 = &seq.video_tracks[0].clips[0];
        assert_eq!(v1.start_frame, 0);
        assert_eq!(v1.end_frame, 100);
        assert_eq!(v1.source_in_frame, 25);
        assert_eq!(v1.source_out_frame, 125);
        assert!(v1.motion.flip_h);
        assert!((v1.motion.scale - 120.0).abs() < 1e-2);
        assert!((v1.motion.scale_y.unwrap() - 110.0).abs() < 1e-2);
        assert!((v1.motion.position_x - 0.15).abs() < 1e-3);
        assert!((v1.motion.position_y - (-0.2)).abs() < 1e-3);
        assert!((v1.motion.rotation - 8.5).abs() < 1e-3);
        assert!((v1.motion.anchor_x - 0.05).abs() < 1e-3);
        assert!((v1.motion.anchor_y - (-0.05)).abs() < 1e-3);
        assert!((v1.motion.crop_left - 5.0).abs() < 1e-2);
        assert!((v1.motion.crop_right - 10.0).abs() < 1e-2);
        assert!((v1.opacity - 85.0).abs() < 1e-2);
        assert_eq!(v1.blend_mode, BlendMode::Multiply);
        assert_eq!(v1.lumetri_effects.len(), 1);
        assert!((v1.lumetri_effects[0].exposure.unwrap() - 0.5).abs() < 1e-2);
        assert!((v1.lumetri_effects[0].contrast.unwrap() - 20.0).abs() < 1e-1);
        assert!((v1.lumetri_effects[0].saturation.unwrap() - 125.0).abs() < 1e-1);
        assert!(v1.effects.iter().any(|e| e.match_name == "openshot.Blur" && e.masks.len() == 1));

        // Linked audio merged into clip 1 and split back cleanly with volume & pitch
        let a1 = &seq.audio_tracks[0].clips[0];
        assert!((a1.volume_db - (-6.0)).abs() < 0.1);
        assert!((a1.pitch_semitones - (-3.0)).abs() < 1e-2);

        // Reversed 50% clip
        let v2 = &seq.video_tracks[0].clips[1];
        assert!(v2.reversed);
        assert!((v2.speed_percent - (-50.0)).abs() < 2.0);

        // Title & SolidColor on Track 2
        let t1 = &seq.video_tracks[1].clips[0];
        assert_eq!(t1.source_kind, ClipSourceKind::Title);
        assert_eq!(t1.title_data.as_ref().unwrap().text, "Jane Doe\nDirector");
        assert_eq!(t1.title_data.as_ref().unwrap().style.alignment, TextAlignment::Right);

        let s1 = &seq.video_tracks[1].clips[1];
        assert_eq!(s1.source_kind, ClipSourceKind::SolidColor);
        assert_eq!(s1.solid_color.unwrap().color_rgb, [220, 30, 40]);

        // Wipe transition
        assert_eq!(seq.video_tracks[0].transitions.len(), 1);
        assert_eq!(seq.video_tracks[0].transitions[0].name, "Wipe");
        assert_eq!(
            seq.video_tracks[0].transitions[0]
                .parameters
                .get("direction")
                .map(String::as_str),
            Some("right_to_left")
        );

        // Subtitle track & marker
        assert_eq!(seq.subtitle_tracks.len(), 1);
        assert_eq!(seq.subtitle_tracks[0].cues[0].text, "Action!");
        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].name, "Check VFX");
        assert_eq!(seq.markers[0].color, "Yellow");
        assert_eq!(seq.markers[0].frame, 50);
    }

    #[test]
    fn openshot_auto_flattens_nested_sequence_on_write() {
        let proj = Project {
            name: "NestedShow".into(),
            source_format: NleFormat::PremierePro,
            sequences: vec![
                Sequence {
                    id: "nest1".into(),
                    name: "Inner".into(),
                    kind: SequenceKind::CompoundClip,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_24,
                    duration_frames: 48,
                    start_tc_frame: 0,
                    mark_in: None,
                    mark_out: None,
                    video_tracks: vec![Track {
                        index: 1,
                        kind: TrackKind::Video,
                        name: "V1".into(),
                        clips: vec![Clip {
                            id: "inner_c1".into(),
                            name: "ShotA.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/media/ShotA.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 48,
                            source_in_frame: 0,
                            source_out_frame: 48,
                            source_fps: Rational::FPS_24,
                            source_width: 1920,
                            source_height: 1080,
                            enabled: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    audio_tracks: vec![],
                    subtitle_tracks: vec![],
                    audio_buses: vec![],
                    markers: vec![],
                    metadata: BTreeMap::new(),
                },
                Sequence {
                    id: "main".into(),
                    name: "Main".into(),
                    kind: SequenceKind::Timeline,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_24,
                    duration_frames: 48,
                    start_tc_frame: 0,
                    mark_in: None,
                    mark_out: None,
                    video_tracks: vec![Track {
                        index: 1,
                        kind: TrackKind::Video,
                        name: "V1".into(),
                        clips: vec![Clip {
                            id: "outer_nest".into(),
                            name: "Inner".into(),
                            media_id: "nest1".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::CompoundClip,
                            start_frame: 0,
                            end_frame: 48,
                            source_in_frame: 0,
                            source_out_frame: 48,
                            source_fps: Rational::FPS_24,
                            enabled: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    audio_tracks: vec![],
                    subtitle_tracks: vec![],
                    audio_buses: vec![],
                    markers: vec![],
                    metadata: BTreeMap::new(),
                },
            ],
            ..Default::default()
        };

        let (osp_json, rep) = encode_openshot_str(&proj, &ConversionOptions::default())
            .expect("should flatten and encode .osp");
        assert!(
            rep.messages
                .iter()
                .any(|m| m.code == "OPENSHOT_FLATTENED_NESTED")
        );
        let rt = parse_openshot_str(&osp_json, "NestedShow").unwrap();
        assert_eq!(rt.sequences[0].video_tracks[0].clips[0].media_path, "/media/ShotA.mov");
    }

    #[test]
    fn openshot_reader_hardening_and_edge_cases() {
        // 1. Non-ASCII hex color must not panic
        assert_eq!(schema::parse_hex_color("#日本語"), None);
        assert_eq!(schema::parse_hex_color("#🔥ab"), None);

        // 2. Relative `../../` normalization and `@assets` traversal blocking
        let resolved_rel = schema::resolve_openshot_path(
            "../../media/clip.mp4",
            Some(std::path::Path::new("sub")),
            "Show",
        );
        assert_eq!(resolved_rel.replace('\\', "/"), "../media/clip.mp4");

        let blocked_traversal = schema::resolve_openshot_path(
            "@assets/../../etc/passwd",
            Some(std::path::Path::new("/tmp/proj")),
            "Show",
        );
        assert_eq!(blocked_traversal, "@assets/../../etc/passwd");

        let literal_prefix = schema::resolve_openshot_path(
            "@assets_clip.mp4",
            Some(std::path::Path::new("/tmp/proj")),
            "Show",
        );
        assert_eq!(literal_prefix.replace('\\', "/"), "/tmp/proj/@assets_clip.mp4");

        // 3. OsKeyframe::value_at with INTERP_CONSTANT at interior boundary
        let kf = schema::OsKeyframe::from_points(vec![
            schema::OsPoint::new(1.0, 10.0, schema::INTERP_CONSTANT),
            schema::OsPoint::new(25.0, 50.0, schema::INTERP_CONSTANT),
            schema::OsPoint::new(50.0, 90.0, schema::INTERP_CONSTANT),
        ]);
        assert!((kf.value_at(24.0, 0.0) - 10.0).abs() < 1e-6);
        assert!((kf.value_at(25.0, 0.0) - 50.0).abs() < 1e-6);
        assert!((kf.value_at(49.0, 0.0) - 50.0).abs() < 1e-6);
        assert!((kf.value_at(50.0, 0.0) - 90.0).abs() < 1e-6);

        // 4. Layer number 0, legacy 2.5.x `-1.0` crop sentinel, trimmed curve slicing,
        //    Windows backslash transition/marker/media paths, and trimmed Caption cue clipping
        let raw = r#"{
          "id": "EDGE",
          "fps": { "num": 24, "den": 1 },
          "width": 1920,
          "height": 1080,
          "layers": [{ "id": "L0", "label": "Zero Layer", "number": 0, "lock": true }],
          "files": [],
          "clips": [{
            "id": "C1",
            "layer": 0,
            "position": 0.0,
            "start": 2.0,
            "end": 6.0,
            "crop_x": { "Points": [{ "co": { "X": 1, "Y": 0.0 } }] },
            "crop_y": { "Points": [{ "co": { "X": 1, "Y": 0.0 } }] },
            "crop_width": { "Points": [{ "co": { "X": 1, "Y": -1.0 } }] },
            "crop_height": { "Points": [{ "co": { "X": 1, "Y": -1.0 } }] },
            "alpha": {
              "Points": [
                { "co": { "X": 1, "Y": 0.0 }, "interpolation": 1 },
                { "co": { "X": 241, "Y": 1.0 }, "interpolation": 1 }
              ]
            },
            "reader": {
              "type": "FFmpegReader",
              "path": "C:\\Users\\editor\\Footage\\CamA.mp4",
              "has_video": true,
              "has_audio": false
            }
          }],
          "effects": [
            {
              "id": "TR1",
              "type": "Mask",
              "title": "Transition",
              "layer": 0,
              "position": 0.0,
              "start": 0.0,
              "end": 1.0,
              "mask_reader": { "type": "QtImageReader", "path": "@transitions\\common\\fade.svg" }
            },
            {
              "id": "CAP1",
              "type": "Caption",
              "layer": 0,
              "position": 0.0,
              "start": 2.0,
              "end": 5.0,
              "caption_text": "00:00:00.500 --> 00:00:01.500\nBefore trim\n\n00:00:02.500 --> 00:00:04.000\nInside trim\n\n00:00:06.000 --> 00:00:07.000\nAfter trim"
            }
          ],
          "markers": [
            { "id": "M1", "position": 1.0, "icon": "icons\\green.png", "vector": "" }
          ]
        }"#;

        let proj = parse_openshot_str(raw, "EdgeProj").expect("edge project should parse");
        let seq = &proj.sequences[0];
        assert_eq!(seq.video_tracks[0].name, "Zero Layer");
        assert!(seq.video_tracks[0].locked);
        let clip = &seq.video_tracks[0].clips[0];
        assert_eq!(clip.name, "CamA.mp4");
        assert!(clip.motion.crop_right.abs() < 1e-4);
        assert!(clip.motion.crop_bottom.abs() < 1e-4);
        // Trimmed [2s..6s] slice of 0->100% over [0s..10s] should be 20%..60%
        assert!((clip.opacity - 20.0).abs() < 1.0, "opacity={}", clip.opacity);
        assert_eq!(clip.opacity_keyframes.len(), 2);
        assert!((clip.opacity_keyframes[0].value - 20.0).abs() < 1.0);
        assert!((clip.opacity_keyframes[1].value - 60.0).abs() < 1.0);
        assert_eq!(seq.video_tracks[0].transitions[0].name, "Cross Dissolve");
        assert_eq!(seq.markers[0].color, "Green");
        assert_eq!(seq.subtitle_tracks.len(), 1);
        assert_eq!(seq.subtitle_tracks[0].cues.len(), 1);
        assert_eq!(seq.subtitle_tracks[0].cues[0].text, "Inside trim");
        assert_eq!(seq.subtitle_tracks[0].cues[0].start_frame, 12);
        assert_eq!(seq.subtitle_tracks[0].cues[0].end_frame, 48);
    }

    #[test]
    fn openshot_writer_review_regressions_roundtrip() {
        let proj = Project {
            name: "WriterRegressions".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![
                MediaAsset {
                    id: "m_mono".into(),
                    name: "MonoMic.wav".into(),
                    path: "/media/MonoMic.wav".into(),
                    proxy_path: None,
                    media_kind: MediaKind::Audio,
                    width: 0,
                    height: 0,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 250,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 1,
                    audio_sample_rate: 48_000,
                    audio_stream_channels: vec![1],
                    audio_track_mappings: vec![],
                    color_space: None,
                    video_codec: None,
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
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
                MediaAsset {
                    id: "m_stereo".into(),
                    name: "StereoClip.mov".into(),
                    path: "/media/StereoClip.mov".into(),
                    proxy_path: None,
                    media_kind: MediaKind::Video,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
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
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
            ],
            sequences: vec![Sequence {
                id: "seq1".into(),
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
                    clips: vec![
                        Clip {
                            id: "v1".into(),
                            name: "StereoClip.mov".into(),
                            media_id: "m_stereo".into(),
                            media_path: "/media/StereoClip.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            enabled: true,
                            link_group_id: Some("grp_st".into()),
                            fade_in_frames: 40,
                            fade_out_frames: 40,
                            motion: MotionTransform {
                                scale: 100.0,
                                scale_y: Some(80.0),
                                scale_keyframes: vec![
                                    ScalarKeyframe::linear(0.0, 100.0),
                                    ScalarKeyframe::linear(2.0, 140.0),
                                ],
                                ..Default::default()
                            },
                            lumetri_effects: vec![LumetriData {
                                order: 0,
                                display_name: "Grade".into(),
                                offset_rgb: Some([0.2, -0.1, -0.1]),
                                ..Default::default()
                            }],
                            effects: vec![
                                EffectInstance {
                                    id: "fx_key".into(),
                                    match_name: "openshot.ChromaKey".into(),
                                    display_name: "Chroma Key".into(),
                                    category: EffectCategory::Keying,
                                    media_kind: TrackKind::Video,
                                    enabled: true,
                                    is_intrinsic: false,
                                    is_animated: false,
                                    parameters: vec![EffectParameter {
                                        id: "color".into(),
                                        name: "color".into(),
                                        value: "#0000ff".into(),
                                        is_animated: false,
                                    }],
                                    masks: vec![],
                                },
                                EffectInstance {
                                    id: "fx_blur".into(),
                                    match_name: "AE.Impact_Blur_FX".into(),
                                    display_name: "Gaussian Blur".into(),
                                    category: EffectCategory::Blur,
                                    media_kind: TrackKind::Video,
                                    enabled: true,
                                    is_intrinsic: false,
                                    is_animated: false,
                                    parameters: vec![],
                                    masks: vec![
                                        MaskLayer {
                                            name: "Disabled".into(),
                                            enabled: false,
                                            inverted: false,
                                            blend_mode: MaskBlendMode::Add,
                                            feather: 0.0,
                                            opacity: 100.0,
                                            expansion: 0.0,
                                            geometry: MaskGeometry::Quad {
                                                corners: [(0.0, 0.0), (0.1, 0.0), (0.1, 0.1), (0.0, 0.1)],
                                            },
                                            keyframes: vec![],
                                        },
                                        MaskLayer {
                                            name: "ActiveInverted".into(),
                                            enabled: true,
                                            inverted: true,
                                            blend_mode: MaskBlendMode::Add,
                                            feather: 0.0,
                                            opacity: 100.0,
                                            expansion: 0.0,
                                            geometry: MaskGeometry::Quad {
                                                corners: [(0.2, 0.2), (0.8, 0.2), (0.8, 0.8), (0.2, 0.8)],
                                            },
                                            keyframes: vec![],
                                        },
                                    ],
                                },
                            ],
                            ..Default::default()
                        },
                        Clip {
                            id: "v_rev".into(),
                            name: "RevClip".into(),
                            media_id: "m_stereo".into(),
                            media_path: "/media/StereoClip.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 50,
                            end_frame: 100,
                            source_in_frame: 25,
                            source_out_frame: 75,
                            source_fps: Rational::FPS_25,
                            speed_percent: 100.0,
                            reversed: true,
                            enabled: true,
                            ..Default::default()
                        },
                        Clip {
                            id: "v_title".into(),
                            name: "HighSrcInTitle".into(),
                            media_kind: MediaKind::Image,
                            source_kind: ClipSourceKind::Title,
                            start_frame: 100,
                            end_frame: 150,
                            source_in_frame: 90_000, // 01:00:00:00 at 25fps
                            source_out_frame: 90_050,
                            source_fps: Rational::FPS_25,
                            enabled: true,
                            title_data: Some(TitleData {
                                text: "Synthetic".into(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    audio_channels: 2,
                    clips: vec![
                        Clip {
                            id: "a1".into(),
                            name: "StereoClip.mov".into(),
                            media_id: "m_stereo".into(),
                            media_path: "/media/StereoClip.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            enabled: true,
                            link_group_id: Some("grp_st".into()),
                            audio_source_channels: vec![(1, 1), (1, 2)],
                            ..Default::default()
                        },
                        Clip {
                            id: "a_mono".into(),
                            name: "MonoMic.wav".into(),
                            media_id: "m_mono".into(),
                            media_path: "/media/MonoMic.wav".into(),
                            media_kind: MediaKind::Audio,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 50,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            enabled: true,
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        // 1. include_lumetri_grades: false must suppress ColorGrade emission
        let (no_grade_json, no_grade_rep) = encode_openshot_str(
            &proj,
            &ConversionOptions {
                include_lumetri_grades: false,
                ..Default::default()
            },
        )
        .expect("encode without grades");
        assert_eq!(no_grade_rep.grades_attached, 0);
        let rt_no_grade = parse_openshot_str(&no_grade_json, "NoGrade").unwrap();
        assert!(rt_no_grade.sequences[0].video_tracks[0].clips[0].lumetri_effects.is_empty());

        // 2. Full encode & JSON structural + round-trip checks
        let (json_str, _rep) = encode_openshot_str(&proj, &ConversionOptions::default()).unwrap();
        let val: serde_json::Value = serde_json::from_str(&json_str).unwrap();

        // Overlapping fade points must be strictly ascending
        let alpha_pts = val["clips"][0]["alpha"]["Points"].as_array().unwrap();
        for w in alpha_pts.windows(2) {
            assert!(w[1]["co"]["X"].as_f64().unwrap() > w[0]["co"]["X"].as_f64().unwrap());
        }
        // Synthetic title clip must start at 0.0 (not 3600s)
        assert!((val["clips"][2]["start"].as_f64().unwrap()).abs() < 1e-6);

        let rt = parse_openshot_str(&json_str, "WriterRegressions").unwrap();
        // Mono asset stays 1 channel
        let mono_asset = rt.media_assets.iter().find(|a| a.name == "MonoMic.wav").unwrap();
        assert_eq!(mono_asset.audio_channels, 1);
        // Stereo clip does NOT get truncated to channel_filter = 0
        let a1 = &rt.sequences[0].audio_tracks[0].clips[0];
        assert!(a1.audio_source_channels.is_empty());
        assert_eq!(a1.audio_channel, 0);

        // Animated scale_x + static scale_y preserves static scale_y = 80.0
        let v1 = &rt.sequences[0].video_tracks[0].clips[0];
        assert!((v1.motion.scale_y.unwrap() - 80.0).abs() < 1e-2);
        assert!(v1.motion.scale_y_keyframes.is_empty());

        // Global wheel offset_rgb round-trips without squaring chroma magnitude
        let off = v1.lumetri_effects[0].offset_rgb.expect("offset_rgb");
        assert!((off[0] - 0.2).abs() < 0.02, "offset_rgb={off:?}");
        assert!((off[1] - (-0.1)).abs() < 0.02, "offset_rgb={off:?}");
        assert!((off[2] - (-0.1)).abs() < 0.02, "offset_rgb={off:?}");

        // ChromaKey preserves blue key color (#0000ff), Blur skips disabled mask and preserves mask_invert
        let key = v1.effects.iter().find(|e| e.match_name == "openshot.ChromaKey").unwrap();
        assert!(key.parameters.iter().any(|p| p.id == "color" && p.value == "#0000ff"));
        let blur = v1.effects.iter().find(|e| e.match_name == "openshot.Blur").unwrap();
        assert_eq!(blur.masks.len(), 1);
        assert!(blur.masks[0].inverted);

        // Reversed clip keeps source_in_frame <= source_out_frame
        let v_rev = &rt.sequences[0].video_tracks[0].clips[1];
        assert!(v_rev.reversed);
        assert!(v_rev.source_in_frame <= v_rev.source_out_frame);
    }

    #[test]
    fn openshot_animated_single_axis_position_preserves_interpolation_over_static_hold() {
        // OpenShot stores unanimated properties as a 1-point INTERP_CONSTANT (2 / Hold) curve at X=1.
        // An animated location_x (Linear) paired with a static location_y (Hold) must stay Linear
        // for both untrimmed (start=0) and trimmed (start>0) clips.
        let osp = r#"{
            "width": 1920,
            "height": 1080,
            "fps": {"num": 25, "den": 1},
            "layers": [{"id": "L1", "number": 1000000, "label": "Track 1", "lock": false}],
            "files": [{
                "id": "F1",
                "path": "/media/clip.mp4",
                "media_type": "video",
                "width": 1920,
                "height": 1080,
                "fps": {"num": 25, "den": 1},
                "duration": 10.0,
                "video_length": "250",
                "has_video": true,
                "has_audio": false
            }],
            "clips": [
                {
                    "id": "C_UNTRIMMED",
                    "file_id": "F1",
                    "layer": 1000000,
                    "position": 0.0,
                    "start": 0.0,
                    "end": 2.0,
                    "location_x": {"Points": [
                        {"co": {"X": 1, "Y": 0.0}, "interpolation": 1},
                        {"co": {"X": 51, "Y": 0.25}, "interpolation": 1}
                    ]},
                    "location_y": {"Points": [
                        {"co": {"X": 1, "Y": 0.0}, "interpolation": 2}
                    ]}
                },
                {
                    "id": "C_TRIMMED",
                    "file_id": "F1",
                    "layer": 1000000,
                    "position": 2.0,
                    "start": 1.0,
                    "end": 3.0,
                    "location_x": {"Points": [
                        {"co": {"X": 1, "Y": 0.0}, "interpolation": 1},
                        {"co": {"X": 101, "Y": 0.5}, "interpolation": 1}
                    ]},
                    "location_y": {"Points": [
                        {"co": {"X": 1, "Y": 0.0}, "interpolation": 2}
                    ]}
                }
            ]
        }"#;

        let proj = parse_openshot_str(osp, "SingleAxisAnim").unwrap();
        let clips = &proj.sequences[0].video_tracks[0].clips;
        assert_eq!(clips.len(), 2);

        let untrimmed_kfs = &clips[0].motion.position_keyframes;
        assert_eq!(untrimmed_kfs.len(), 2);
        assert_eq!(untrimmed_kfs[0].interpolation, KeyframeInterpolation::Linear);
        assert_eq!(untrimmed_kfs[1].interpolation, KeyframeInterpolation::Linear);

        let trimmed_kfs = &clips[1].motion.position_keyframes;
        assert_eq!(trimmed_kfs.len(), 2);
        assert_eq!(trimmed_kfs[0].interpolation, KeyframeInterpolation::Linear);
    }

    #[test]
    fn openshot_writer_bounds_extreme_pixel_aspect_ratios() {
        let mut proj = Project {
            name: "ExtremePar".into(),
            source_format: NleFormat::OpenShot,
            ..Default::default()
        };
        for (idx, par) in [1e-4_f64, 1e18_f64, -1.0_f64, f64::NAN, 4.0 / 3.0]
            .into_iter()
            .enumerate()
        {
            proj.media_assets.push(MediaAsset {
                id: format!("m{idx}"),
                name: format!("clip_{idx}.mov"),
                path: format!("/media/clip_{idx}.mov"),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 50,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 0,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![],
                audio_track_mappings: vec![],
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: Default::default(),
                data_levels: Default::default(),
                pixel_aspect_ratio: Some(par),
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: vec![],
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            });
        }
        proj.sequences.push(Sequence {
            id: "seq1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: Default::default(),
        });

        let (json_str, _) = encode_openshot_str(&proj, &ConversionOptions::default()).unwrap();
        let val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        let files = val["files"].as_array().unwrap();
        assert_eq!(files.len(), 5);
        // Tiny positive, huge, negative, and NaN PARs all clamp to 1:1 instead of 16:9 or overflow
        for f in &files[..4] {
            assert_eq!(f["pixel_ratio"]["num"].as_i64(), Some(1));
            assert_eq!(f["pixel_ratio"]["den"].as_i64(), Some(1));
        }
        assert_eq!(files[4]["pixel_ratio"]["num"].as_i64(), Some(4));
        assert_eq!(files[4]["pixel_ratio"]["den"].as_i64(), Some(3));
    }
}
