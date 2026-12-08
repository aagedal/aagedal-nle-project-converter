pub mod reader;
pub mod writer;

pub use reader::{Fcp7XmlReader, parse_fcp7_xml_str, read_fcp7_xml_file};
pub use writer::{Fcp7XmlWriter, write_fcp7_xml_file};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;
    use std::fs;

    #[test]
    fn exports_multiple_timelines_with_bins_and_speed_ramps_and_roundtrips() {
        let dir = std::env::temp_dir().join("aagedal_fcp7_multi_seq_test");
        let _ = fs::remove_dir_all(&dir);
        let out = dir.join("multi.xml");

        let mk_seq = |id: &str, name: &str, with_ramp: bool| Sequence {
            id: id.into(),
            name: name.into(),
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
                    id: format!("c-{id}"),
                    name: "Shared.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Volumes/Media/Shared.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 125,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    speed_percent: 125.0,
                    reversed: false,
                    speed_keyframes: if with_ramp {
                        vec![
                            SpeedKeyframe::linear(0.0, 0.0),
                            SpeedKeyframe::linear(2.0, 1.0),
                            SpeedKeyframe::linear(4.0, 5.0),
                        ]
                    } else {
                        vec![]
                    },
                    retime_interpolation: if with_ramp {
                        RetimeInterpolation::FrameBlending
                    } else {
                        RetimeInterpolation::Default
                    },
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
                }],
                transitions: vec![],
                markers: vec![],
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let proj = Project {
            name: "MultiProject".into(),
            source_format: NleFormat::DaVinciResolve,
            bins: vec![ProjectBin {
                id: "b1".into(),
                name: "Edits".into(),
                parent_id: None,
                media_paths: vec![],
                sequence_ids: vec!["s1".into()],
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![mk_seq("s1", "Reel_1", true), mk_seq("s2", "Reel_2", false)],
            ..Default::default()
        };

        let report = write_fcp7_xml_file(&proj, &out, &ConversionOptions::default()).unwrap();
        assert_eq!(report.sequences_converted, 2);
        assert_eq!(report.bins_created, 1);
        assert_eq!(report.video_clips_converted, 2);
        assert_eq!(report.media_assets_linked, 1);

        let raw = fs::read_to_string(&out).unwrap();
        assert!(raw.contains("<project>"));
        assert!(raw.contains("<bin id="));
        assert!(raw.contains("<parameterid>graphdict</parameterid>"));
        assert!(raw.contains("<parameterid>frameblending</parameterid>"));

        let read_back = read_fcp7_xml_file(&out).expect("read back multi-sequence FCP7 XML");
        assert_eq!(read_back.name, "MultiProject");
        assert_eq!(read_back.bins.len(), 1);
        assert_eq!(read_back.bins[0].name, "Edits");
        assert_eq!(read_back.sequences.len(), 2);

        let r1 = read_back
            .sequences
            .iter()
            .find(|s| s.name == "Reel_1")
            .expect("Reel_1");
        let c1 = &r1.video_tracks[0].clips[0];
        assert_eq!(c1.speed_keyframes.len(), 3);
        assert!((c1.speed_keyframes[1].timeline_sec - 2.0).abs() < 1e-3);
        assert!((c1.speed_keyframes[1].source_sec - 1.0).abs() < 1e-3);
        assert!((c1.speed_keyframes[2].source_sec - 5.0).abs() < 1e-3);
        assert_eq!(c1.retime_interpolation, RetimeInterpolation::FrameBlending);

        let r2 = read_back
            .sequences
            .iter()
            .find(|s| s.name == "Reel_2")
            .expect("Reel_2");
        assert_eq!(
            r2.video_tracks[0].clips[0].media_path,
            "/Volumes/Media/Shared.mov"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrips_fcp7_xml_motion_crop_opacity_blend_links_transitions_speed_and_markers() {
        let dir = std::env::temp_dir().join("aagedal_fcp7_roundtrip_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let xml_path = dir.join("roundtrip.xml");

        let proj = Project {
            name: "Fcp7Roundtrip".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Interview_Søndag.mov".into(),
                path: "/Volumes/Media/Shoot #1/Interview_Søndag.mov".into(),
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
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main_Edit".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 150,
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
                            id: "v1".into(),
                            name: "Interview_Søndag.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/Media/Shoot #1/Interview_Søndag.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 10,
                            source_out_frame: 60,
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
                            link_group_id: Some("lg-1".into()),
                            label_name: Some("Iris".into()),
                            label_preset_index: None,
                            motion: MotionTransform {
                                scale: 125.0,
                                position_x: 0.12,
                                position_y: -0.08,
                                rotation: 15.0,
                                crop_left: 5.0,
                                crop_right: 10.0,
                                ..Default::default()
                            },
                            opacity: 75.0,
                            blend_mode: BlendMode::Overlay,
                            lumetri_effects: vec![],
                            effects: vec![],
                            markers: vec![Marker {
                                frame: 20,
                                duration_frames: 4,
                                name: "ClipNote".into(),
                                comment: "Trim slightly".into(),
                                color: "Green".into(),
                                scope: MarkerScope::Clip,
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        Clip {
                            id: "v2".into(),
                            name: "ReverseDisabled".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/Media/Shoot #1/Interview_Søndag.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 100,
                            end_frame: 150,
                            source_in_frame: 100,
                            source_out_frame: 150,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            speed_percent: 100.0,
                            reversed: true,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
                            enabled: false,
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
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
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
                        name: "Interview_Søndag.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Volumes/Media/Shoot #1/Interview_Søndag.mov".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 10,
                        source_out_frame: 60,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 0,
                        source_height: 0,
                        speed_percent: 50.0,
                        reversed: false,
                        speed_keyframes: vec![],
                        retime_interpolation: RetimeInterpolation::Default,
                        enabled: true,
                        audio_channel: 1,
                        audio_source_channels: Vec::new(),
                        link_group_id: Some("lg-1".into()),
                        label_name: None,
                        label_preset_index: None,
                        motion: MotionTransform::default(),
                        opacity: 100.0,
                        blend_mode: BlendMode::Normal,
                        lumetri_effects: vec![],
                        effects: vec![],
                        markers: vec![],
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: vec![],
                markers: vec![Marker {
                    frame: 30,
                    duration_frames: 1,
                    name: "SeqMark".into(),
                    comment: "Check audio".into(),
                    color: "Red".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        write_fcp7_xml_file(&proj, &xml_path, &ConversionOptions::default()).unwrap();
        let read_back = read_fcp7_xml_file(&xml_path).expect("read back FCP7 XML");

        assert_eq!(read_back.source_format, NleFormat::Fcp7Xml);
        assert_eq!(read_back.sequences.len(), 1);
        let seq = &read_back.sequences[0];
        assert_eq!(seq.name, "Main_Edit");
        assert_eq!(seq.width, 1920);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.frame_rate, Rational::FPS_25);
        assert_eq!(seq.start_tc_frame, 90_000);

        let v0 = &seq.video_tracks[0].clips[0];
        assert_eq!(
            v0.media_path,
            "/Volumes/Media/Shoot #1/Interview_Søndag.mov"
        );
        assert_eq!(v0.start_frame, 0);
        assert_eq!(v0.end_frame, 100);
        assert_eq!(v0.source_in_frame, 10);
        assert_eq!(v0.source_out_frame, 60);
        assert!((v0.speed_percent - 50.0).abs() < 0.05);
        assert!(!v0.reversed);
        assert!((v0.motion.scale - 125.0).abs() < 1e-2);
        assert!((v0.motion.position_x - 0.12).abs() < 1e-3);
        assert!((v0.motion.position_y - (-0.08)).abs() < 1e-3);
        assert!((v0.motion.rotation - 15.0).abs() < 1e-2);
        assert!((v0.motion.crop_left - 5.0).abs() < 1e-2);
        assert!((v0.motion.crop_right - 10.0).abs() < 1e-2);
        assert!((v0.opacity - 75.0).abs() < 1e-2);
        assert_eq!(v0.blend_mode, BlendMode::Overlay);
        assert_eq!(v0.label_name.as_deref(), Some("Iris"));
        assert_eq!(v0.markers.len(), 1);
        assert_eq!(v0.markers[0].color, "Green");

        // Linked V1 + A1 share link_group_id
        let a0 = &seq.audio_tracks[0].clips[0];
        assert!(v0.link_group_id.is_some());
        assert_eq!(v0.link_group_id, a0.link_group_id);

        // Clip 2: reverse + disabled
        let v1 = &seq.video_tracks[0].clips[1];
        assert!(v1.reversed);
        assert!(!v1.enabled);

        // Transition
        assert_eq!(seq.video_tracks[0].transitions.len(), 1);
        assert_eq!(seq.video_tracks[0].transitions[0].start_frame, 90);
        assert_eq!(seq.video_tracks[0].transitions[0].end_frame, 110);

        // Sequence marker
        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].frame, 30);
        assert_eq!(seq.markers[0].color, "Red");

        // Asset TC
        assert_eq!(read_back.media_assets[0].source_tc_frame, 90_000);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_premiere_style_project_bins_minus_one_transitions_nested_seq_and_effects() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="5">
  <project>
    <name>Documentary_Project</name>
    <children>
      <bin>
        <name>Dailies</name>
        <children>
          <clip id="master-1">
            <name>A001.mov</name>
            <duration>300</duration>
            <rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
            <logginginfo>
              <description>Wide exterior</description>
              <scene>4A</scene>
            </logginginfo>
            <media>
              <video>
                <track>
                  <clipitem id="mc-v1">
                    <file id="file-1">
                      <name>A001.mov</name>
                      <pathurl>file://localhost/Volumes/SSD/Dailies/A001.mov</pathurl>
                      <rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
                      <duration>300</duration>
                      <timecode>
                        <rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
                        <string>01:00:00:00</string>
                        <frame>86400</frame>
                        <reel><name>REEL_01</name></reel>
                      </timecode>
                      <media>
                        <video><samplecharacteristics><width>3840</width><height>2160</height></samplecharacteristics></video>
                        <audio><samplecharacteristics><samplerate>48000</samplerate></samplecharacteristics><channelcount>2</channelcount></audio>
                      </media>
                    </file>
                  </clipitem>
                </track>
              </video>
            </media>
          </clip>
          <clip id="master-unused">
            <name>Unused_Broll.mov</name>
            <file id="file-unused">
              <name>Unused_Broll.mov</name>
              <pathurl>file://localhost/Volumes/SSD/Dailies/Unused_Broll.mov</pathurl>
              <rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
              <duration>120</duration>
            </file>
          </clip>
        </children>
      </bin>
      <sequence id="seq-nested">
        <name>Sub_Graphics</name>
        <duration>48</duration>
        <rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
        <media>
          <video>
            <format><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></format>
            <track>
              <clipitem id="sub-c1">
                <name>A001.mov</name>
                <start>0</start><end>48</end><in>0</in><out>48</out>
                <file id="file-1"/>
              </clipitem>
            </track>
          </video>
        </media>
      </sequence>
      <sequence id="seq-main">
        <name>Main_Cut</name>
        <duration>148</duration>
        <rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
        <timecode>
          <rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
          <string>01:00:00:00</string>
          <frame>86400</frame>
        </timecode>
        <media>
          <video>
            <format><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></format>
            <track>
              <clipitem id="ci-1">
                <name>Shot_1</name>
                <start>0</start>
                <end>-1</end>
                <in>10</in>
                <out>60</out>
                <file id="file-1"/>
                <filter>
                  <enabled>TRUE</enabled>
                  <effect>
                    <name>Gaussian Blur</name>
                    <effectid>AE.ADBE Gaussian Blur 2</effectid>
                    <effectcategory>Blur &amp; Sharpen</effectcategory>
                    <mediatype>video</mediatype>
                    <parameter>
                      <name>Blurriness</name>
                      <parameterid>blur</parameterid>
                      <value>22.5</value>
                    </parameter>
                  </effect>
                </filter>
              </clipitem>
              <transitionitem>
                <start>40</start>
                <end>60</end>
                <alignment>center</alignment>
                <effect>
                  <name>Cross Dissolve</name>
                  <effectid>Cross Dissolve</effectid>
                </effect>
              </transitionitem>
              <clipitem id="ci-2">
                <name>Shot_2</name>
                <start>-1</start>
                <end>100</end>
                <in>60</in>
                <out>110</out>
                <file id="file-1"/>
              </clipitem>
              <clipitem id="ci-nested">
                <name>Sub_Graphics</name>
                <start>100</start>
                <end>148</end>
                <in>0</in>
                <out>48</out>
                <sequence id="seq-nested"/>
              </clipitem>
            </track>
          </video>
        </media>
        <marker>
          <name>PointMarker</name>
          <comment>Check cut</comment>
          <in>50</in>
          <out>-1</out>
        </marker>
      </sequence>
    </children>
  </project>
</xmeml>"#;

        let proj = parse_fcp7_xml_str(xml, "Fallback").expect("parse Premiere XMEML");
        assert_eq!(proj.name, "Documentary_Project");
        assert_eq!(proj.bins.len(), 1);
        assert_eq!(proj.bins[0].name, "Dailies");
        assert_eq!(proj.bins[0].media_paths.len(), 2);
        assert_eq!(proj.media_assets.len(), 2);

        let a001 = proj
            .media_assets
            .iter()
            .find(|a| a.name == "A001.mov")
            .expect("A001 asset");
        assert_eq!(a001.frame_rate, Rational::FPS_23_976);
        assert_eq!(a001.width, 3840);
        assert_eq!(a001.source_tc_frame, 86_400);
        assert_eq!(a001.metadata.get("Scene").map(String::as_str), Some("4A"));
        assert_eq!(
            a001.metadata.get("Tape Name").map(String::as_str),
            Some("REEL_01")
        );

        let main = proj
            .sequences
            .iter()
            .find(|s| s.name == "Main_Cut")
            .expect("Main_Cut");
        assert_eq!(main.frame_rate, Rational::FPS_23_976);
        assert_eq!(main.start_tc_frame, 86_400);
        assert_eq!(main.video_tracks[0].clips.len(), 3);

        // -1 boundaries resolved from transition 40..60 center -> cut frame 50!
        assert_eq!(main.video_tracks[0].clips[0].start_frame, 0);
        assert_eq!(main.video_tracks[0].clips[0].end_frame, 50);
        assert_eq!(main.video_tracks[0].clips[0].effects.len(), 1);
        assert_eq!(
            main.video_tracks[0].clips[0].effects[0].match_name,
            "AE.ADBE Gaussian Blur 2"
        );
        assert_eq!(main.video_tracks[0].clips[1].start_frame, 50);
        assert_eq!(main.video_tracks[0].clips[1].end_frame, 100);

        // Nested sequence clipitem
        let nested_clip = &main.video_tracks[0].clips[2];
        assert_eq!(nested_clip.source_kind, ClipSourceKind::NestedSequence);
        assert_eq!(nested_clip.media_id, "seq-nested");

        // Point marker with out=-1 becomes duration 1
        assert_eq!(main.markers.len(), 1);
        assert_eq!(main.markers[0].frame, 50);
        assert_eq!(main.markers[0].duration_frames, 1);
    }

    #[test]
    fn parses_resolve_fcp7_generator_title_slug_adjustment_center_offset_pan_and_mono_tracks() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xmeml version="5">
  <sequence>
    <name>Resolve_Edit</name>
    <duration>200</duration>
    <rate><timebase>50</timebase><ntsc>FALSE</ntsc></rate>
    <media>
      <video>
        <format><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></format>
        <track>
          <clipitem id="adj-0">
            <name>Adjustment Clip</name>
            <rate><timebase>50</timebase><ntsc>FALSE</ntsc></rate>
            <start>10</start><end>110</end><in>0</in><out>100</out>
            <file id="slug-1">
              <name>Slug</name>
              <mediaSource>Slug</mediaSource>
            </file>
            <compositemode>difference</compositemode>
            <filter>
              <enabled>TRUE</enabled>
              <effect>
                <name>Basic Motion</name><effectid>basic</effectid>
                <parameter><parameterid>scale</parameterid><value>118</value></parameter>
                <parameter><parameterid>centerOffset</parameterid><value><horiz>-0.0145833</horiz><vert>0.02</vert></value></parameter>
              </effect>
            </filter>
          </clipitem>
        </track>
        <track>
          <generatoritem id="Rich 0">
            <name>Rich</name>
            <rate><timebase>50</timebase><ntsc>FALSE</ntsc></rate>
            <start>0</start><end>75</end><in>0</in><out>75</out>
            <effect>
              <name>Text</name><effectid>Text</effectid><effecttype>generator</effecttype>
              <parameter><parameterid>str</parameterid><value>Basic Title Text</value></parameter>
              <parameter><parameterid>fontname</parameterid><value>Open Sans</value></parameter>
              <parameter><parameterid>fontsize</parameterid><value>96</value></parameter>
            </effect>
          </generatoritem>
          <clipitem id="fusion-0">
            <name>Fusion Title</name>
            <rate><timebase>50</timebase><ntsc>FALSE</ntsc></rate>
            <start>100</start><end>180</end><in>0</in><out>80</out>
            <file id="slug-1"/>
          </clipitem>
        </track>
      </video>
      <audio>
        <track>
          <clipitem id="aud-1">
            <name>Interview.mxf</name>
            <rate><timebase>50</timebase><ntsc>FALSE</ntsc></rate>
            <start>0</start><end>100</end><in>0</in><out>100</out>
            <file id="file-mxf">
              <name>Interview.mxf</name>
              <pathurl>file:///Media/Interview.mxf</pathurl>
              <media><audio><channelcount>2</channelcount></audio></media>
            </file>
            <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>
            <filter>
              <enabled>TRUE</enabled>
              <effect>
                <name>Audio Pan</name><effectid>audiopan</effectid>
                <parameter><parameterid>pan</parameterid><value>-0.5</value></parameter>
              </effect>
            </filter>
          </clipitem>
        </track>
        <track>
          <clipitem id="aud-2">
            <name>Interview.mxf</name>
            <rate><timebase>50</timebase><ntsc>FALSE</ntsc></rate>
            <start>0</start><end>100</end><in>0</in><out>100</out>
            <file id="file-mxf"/>
            <sourcetrack><mediatype>audio</mediatype><trackindex>2</trackindex></sourcetrack>
          </clipitem>
        </track>
      </audio>
    </media>
  </sequence>
</xmeml>"#;

        let proj = parse_fcp7_xml_str(xml, "Fallback").expect("parse Resolve FCP7 XML");
        // No bogus "Slug" media asset
        assert_eq!(proj.media_assets.len(), 1);
        assert_eq!(proj.media_assets[0].name, "Interview.mxf");

        let seq = &proj.sequences[0];
        let adj = &seq.video_tracks[0].clips[0];
        assert_eq!(adj.source_kind, ClipSourceKind::AdjustmentLayer);
        assert_eq!(adj.blend_mode, BlendMode::Difference);
        assert!((adj.motion.scale - 118.0).abs() < 1e-3);
        assert!((adj.motion.anchor_x - (-0.0145833)).abs() < 1e-5);
        assert!((adj.motion.anchor_y - 0.02).abs() < 1e-5);

        let rich = &seq.video_tracks[1].clips[0];
        assert_eq!(rich.source_kind, ClipSourceKind::Title);
        assert_eq!(rich.start_frame, 0);
        assert_eq!(rich.end_frame, 75);
        let td = rich.title_data.as_ref().expect("generatoritem title");
        assert_eq!(td.text, "Basic Title Text");
        assert_eq!(td.style.font_family.as_deref(), Some("Open Sans"));
        assert_eq!(td.style.font_size, Some(96.0));

        let fusion = &seq.video_tracks[1].clips[1];
        assert_eq!(fusion.source_kind, ClipSourceKind::Title);
        assert_eq!(
            fusion.title_data.as_ref().map(|t| t.kind),
            Some(TitleKind::FusionTextPlus)
        );

        assert_eq!(seq.audio_tracks.len(), 2);
        assert_eq!(seq.audio_tracks[0].audio_channels, 1);
        assert_eq!(seq.audio_tracks[1].audio_channels, 1);
        assert!((seq.audio_tracks[0].clips[0].pan - (-50.0)).abs() < 1e-3);
        assert_eq!(seq.audio_tracks[0].clips[0].audio_channel, 1);
        assert_eq!(seq.audio_tracks[1].clips[0].audio_channel, 2);
    }

    #[test]
    fn fcp7xml_decodes_mixed_fps_clipitem_filter_keyframes_in_clip_rate() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xmeml version="4">
  <sequence id="seq-1">
    <name>MixedFpsKfs</name>
    <duration>60</duration>
    <rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate>
    <media>
      <video>
        <format><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></format>
        <track>
          <clipitem id="clip-1">
            <name>Clip60</name>
            <rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate>
            <start>0</start>
            <end>60</end>
            <in>300</in>
            <out>360</out>
            <file id="file-1">
              <name>Clip60.mov</name>
              <pathurl>file://localhost/media/Clip60.mov</pathurl>
              <rate><timebase>60</timebase><ntsc>FALSE</ntsc></rate>
              <duration>1200</duration>
            </file>
            <filter>
              <effect>
                <name>Opacity</name>
                <effectid>opacity</effectid>
                <parameter>
                  <parameterid>opacity</parameterid>
                  <value>0</value>
                  <keyframe><when>300</when><value>0</value></keyframe>
                  <keyframe><when>330</when><value>100</value></keyframe>
                </parameter>
              </effect>
            </filter>
          </clipitem>
        </track>
      </video>
    </media>
  </sequence>
</xmeml>"#;
        let path = std::env::temp_dir().join(format!("nle_fcp7_mixed_kf_{}.xml", std::process::id()));
        std::fs::write(&path, xml).unwrap();
        let proj = read_fcp7_xml_file(&path).expect("read fcp7xml");
        let _ = std::fs::remove_file(&path);
        let clip = &proj.sequences[0].video_tracks[0].clips[0];
        assert_eq!(clip.opacity_keyframes.len(), 2);
        assert!(clip.opacity_keyframes[0].time_sec.abs() < 1e-3);
        assert!(
            (clip.opacity_keyframes[1].time_sec - 1.0).abs() < 1e-3,
            "expected keyframe at 1.0s (30f @ 30fps), got {}",
            clip.opacity_keyframes[1].time_sec
        );
    }

    #[test]
    fn fcp7xml_writer_emits_tail_transition_before_one_frame_gap() {
        let fps = Rational::FPS_25;
        let proj = Project {
            name: "OneFrameGapTr".into(),
            source_format: NleFormat::Fcp7Xml,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 200,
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
                            name: "A".into(),
                            media_path: "/Media/A.mov".into(),
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: fps,
                            ..Default::default()
                        },
                        Clip {
                            id: "c2".into(),
                            name: "B".into(),
                            media_path: "/Media/B.mov".into(),
                            start_frame: 101,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 99,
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
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!(
            "nle_fcp7_1f_gap_tr_{}.xml",
            std::process::id()
        ));
        write_fcp7_xml_file(&proj, &out, &ConversionOptions::default()).expect("write fcp7xml");
        let xml = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        let pos_tr = xml.find("<transitionitem>").expect("transitionitem emitted");
        let pos_b = xml.find("<name>B</name>").expect("clip B emitted");
        assert!(
            pos_tr < pos_b,
            "tail transition ending before 1-frame gap must be emitted right after Clip A, not orphaned after Clip B"
        );
    }

    #[test]
    fn fcp7xml_preserves_44100_rate_generator_clip_fps_kfs_zero_tr_and_localhost_url() {
        // 1. Reader: 44100Hz sample rate preserved & generatoritem filter keyframes decoded in clip_fps
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xmeml version="4">
  <sequence id="seq-1">
    <name>Fcp7Fixes</name>
    <duration>100</duration>
    <rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
    <media>
      <video>
        <format><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></format>
        <track>
          <generatoritem id="g1">
            <name>Title50p</name>
            <duration>200</duration>
            <rate><timebase>50</timebase><ntsc>FALSE</ntsc></rate>
            <start>0</start>
            <end>200</end>
            <in>50</in>
            <out>250</out>
            <effect><name>Text</name><effectid>Text</effectid><effectcategory>Text</effectcategory></effect>
            <filter>
              <enabled>TRUE</enabled>
              <effect>
                <name>Opacity</name>
                <effectid>opacity</effectid>
                <parameter>
                  <parameterid>opacity</parameterid>
                  <value>100</value>
                  <keyframe><when>50</when><value>0</value></keyframe>
                  <keyframe><when>100</when><value>100</value></keyframe>
                </parameter>
              </effect>
            </filter>
          </generatoritem>
        </track>
      </video>
      <audio>
        <track>
          <clipitem id="a1">
            <name>Music.wav</name>
            <duration>100</duration>
            <rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
            <start>0</start><end>100</end><in>0</in><out>100</out>
            <file id="f1">
              <name>Music.wav</name>
              <pathurl>file://localhost/Volumes/Audio/Music.wav</pathurl>
              <media>
                <audio>
                  <samplecharacteristics><samplerate>44100</samplerate></samplecharacteristics>
                  <channelcount>2</channelcount>
                </audio>
              </media>
            </file>
          </clipitem>
        </track>
      </audio>
    </media>
  </sequence>
</xmeml>"#;
        let parsed = parse_fcp7_xml_str(xml, "Test").expect("parse fcp7");
        assert_eq!(parsed.media_assets[0].audio_sample_rate, 44_100);
        let gen_clip = &parsed.sequences[0].video_tracks[0].clips[0];
        assert_eq!(gen_clip.opacity_keyframes.len(), 2);
        // when=50 @ 50fps with raw_in=50 => t=0.0s; when=100 @ 50fps => t=1.0s (NOT 2.0s!)
        assert!((gen_clip.opacity_keyframes[0].time_sec - 0.0).abs() < 1e-4);
        assert!((gen_clip.opacity_keyframes[1].time_sec - 1.0).abs() < 1e-4);

        // 2. Writer: zero-duration transition filtered & file://localhost URL not double-prefixed
        let mut proj = Project {
            name: "ZeroTrAndLocalhost".into(),
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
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
                    clips: vec![
                        Clip {
                            id: "c1".into(),
                            name: "A".into(),
                            media_path: "file://localhost/Volumes/SSD/A.mov".into(),
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            ..Default::default()
                        },
                        Clip {
                            id: "c2".into(),
                            name: "B".into(),
                            media_path: "file://localhost/Volumes/SSD/B.mov".into(),
                            start_frame: 50,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            ..Default::default()
                        },
                    ],
                    transitions: vec![Transition {
                        name: "Zero".into(),
                        effect_id: "Cross Dissolve".into(),
                        start_frame: 50,
                        end_frame: 50,
                        alignment: "center".into(),
                        parameters: BTreeMap::new(),
                    }],
                    markers: Vec::new(),
                }],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!(
            "nle_fcp7_zero_tr_localhost_{}.xml",
            std::process::id()
        ));
        write_fcp7_xml_file(&proj, &out, &ConversionOptions::default()).expect("write fcp7");
        let written = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        assert!(
            !written.contains("localhostlocalhost"),
            "file://localhost URL must not be double-prefixed: {written}"
        );
        assert!(
            !written.contains("<start>-1</start>"),
            "zero-duration transition must not emit orphaned -1 clip start: {written}"
        );
        let _ = &mut proj;
    }
}
