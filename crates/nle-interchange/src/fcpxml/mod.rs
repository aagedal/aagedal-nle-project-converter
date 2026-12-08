pub mod audio;
pub mod color;
pub mod reader;
pub mod time;
pub mod writer;

pub use reader::{FcpXmlReader, parse_fcpxml_str, read_fcpxml_file};
pub use writer::{FcpXmlWriter, write_fcpxml_file};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;

    #[test]
    fn parses_real_world_fcpxml_115_features() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.15">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="100/2500s" width="1920" height="1080" colorSpace="9-16-9 (Rec. 2020 PQ)"/>
    <format id="r2" name="FFVideoFormat3840x2160p50" frameDuration="1000/50000s" width="3840" height="2160" colorSpace="1-1-1 (Rec. 709)"/>
    <format id="r5" frameDuration="10/600s" width="2160" height="3840" colorSpace="9-18-9 (Rec. 2020 HLG)"/>
    <format id="r7" name="FFVideoFormat1080p25" frameDuration="512/12800s" width="1920" height="1080" colorSpace="1-1-1 (Rec. 709)"/>
    <format id="r10" name="FFVideoFormat3840x2160p50" frameDuration="256/12800s" width="3840" height="2160" colorSpace="9-16-9 (Rec. 2020 PQ)"/>
    <asset id="r3" name="C2PA_Clip" uid="AAA" start="0s" duration="240000/50000s" hasVideo="1" format="r2" hasAudio="1" videoSources="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Original%20Media/C2PA_Clip.mp4"/>
    </asset>
    <asset id="r4" name="IMG_0151" uid="BBB" start="0s" duration="1390/600s" hasVideo="1" format="r5" hasAudio="1" videoSources="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Original%20Media/IMG_0151.mov"/>
    </asset>
    <asset id="r6" name="TimeCode_HEVC" uid="CCC" start="3600s" duration="660480/12800s" hasVideo="1" format="r7" hasAudio="1" videoSources="1" audioSources="2" audioChannels="1" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Original%20Media/TimeCode_HEVC.mov"/>
    </asset>
    <asset id="r9" name="ShortPlantHDR" uid="DDD" start="0s" duration="267250/12800s" hasVideo="1" format="r10" hasAudio="1" videoSources="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Original%20Media/ShortPlantHDR.mp4"/>
    </asset>
    <effect id="r8" name="Basic Title" uid=".../Titles.localized/Basic Title.moti"/>
    <effect id="r11" name="Redact Anonymizer" uid="~/Effects.localized/Aagedal/Redact Anonymizer/Redact Anonymizer.moef"/>
  </resources>
  <library colorProcessing="wide-hdr">
    <event name="2026-11-27" uid="EV-1">
      <project name="TestProject" uid="PR-1">
        <sequence format="r1" duration="38080000/1600000s" tcStart="0s" tcFormat="NDF" audioLayout="stereo" audioRate="48k">
          <spine>
            <clip offset="0s" name="C2PA_Clip" duration="160000/50000s" format="r2" tcFormat="NDF">
              <video ref="r3" offset="0s" duration="240000/50000s">
                <adjust-stabilization type="automatic"/>
                <audio ref="r3" lane="-1" offset="0s" duration="3456000/720000s" srcCh="1, 2"/>
              </video>
            </clip>
            <asset-clip ref="r4" offset="160000/50000s" name="IMG_0151" duration="5700/2500s" format="r5" tcFormat="NDF" audioRole="dialogue">
              <adjust-transform rotation="-13.6905" scale="1.22 1.22"/>
            </asset-clip>
            <asset-clip ref="r6" offset="8768000/1600000s" name="TimeCode_HEVC" start="1158003200/320000s" duration="3507200/320000s" format="r7" tcFormat="NDF" audioRole="dialogue">
              <title ref="r8" lane="2" offset="9049200/2500s" name="Very Basic Title - Basic Title" start="3600s" duration="25100/2500s">
                <text><text-style ref="ts1">Very Basic Title</text-style></text>
              </title>
              <asset-clip ref="r9" lane="1" offset="9065700/2500s" name="ShortPlantHDR" start="7200/2500s" duration="27000/2500s" format="r10" tcFormat="NDF" audioRole="dialogue">
                <adjust-blend mode="14 (Overlay)"/>
              </asset-clip>
              <filter-video-mask>
                <mask-shape name="Shape Mask 1" blendMode="add"/>
                <filter-video ref="r11" name="Redact Anonymizer"/>
              </filter-video-mask>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;

        let proj = parse_fcpxml_str(xml, "TestProject").expect("parse FCPXML 1.15");
        assert_eq!(proj.source_format, NleFormat::FinalCutPro);
        assert_eq!(
            proj.color_config.working_space.as_deref(),
            Some("9-16-9 (Rec. 2020 PQ)")
        );
        assert_eq!(proj.bins.len(), 1);
        assert_eq!(proj.bins[0].name, "2026-11-27");
        assert_eq!(proj.media_assets.len(), 4);
        assert_eq!(proj.sequences.len(), 1);

        let seq = &proj.sequences[0];
        assert_eq!(seq.width, 1920);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.frame_rate, Rational::FPS_25);
        assert_eq!(seq.computed_duration_frames(), 595);
        assert_eq!(seq.video_tracks.len(), 3);
        assert_eq!(seq.video_tracks[0].clips.len(), 3);
        assert_eq!(seq.video_tracks[1].clips.len(), 1);
        assert_eq!(seq.video_tracks[2].clips.len(), 1);

        // Clip 1: trimmed by parent <clip duration="3.2s"> = 80 frames (not inner <video> 120 frames!)
        let c0 = &seq.video_tracks[0].clips[0];
        assert_eq!(c0.start_frame, 0);
        assert_eq!(c0.end_frame, 80);
        assert!(
            c0.effects
                .iter()
                .any(|e| e.match_name == "fcp.stabilization")
        );

        // Clip 2: vertical 4K (2160x3840) 60fps clip in 1080p sequence with FCP Spatial Conform=Fit
        // (fit = 1080/3840 = 0.28125) and adjust-transform scale=1.22 -> 34.3125% pixel-native scale
        // and rotation=+13.6905 deg CW
        let c1 = &seq.video_tracks[0].clips[1];
        assert_eq!(c1.start_frame, 80);
        assert_eq!(c1.end_frame, 137);
        let expected_native_scale = 122.0 * (1080.0 / 3840.0);
        assert!(
            (c1.motion.scale - expected_native_scale).abs() < 1e-3,
            "expected pixel-native scale {expected_native_scale}, got {}",
            c1.motion.scale
        );
        assert!((c1.motion.rotation - 13.6905).abs() < 1e-3);

        // Clip 3: TimeCode_HEVC with asset start=3600s, clip start=3618.76s -> source_in=469 frames
        let c2 = &seq.video_tracks[0].clips[2];
        assert_eq!(c2.start_frame, 137);
        assert_eq!(c2.end_frame, 411);
        assert_eq!(c2.source_in_frame, 469);
        assert!(
            c2.effects
                .iter()
                .any(|e| e.display_name == "Redact Anonymizer")
        );

        // V2 connected clip ShortPlantHDR at frame 325..595 with Overlay blend mode
        let v2 = &seq.video_tracks[1].clips[0];
        assert_eq!(v2.name, "ShortPlantHDR");
        assert_eq!(v2.start_frame, 325);
        assert_eq!(v2.end_frame, 595);
        assert_eq!(v2.source_in_frame, 144); // 2.88s @ 50fps
        assert_eq!(v2.blend_mode, BlendMode::Overlay);

        // Connected Basic Title on lane 2 captured as native ClipSourceKind::Title on V3 at frame 160..411
        let v3 = &seq.video_tracks[2].clips[0];
        assert_eq!(v3.source_kind, ClipSourceKind::Title);
        assert_eq!(v3.start_frame, 160);
        assert_eq!(v3.end_frame, 411);
        assert_eq!(
            v3.title_data.as_ref().map(|t| t.text.as_str()),
            Some("Very Basic Title")
        );
    }

    #[test]
    fn roundtrips_multitrack_transitions_retiming_compound_multicam_and_markers() {
        let dir = std::env::temp_dir().join("aagedal_fcpxml_roundtrip");
        let _ = std::fs::create_dir_all(&dir);
        let bundle_dir = dir.join("EditRoundtrip.fcpxmld");
        let _ = std::fs::create_dir_all(&bundle_dir);
        let xml_path = bundle_dir.join("Info.fcpxml");

        let mut asset1_meta = BTreeMap::new();
        asset1_meta.insert("Tape Name".to_string(), "REEL_A".to_string());
        asset1_meta.insert("Scene".to_string(), "12B".to_string());
        let mut custom_meta = BTreeMap::new();
        custom_meta.insert("Secret.MAM.Id".to_string(), "must-not-leak".to_string());

        let project = Project {
            name: "EditRoundtrip".into(),
            source_format: NleFormat::DaVinciResolve,
            source_path: None,
            color_config: ColorConfig::default(),
            scale_to_frame_size: true,
            bins: vec![],
            media_assets: vec![
                MediaAsset {
                    id: "m-cam-a".into(),
                    name: "CamA.mov".into(),
                    path: "/Volumes/Edit/Cam A/Søndag_01.mov".into(),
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
                    custom_metadata: custom_meta,
                },
                MediaAsset {
                    id: "m-cam-b".into(),
                    name: "CamB.mov".into(),
                    path: "/Volumes/Edit/CamB.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 500,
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
                MediaAsset {
                    id: "m-music".into(),
                    name: "Score.wav".into(),
                    path: "/Volumes/Edit/Score.wav".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Audio,
                    width: 0,
                    height: 0,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 500,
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
            sequences: vec![
                Sequence {
                    id: "seq-mc".into(),
                    name: "Interview_MC".into(),
                    kind: SequenceKind::MulticamClip,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 200,
                    start_tc_frame: 0,
                    mark_in: None,
                    mark_out: None,
                    video_tracks: vec![
                        Track {
                            index: 1,
                            kind: TrackKind::Video,
                            name: "Camera A".into(),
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
                            clips: vec![make_clip(
                                "mc-a",
                                "CamA.mov",
                                "m-cam-a",
                                "/Volumes/Edit/Cam A/Søndag_01.mov",
                                0,
                                200,
                                0,
                                200,
                            )],
                            transitions: vec![],
                            markers: vec![],
                        },
                        Track {
                            index: 2,
                            kind: TrackKind::Video,
                            name: "Camera B".into(),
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
                            clips: vec![make_clip(
                                "mc-b",
                                "CamB.mov",
                                "m-cam-b",
                                "/Volumes/Edit/CamB.mov",
                                0,
                                200,
                                0,
                                200,
                            )],
                            transitions: vec![],
                            markers: vec![],
                        },
                    ],
                    audio_tracks: vec![],
                    subtitle_tracks: Vec::new(),
                    audio_buses: vec![],
                    markers: vec![],
                    metadata: BTreeMap::new(),
                },
                Sequence {
                    id: "seq-main".into(),
                    name: "Main_Timeline".into(),
                    kind: SequenceKind::Timeline,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 300,
                    start_tc_frame: 90_000,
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
                            clips: vec![
                                {
                                    let mut c = make_clip(
                                        "c1",
                                        "CamA.mov",
                                        "m-cam-a",
                                        "/Volumes/Edit/Cam A/Søndag_01.mov",
                                        0,
                                        100,
                                        25,
                                        125,
                                    );
                                    c.link_group_id = Some("lg1".into());
                                    c.motion.scale = 115.0;
                                    c.motion.position_x = 0.1;
                                    c.motion.position_y = -0.05;
                                    c.motion.rotation = 12.5;
                                    c.motion.crop_left = 10.0;
                                    c.opacity = 85.0;
                                    c
                                },
                                {
                                    let mut c = make_clip(
                                        "c2",
                                        "CamB_Rev",
                                        "m-cam-b",
                                        "/Volumes/Edit/CamB.mov",
                                        100,
                                        200,
                                        50,
                                        150,
                                    );
                                    c.reversed = true;
                                    c.speed_percent = 100.0;
                                    c
                                },
                                {
                                    let mut c = make_clip(
                                        "c3",
                                        "Interview_MC",
                                        "seq-mc",
                                        "",
                                        200,
                                        300,
                                        0,
                                        100,
                                    );
                                    c.source_kind = ClipSourceKind::MulticamClip;
                                    c.active_angle = Some("Camera B".into());
                                    c
                                },
                            ],
                            transitions: vec![Transition {
                                name: "Cross Dissolve".into(),
                                effect_id: "Cross Dissolve".into(),
                                start_frame: 88,
                                end_frame: 112,
                                alignment: "center".into(),
                                ..Default::default()
                            }],
                            markers: vec![],
                        },
                        Track {
                            index: 2,
                            kind: TrackKind::Video,
                            name: "V2".into(),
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
                            clips: vec![make_clip(
                                "c-overlay",
                                "CamB.mov",
                                "m-cam-b",
                                "/Volumes/Edit/CamB.mov",
                                25,
                                75,
                                10,
                                60,
                            )],
                            transitions: vec![],
                            markers: vec![],
                        },
                    ],
                    audio_tracks: vec![
                        Track {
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
                            clips: vec![{
                                let mut a = make_clip(
                                    "a1",
                                    "CamA.mov",
                                    "m-cam-a",
                                    "/Volumes/Edit/Cam A/Søndag_01.mov",
                                    0,
                                    100,
                                    25,
                                    125,
                                );
                                a.link_group_id = Some("lg1".into());
                                a.audio_channel = 1;
                                a
                            }],
                            transitions: vec![],
                            markers: vec![],
                        },
                        Track {
                            index: 2,
                            kind: TrackKind::Audio,
                            name: "A2".into(),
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
                            clips: vec![{
                                let mut a = make_clip(
                                    "a-music",
                                    "Score.wav",
                                    "m-music",
                                    "/Volumes/Edit/Score.wav",
                                    0,
                                    250,
                                    0,
                                    250,
                                );
                                a.media_kind = MediaKind::Audio;
                                a.audio_channel = 1;
                                a
                            }],
                            transitions: vec![],
                            markers: vec![],
                        },
                    ],
                    subtitle_tracks: Vec::new(),
                    audio_buses: vec![],
                    markers: vec![Marker {
                        frame: 50,
                        duration_frames: 1,
                        name: "Check Grade".into(),
                        comment: "Verify skin tones".into(),
                        color: "Red".into(),
                        scope: MarkerScope::Sequence,
                        ..Default::default()
                    }],
                    metadata: BTreeMap::new(),
                },
            ],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let opts = ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        };
        let rep = write_fcpxml_file(&project, &xml_path, &opts).expect("write fcpxml");
        assert_eq!(rep.sequences_converted, 1);
        assert_eq!(rep.video_clips_converted, 4);
        assert_eq!(rep.audio_clips_converted, 2);
        assert_eq!(rep.markers_written, 1);

        // Verify custom metadata did NOT leak
        let raw_xml = std::fs::read_to_string(&xml_path).unwrap();
        assert!(!raw_xml.contains("Secret.MAM.Id"));
        assert!(!raw_xml.contains("must-not-leak"));

        // Read back via the .fcpxmld bundle directory path!
        let reread = read_fcpxml_file(&bundle_dir).expect("read .fcpxmld bundle");
        assert_eq!(reread.source_format, NleFormat::FinalCutPro);

        let main = reread
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::Timeline)
            .expect("main timeline");
        assert_eq!(main.start_tc_frame, 90_000);
        assert_eq!(main.video_tracks.len(), 2);
        assert_eq!(main.video_tracks[0].clips.len(), 3);
        assert_eq!(main.video_tracks[1].clips.len(), 1);
        assert_eq!(main.video_tracks[0].transitions.len(), 1);
        assert_eq!(main.video_tracks[0].transitions[0].start_frame, 88);
        assert_eq!(main.video_tracks[0].transitions[0].end_frame, 112);

        // Verify V1 clip 1 transform, crop, opacity, source_in, and Unicode path
        let v0 = &main.video_tracks[0].clips[0];
        assert_eq!(v0.media_path, "/Volumes/Edit/Cam A/Søndag_01.mov");
        assert_eq!(v0.source_in_frame, 25);
        assert!((v0.motion.scale - 115.0).abs() < 1e-2);
        assert!((v0.motion.position_x - 0.1).abs() < 1e-3);
        assert!((v0.motion.position_y - (-0.05)).abs() < 1e-3);
        assert!((v0.motion.rotation - 12.5).abs() < 1e-2);
        assert!((v0.motion.crop_left - 10.0).abs() < 1e-2);
        assert!((v0.opacity - 85.0).abs() < 1e-2);

        // Verify V1 clip 2 reversed retiming
        let v1 = &main.video_tracks[0].clips[1];
        assert!(v1.reversed);
        assert!((v1.speed_percent - 100.0).abs() < 0.5);

        // Verify V1 clip 3 multicam clip + active angle
        let v2 = &main.video_tracks[0].clips[2];
        assert_eq!(v2.source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(v2.active_angle.as_deref(), Some("Camera B"));

        // Verify V2 connected clip timing
        let ov = &main.video_tracks[1].clips[0];
        assert_eq!(ov.start_frame, 25);
        assert_eq!(ov.end_frame, 75);

        // Verify audio tracks include linked CamA + connected Score.wav
        let all_audio: Vec<&Clip> = main
            .audio_tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .collect();
        assert!(all_audio.iter().any(|c| c.name == "CamA.mov"));
        assert!(
            all_audio
                .iter()
                .any(|c| c.name == "Score.wav" && c.end_frame == 250)
        );

        // Verify marker survived with exact frame & color
        assert_eq!(main.markers.len(), 1);
        assert_eq!(main.markers[0].frame, 50);
        assert_eq!(main.markers[0].name, "Check Grade");
        assert_eq!(main.markers[0].color, "Red");

        // Verify standard metadata survived
        assert!(reread.media_assets.iter().any(|a| {
            a.metadata.get("Tape Name").map(String::as_str) == Some("REEL_A")
                && a.metadata.get("Scene").map(String::as_str) == Some("12B")
        }));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fcpxml_writer_enforces_dtd_filter_order_nested_sequences_and_format_names() {
        let dir = std::env::temp_dir().join("aagedal_fcpxml_dtd_nested_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xml_path = dir.join("dtd_check.fcpxml");

        let mut c1 = make_clip(
            "c1",
            "VertClip.mov",
            "m-vert",
            "/Volumes/Media/VertClip.mov",
            0,
            100,
            0,
            100,
        );
        c1.source_width = 1080;
        c1.source_height = 1920;
        c1.effects.push(EffectInstance {
            id: "fx1".into(),
            match_name: "FxPlug:11111111-2222-3333-4444-555555555555".into(),
            display_name: "Gaussian Blur".into(),
            category: EffectCategory::Blur,
            media_kind: TrackKind::Video,
            enabled: true,
            is_intrinsic: false,
            is_animated: false,
            parameters: vec![],
            masks: vec![],
        });
        c1.markers.push(Marker {
            frame: 10,
            duration_frames: 1,
            name: "ClipMark".into(),
            comment: "".into(),
            color: "Blue".into(),
            scope: MarkerScope::Clip,
            ..Default::default()
        });

        let mut nested_ref = make_clip("c-nested", "Sub_B_Roll", "seq-sub", "", 100, 150, 0, 50);
        nested_ref.source_kind = ClipSourceKind::NestedSequence;

        let project = Project {
            name: "DtdTest".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![
                MediaAsset {
                    id: "m-vert".into(),
                    name: "VertClip.mov".into(),
                    path: "/Volumes/Media/VertClip.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 1080,
                    height: 1920,
                    frame_rate: Rational::FPS_23_976,
                    duration_frames: 200,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 1,
                    audio_sample_rate: 44_100,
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
                MediaAsset {
                    id: "m-uhd".into(),
                    name: "UhdClip.mov".into(),
                    path: "/Volumes/Media/UhdClip.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 100,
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
            sequences: vec![
                Sequence {
                    id: "seq-sub".into(),
                    name: "Sub_B_Roll".into(),
                    kind: SequenceKind::Timeline,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 50,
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
                        clips: vec![make_clip(
                            "sub-1",
                            "UhdClip.mov",
                            "m-uhd",
                            "/Volumes/Media/UhdClip.mov",
                            0,
                            50,
                            0,
                            50,
                        )],
                        transitions: vec![],
                        markers: vec![],
                    }],
                    audio_tracks: vec![],
                    subtitle_tracks: Vec::new(),
                    audio_buses: vec![],
                    markers: vec![],
                    metadata: BTreeMap::new(),
                },
                Sequence {
                    id: "seq-main".into(),
                    name: "Main_Edit".into(),
                    kind: SequenceKind::Timeline,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 150,
                    start_tc_frame: 0,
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
                            clips: vec![c1, nested_ref],
                            transitions: vec![],
                            markers: vec![],
                        },
                        Track {
                            index: 2,
                            kind: TrackKind::Video,
                            name: "V2".into(),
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
                            clips: vec![make_clip(
                                "v2-1",
                                "UhdClip.mov",
                                "m-uhd",
                                "/Volumes/Media/UhdClip.mov",
                                20,
                                60,
                                0,
                                40,
                            )],
                            transitions: vec![],
                            markers: vec![],
                        },
                    ],
                    audio_tracks: vec![],
                    subtitle_tracks: Vec::new(),
                    audio_buses: vec![],
                    markers: vec![],
                    metadata: BTreeMap::new(),
                },
            ],
            ..Default::default()
        };

        let opts = ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        };
        write_fcpxml_file(&project, &xml_path, &opts).expect("write fcpxml");
        let raw = std::fs::read_to_string(&xml_path).unwrap();

        // 1. Format names: UHD uses FFVideoFormat3840x2160p25; vertical 1080x1920 omits invalid preset name
        assert!(raw.contains("name=\"FFVideoFormat3840x2160p25\""));
        assert!(!raw.contains("FFVideoFormat1920p"));
        assert!(raw.contains("width=\"1080\" height=\"1920\""));

        // 2. Mono & 44.1 kHz audio properties preserved on <asset>
        assert!(raw.contains("audioChannels=\"1\" audioRate=\"44100\""));

        // 3. Nested sequence emitted as <media> resource and referenced by <ref-clip>
        assert!(raw.contains("<media id="));
        assert!(raw.contains("name=\"Sub_B_Roll\""));
        assert!(raw.contains("<ref-clip "));

        // 4. DTD ordering inside <asset-clip>: connected clip -> <marker> -> <filter-video>
        let conn_pos = raw.find("lane=\"1\"").expect("connected V2 clip");
        let marker_pos = raw.find("<marker ").expect("clip marker");
        let filter_pos = raw.find("<filter-video ").expect("filter-video");
        assert!(
            conn_pos < marker_pos && marker_pos < filter_pos,
            "expected connected clip < marker < filter-video per FCPXML 1.11 DTD, got positions {conn_pos}, {marker_pos}, {filter_pos}"
        );

        // 5. Round-trip read preserves nested <ref-clip> and filter
        let reread = read_fcpxml_file(&xml_path).expect("reread fcpxml");
        let main = reread
            .sequences
            .iter()
            .find(|s| s.name == "Main_Edit")
            .expect("Main_Edit");
        assert_eq!(main.video_tracks[0].clips.len(), 2);
        assert_eq!(
            main.video_tracks[0].clips[1].source_kind,
            ClipSourceKind::CompoundClip
        );
        assert!(
            main.video_tracks[0].clips[0]
                .effects
                .iter()
                .any(|e| e.display_name == "Gaussian Blur")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrips_attached_multichannel_audio_components_jl_cuts_keyframes_and_fades() {
        let dir = std::env::temp_dir().join(format!("nle_fcpxml_acs_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let out_path = dir.join("multich.fcpxml");

        let fps = Rational::FPS_25;
        let media_path = "/media/interview_4mono.mxf";
        let mut v1 = make_clip("v1", "interview_4mono", "m1", media_path, 0, 250, 50, 300);
        v1.link_group_id = Some("link-1".into());

        // Ch 1: starts late (frame 50 -> 275, L-cut extending past video end 250) + volume keyframes
        let mut a1 = make_clip("a1", "interview_4mono", "m1", media_path, 50, 275, 100, 325);
        a1.audio_channel = 1;
        a1.link_group_id = Some("link-1".into());
        a1.volume_db = 0.0;
        a1.volume_keyframes = vec![
            nle_core::ScalarKeyframe {
                time_sec: 1.0,
                value: 0.0,
                interpolation: Default::default(),
            },
            nle_core::ScalarKeyframe {
                time_sec: 3.0,
                value: -6.0,
                interpolation: Default::default(),
            },
            nle_core::ScalarKeyframe {
                time_sec: 5.0,
                value: 0.0,
                interpolation: Default::default(),
            },
        ];

        // Ch 2: starts at frame 25, ends early at 200 + fade in/out
        let mut a2 = make_clip("a2", "interview_4mono", "m1", media_path, 25, 200, 75, 250);
        a2.audio_channel = 2;
        a2.link_group_id = Some("link-1".into());
        a2.fade_in_frames = 25;
        a2.fade_out_frames = 15;

        // Ch 3: disabled
        let mut a3 = make_clip("a3", "interview_4mono", "m1", media_path, 0, 250, 50, 300);
        a3.audio_channel = 3;
        a3.link_group_id = Some("link-1".into());
        a3.enabled = false;

        // Ch 4: full L-cut envelope (0..275) + static boost + fade out
        let mut a4 = make_clip("a4", "interview_4mono", "m1", media_path, 0, 275, 50, 325);
        a4.audio_channel = 4;
        a4.link_group_id = Some("link-1".into());
        a4.volume_db = 3.0;
        a4.fade_out_frames = 10;

        let make_atrack = |index: usize, name: &str, clip: Clip| Track {
            index,
            kind: TrackKind::Audio,
            name: name.into(),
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
            clips: vec![clip],
            transitions: vec![],
            markers: vec![],
        };

        let project = Project {
            name: "MultiMonoTest".into(),
            source_format: NleFormat::FinalCutPro,
            source_path: None,
            color_config: ColorConfig::default(),
            scale_to_frame_size: true,
            bins: vec![],
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "interview_4mono.mxf".into(),
                path: media_path.into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 500,
                source_tc_frame: 1000,
                source_tc_string: "00:00:40:00".into(),
                audio_channels: 4,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: nle_core::AlphaMode::Default,
                data_levels: nle_core::DataLevels::Auto,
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
                id: "seq1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 275,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 0,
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
                    clips: vec![v1],
                    transitions: vec![],
                    markers: vec![],
                }],
                audio_tracks: vec![
                    make_atrack(0, "A1", a1),
                    make_atrack(1, "A2", a2),
                    make_atrack(2, "A3", a3),
                    make_atrack(3, "A4", a4),
                ],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            }],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let opts = ConversionOptions::default();
        let report = FcpXmlWriter
            .write_file(&project, &out_path, &opts)
            .expect("write fcpxml");
        assert_eq!(report.video_clips_converted, 1);
        assert_eq!(report.audio_clips_converted, 4);

        let xml = std::fs::read_to_string(&out_path).unwrap();
        // No detached <audio ... lane="-1"> elements — all 4 channels stay attached inside <asset-clip>
        assert!(!xml.contains("<audio "), "audio should stay attached: {xml}");
        assert!(xml.contains("audioSources=\"4\" audioChannels=\"1\""));
        assert!(xml.contains("audioStart=\"42s\" audioDuration=\"11s\""));
        assert!(xml.contains("srcCh=\"1\" role=\"dialogue.dialogue-1\" start=\"44s\" duration=\"9s\""));
        assert!(xml.contains("srcCh=\"2\" role=\"dialogue.dialogue-2\" start=\"43s\" duration=\"7s\""));
        assert!(xml.contains("srcCh=\"3\" role=\"dialogue.dialogue-3\" active=\"0\""));
        assert!(xml.contains("srcCh=\"4\" role=\"dialogue.dialogue-4\""));

        // Re-read and verify all 4 audio components round-trip accurately
        let reread = FcpXmlReader.read_file(&out_path).expect("read fcpxml");
        let seq = &reread.sequences[0];
        assert_eq!(seq.video_tracks[0].clips.len(), 1);
        let all_audio: Vec<&Clip> = seq.audio_tracks.iter().flat_map(|t| &t.clips).collect();
        assert_eq!(all_audio.len(), 4);

        let ch1 = all_audio.iter().find(|c| c.audio_channel == 1).unwrap();
        assert!(ch1.enabled);
        assert_eq!((ch1.start_frame, ch1.end_frame), (50, 275));
        assert_eq!(ch1.volume_keyframes.len(), 3);
        assert!((ch1.volume_keyframes[1].time_sec - 3.0).abs() < 0.05);
        assert!((ch1.volume_keyframes[1].value - (-6.0)).abs() < 0.05);

        let ch2 = all_audio.iter().find(|c| c.audio_channel == 2).unwrap();
        assert!(ch2.enabled);
        assert_eq!((ch2.start_frame, ch2.end_frame), (25, 200));
        assert_eq!(ch2.fade_in_frames, 25);
        assert_eq!(ch2.fade_out_frames, 15);

        let ch3 = all_audio.iter().find(|c| c.audio_channel == 3).unwrap();
        assert!(!ch3.enabled);

        let ch4 = all_audio.iter().find(|c| c.audio_channel == 4).unwrap();
        assert!(ch4.enabled);
        assert_eq!((ch4.start_frame, ch4.end_frame), (0, 275));
        assert!((ch4.volume_db - 3.0).abs() < 0.05);
        assert_eq!(ch4.fade_out_frames, 10);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[allow(clippy::too_many_arguments)]
    fn make_clip(
        id: &str,
        name: &str,
        media_id: &str,
        path: &str,
        start: i64,
        end: i64,
        src_in: i64,
        src_out: i64,
    ) -> Clip {
        Clip {
            id: id.into(),
            name: name.into(),
            media_id: media_id.into(),
            media_path: path.into(),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::Media,
            active_angle: None,
            start_frame: start,
            end_frame: end,
            source_in_frame: src_in,
            source_out_frame: src_out,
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
            label_name: None,
            label_preset_index: None,
            motion: MotionTransform::default(),
            opacity: 100.0,
            blend_mode: BlendMode::Normal,
            lumetri_effects: vec![],
            effects: vec![],
            markers: vec![],
            ..Default::default()
        }
    }

    #[test]
    fn parses_fcpxml_18_inline_asset_src_jl_cut_and_bold_title() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.8">
    <resources>
        <format height="1080" width="1920" name="FFVideoFormat1080p50" frameDuration="1/50s" id="r0"/>
        <format height="1080" width="1440" name="FFVideoFormat1440x1080p50" frameDuration="1/50s" id="r1"/>
        <effect name="Basic Title" uid=".../Basic Title.moti" id="r4"/>
        <asset duration="1994/25s" audioChannels="1" start="1002189/25s" audioSources="1" hasVideo="1" name="interview.mxf" format="r1" hasAudio="1" id="r2" src="file:///Media/interview.mxf"/>
    </resources>
    <library>
        <event name="Timeline 1 (Resolve)">
            <project name="Timeline 1 (Resolve)">
                <sequence duration="4010/50s" format="r0" tcFormat="NDF" tcStart="3600/1s">
                    <spine>
                        <asset-clip duration="1944/25s" enabled="1" start="1002189/25s" audioDuration="1947/25s" offset="3600/1s" name="interview.mxf" format="r1" audioStart="1002236/25s" tcFormat="NDF" ref="r2">
                            <title duration="384/25s" enabled="1" start="3600/1s" lane="2" offset="1002189/25s" name="Rich" ref="r4">
                                <text roll-up-height="0">
                                    <text-style ref="ts0">Basic Title Text</text-style>
                                </text>
                                <text-style-def id="ts0">
                                    <text-style bold="1" alignment="center" font="Open Sans" fontSize="96" fontColor="1 1 1 1" italic="0"/>
                                </text-style-def>
                            </title>
                        </asset-clip>
                        <gap duration="11/25s" start="3600/1s" name="Gap" offset="91944/25s"/>
                    </spine>
                </sequence>
            </project>
        </event>
    </library>
</fcpxml>"#;

        let proj = parse_fcpxml_str(xml, "Timeline 1").expect("parse FCPXML 1.8");
        assert_eq!(proj.media_assets.len(), 1);
        assert_eq!(proj.media_assets[0].path, "/Media/interview.mxf");
        assert_eq!(proj.media_assets[0].width, 1440);
        assert_eq!(proj.media_assets[0].height, 1080);

        let seq = &proj.sequences[0];
        assert_eq!(seq.width, 1920);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.frame_rate, Rational::FPS_50);
        assert_eq!(seq.start_tc_frame, 180_000);
        assert_eq!(seq.duration_frames, 4010);

        let v1 = &seq.video_tracks[0].clips[0];
        assert_eq!(v1.start_frame, 0);
        assert_eq!(v1.end_frame, 3888);
        assert_eq!(v1.media_path, "/Media/interview.mxf");

        // Audio J/L cut: audioStart = 1002236/25s (+47@25 = +94@50), audioDuration = 1947/25s = 3894@50
        let a1 = &seq.audio_tracks[0].clips[0];
        assert_eq!(a1.start_frame, 94);
        assert_eq!(a1.end_frame, 3988);
        assert_eq!(a1.link_group_id, v1.link_group_id);

        // Attached title on lane="2" -> V3
        let title_clip = &seq.video_tracks[2].clips[0];
        assert_eq!(title_clip.source_kind, ClipSourceKind::Title);
        assert_eq!(title_clip.start_frame, 0);
        assert_eq!(title_clip.end_frame, 768);
        let td = title_clip.title_data.as_ref().expect("title_data");
        assert_eq!(td.text, "Basic Title Text");
        assert_eq!(td.style.font_family.as_deref(), Some("Open Sans"));
        assert_eq!(td.style.font_size, Some(96.0));
        assert_eq!(td.style.alignment, TextAlignment::Center);
    }

    #[test]
    fn fcpxml_writer_resolves_camera_n_angles_split_audio_and_4k_fit_scale() {
        let mc_seq = Sequence {
            id: "seq-mc".into(),
            name: "TwoCam_MC".into(),
            kind: SequenceKind::MulticamClip,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_50,
            duration_frames: 200,
            start_tc_frame: 0,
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
                        id: "v1".into(),
                        name: "Cam1.MXF".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Cam1.MXF".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 200,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 2,
                    kind: TrackKind::Video,
                    name: "V2".into(),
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
                        id: "v2".into(),
                        name: "Cam2.MP4".into(),
                        media_id: "m2".into(),
                        media_path: "/Media/Cam2.MP4".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 200,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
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
                    id: "a1".into(),
                    name: "Cam1.MXF".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/Cam1.MXF".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 200,
                    source_fps: Rational::FPS_50,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let mut cut = Clip {
            id: "cut1".into(),
            name: "TwoCam_MC".into(),
            media_id: "seq-mc".into(),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::MulticamClip,
            active_angle: Some("Camera 2".into()),
            start_frame: 0,
            end_frame: 100,
            source_in_frame: 0,
            source_out_frame: 100,
            source_fps: Rational::FPS_50,
            source_width: 3840,
            source_height: 2160,
            link_group_id: Some("lg1".into()),
            ..Default::default()
        };
        cut.motion.scale = 50.0; // Premiere 4K-fit in 1080p

        let cut_a = Clip {
            id: "cut1-a".into(),
            name: "TwoCam_MC".into(),
            media_id: "seq-mc".into(),
            media_kind: MediaKind::Audio,
            source_kind: ClipSourceKind::MulticamClip,
            active_angle: None,
            start_frame: 0,
            end_frame: 100,
            source_in_frame: 0,
            source_out_frame: 100,
            source_fps: Rational::FPS_50,
            link_group_id: Some("lg1".into()),
            ..Default::default()
        };

        let main_seq = Sequence {
            id: "seq-main".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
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
                clips: vec![cut],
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
                audio_channels: 2,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![cut_a],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let proj = Project {
            name: "FcpMcTest".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![
                MediaAsset {
                    id: "m1".into(),
                    name: "Cam1.MXF".into(),
                    path: "/Media/Cam1.MXF".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_50,
                    duration_frames: 200,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 1,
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
                MediaAsset {
                    id: "m2".into(),
                    name: "Cam2.MP4".into(),
                    path: "/Media/Cam2.MP4".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_50,
                    duration_frames: 200,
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
            sequences: vec![mc_seq, main_seq],
            ..Default::default()
        };

        let out_path = std::env::temp_dir().join("aagedal_nle_fcp_mc_camera_n_test.fcpxml");
        write_fcpxml_file(&proj, &out_path, &ConversionOptions::default()).expect("write fcpxml");
        let xml = std::fs::read_to_string(&out_path).expect("read fcpxml");
        let _ = std::fs::remove_file(&out_path);
        assert!(
            xml.contains(r#"<mc-source angleID="angle-2" srcEnable="video"/>"#),
            "expected Camera 2 -> angle-2 video source, got:\n{xml}"
        );
        assert!(
            xml.contains(r#"<mc-source angleID="angle-1" srcEnable="audio"/>"#),
            "expected split audio source on angle-1, got:\n{xml}"
        );
        assert!(
            !xml.contains(r#"scale="0.5000 0.5000""#),
            "4K-fitted-to-1080p clip must not double-shrink in FCPXML:\n{xml}"
        );
    }

    #[test]
    fn roundtrips_fcp11_color_adjustments_curves_hue_sat_and_adjustment_masks() {
        let fps = Rational::FPS_25;
        let tracked_ellipse = MaskLayer {
            name: "Face Window".into(),
            enabled: true,
            blend_mode: MaskBlendMode::Add,
            inverted: false,
            opacity: 1.0,
            feather: 0.05,
            expansion: 0.0,
            geometry: MaskGeometry::Ellipse {
                center_x: 0.35,
                center_y: 0.45,
                radius_x: 0.15,
                radius_y: 0.22,
                rotation_deg: 12.0,
            },
            keyframes: vec![
                MaskKeyframe {
                    time_sec: 0.0,
                    center_x: 0.35,
                    center_y: 0.45,
                    radius_x: 0.15,
                    radius_y: 0.22,
                    rotation_deg: 12.0,
                    feather: None,
                    homography: None,
                },
                MaskKeyframe {
                    time_sec: 2.0,
                    center_x: 0.65,
                    center_y: 0.55,
                    radius_x: 0.15,
                    radius_y: 0.22,
                    rotation_deg: 12.0,
                    feather: None,
                    homography: None,
                },
            ],
        };
        let outside_quad = MaskLayer {
            name: "Outside Vignette".into(),
            enabled: true,
            blend_mode: MaskBlendMode::Add,
            inverted: true,
            opacity: 1.0,
            feather: 0.08,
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
        };
        let rgb_curves = ColorCurves {
            luma: vec![
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.3, y: 0.22 },
                ColorCurvePoint { x: 0.7, y: 0.80 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            red: vec![
                ColorCurvePoint { x: 0.0, y: 0.04 },
                ColorCurvePoint { x: 0.5, y: 0.58 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            green: Vec::new(),
            blue: Vec::new(),
        };
        let hsl_curves = HueSatCurves {
            hue_vs_hue: vec![
                ColorCurvePoint { x: 0.2, y: 0.08 },
                ColorCurvePoint { x: 0.6, y: -0.12 },
            ],
            hue_vs_sat: vec![
                ColorCurvePoint { x: 0.15, y: 0.20 },
                ColorCurvePoint { x: 0.75, y: -0.15 },
            ],
            hue_vs_luma: Vec::new(),
            luma_vs_sat: vec![
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.5, y: 0.18 },
                ColorCurvePoint { x: 1.0, y: 0.0 },
            ],
            sat_vs_luma: Vec::new(),
            sat_vs_sat: Vec::new(),
        };

        let proj = Project {
            name: "FCP11ColorMaskTest".into(),
            source_format: NleFormat::FinalCutPro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Shot1.mov".into(),
                path: "/Media/Shot1.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 250,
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
            }],
            sequences: vec![Sequence {
                id: "seq1".into(),
                name: "ColorSeq".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 100,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![
                    Track {
                        index: 0,
                        name: "V1".into(),
                        kind: TrackKind::Video,
                        audio_channels: 0,
                        enabled: true,
                        locked: false,
                        muted: false,
                        solo: false,
                        output_bus_id: None,
                        extra_output_bus_ids: Vec::new(),
                        send_bus_ids: Vec::new(),
                        volume_db: 0.0,
                        pan: 0.0,
                        clips: vec![Clip {
                            id: "c1".into(),
                            name: "Shot1".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Shot1.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: fps,
                            source_width: 1920,
                            source_height: 1080,
                            enabled: true,
                            lumetri_effects: vec![
                                LumetriData {
                                    display_name: "Tracked Inside Grade".into(),
                                    exposure: Some(0.8),
                                    contrast: Some(20.0),
                                    saturation: Some(115.0),
                                    temperature: Some(18.0),
                                    curves: Some(rgb_curves.clone()),
                                    hue_sat_curves: Some(hsl_curves.clone()),
                                    masks: vec![tracked_ellipse.clone()],
                                    is_animated: true,
                                    ..Default::default()
                                },
                                LumetriData {
                                    display_name: "Outside Grade".into(),
                                    exposure: Some(-1.2),
                                    masks: vec![outside_quad],
                                    ..Default::default()
                                },
                            ],
                            ..Default::default()
                        }],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                    Track {
                        index: 1,
                        name: "V2".into(),
                        kind: TrackKind::Video,
                        audio_channels: 0,
                        enabled: true,
                        locked: false,
                        muted: false,
                        solo: false,
                        output_bus_id: None,
                        extra_output_bus_ids: Vec::new(),
                        send_bus_ids: Vec::new(),
                        volume_db: 0.0,
                        pan: 0.0,
                        clips: vec![Clip {
                            id: "adj1".into(),
                            name: "Adjustment Clip".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::AdjustmentLayer,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: fps,
                            source_width: 1920,
                            source_height: 1080,
                            enabled: true,
                            lumetri_effects: vec![LumetriData {
                                display_name: "Adj Grade".into(),
                                contrast: Some(14.0),
                                shadows: Some(25.0),
                                masks: vec![tracked_ellipse],
                                ..Default::default()
                            }],
                            ..Default::default()
                        }],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                ],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out_path = std::env::temp_dir().join("aagedal_nle_fcp11_color_masks_test.fcpxml");
        let report = write_fcpxml_file(&proj, &out_path, &ConversionOptions::default())
            .expect("write fcpxml");
        assert_eq!(report.grades_attached, 5);
        let xml = std::fs::read_to_string(&out_path).expect("read fcpxml");
        let _ = std::fs::remove_file(&out_path);

        // Verify FCP 11 exact <mask-shape> schema & Adjustment Clip role
        assert!(xml.contains(r#"<param name="Radius" key="160""#));
        assert!(xml.contains(r#"<param name="Curvature" key="159" value="1"/>"#));
        assert!(xml.contains(r#"<param name="Curvature" key="159" value="0"/>"#));
        assert!(xml.contains(r#"<param name="Transforms" key="200">"#));
        assert!(xml.contains(r#"<param name="Position" key="201">"#));
        assert!(xml.contains(r#"role="adjustments""#));

        // Re-read FCPXML and assert all grades, curves, Hue/Sat curves, and masks round-trip!
        let back = parse_fcpxml_str(&xml, "FCP11ColorMaskTest").expect("parse fcpxml");
        let v1_clip = &back.sequences[0].video_tracks[0].clips[0];
        // Expect 4 LumetriData entries on V1 clip:
        // 0: Color Adjustments (inside tracked ellipse)
        // 1: Color Curves (masked tracked ellipse)
        // 2: Hue/Saturation Curves (masked tracked ellipse)
        // 3: Color Adjustments (outside inverted quad)
        assert_eq!(v1_clip.lumetri_effects.len(), 4);
        assert!((v1_clip.lumetri_effects[0].exposure.unwrap() - 0.8).abs() < 0.02);
        assert!((v1_clip.lumetri_effects[0].contrast.unwrap() - 20.0).abs() < 0.1);
        assert!((v1_clip.lumetri_effects[0].saturation.unwrap() - 115.0).abs() < 0.1);
        assert_eq!(v1_clip.lumetri_effects[0].masks.len(), 1);
        assert!(!v1_clip.lumetri_effects[0].masks[0].inverted);
        assert_eq!(v1_clip.lumetri_effects[0].masks[0].keyframes.len(), 2);
        assert!((v1_clip.lumetri_effects[0].masks[0].keyframes[1].center_x - 0.65).abs() < 0.01);

        let c_back = v1_clip.lumetri_effects[1]
            .curves
            .as_ref()
            .expect("Color Curves round-trip");
        assert_eq!(c_back.luma.len(), 4);
        assert!((c_back.luma[1].y - 0.22).abs() < 1e-4);
        assert_eq!(c_back.red.len(), 3);
        assert!((c_back.red[1].y - 0.58).abs() < 1e-4);

        let h_back = v1_clip.lumetri_effects[2]
            .hue_sat_curves
            .as_ref()
            .expect("Hue/Saturation Curves round-trip");
        assert_eq!(h_back.hue_vs_hue.len(), 2);
        assert!((h_back.hue_vs_hue[1].y - (-0.12)).abs() < 1e-4);
        assert_eq!(h_back.hue_vs_sat.len(), 2);
        assert!((h_back.hue_vs_sat[0].y - 0.20).abs() < 1e-4);
        assert_eq!(h_back.luma_vs_sat.len(), 3);
        assert!((h_back.luma_vs_sat[1].y - 0.18).abs() < 1e-4);

        // Outside Color Adjustments grade preserved with inverted=true!
        assert!((v1_clip.lumetri_effects[3].exposure.unwrap() - (-1.2)).abs() < 0.02);
        assert!(v1_clip.lumetri_effects[3].masks[0].inverted);

        // Adjustment Clip carries Color Adjustments + static (non-keyframed) mask!
        let adj_clip = &back.sequences[0].video_tracks[1].clips[0];
        assert_eq!(adj_clip.source_kind, ClipSourceKind::AdjustmentLayer);
        assert_eq!(adj_clip.lumetri_effects.len(), 1);
        assert!((adj_clip.lumetri_effects[0].contrast.unwrap() - 14.0).abs() < 0.1);
        assert_eq!(adj_clip.lumetri_effects[0].masks.len(), 1);
        assert!(
            adj_clip.lumetri_effects[0].masks[0].keyframes.is_empty(),
            "Adjustment Clip masks must be emitted statically for FCP compatibility"
        );
    }

    #[test]
    fn fcpxml_spatial_conform_4k_in_8k_and_skips_unsupported_unused_ts_media() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.13">
  <resources>
    <format id="r1" name="FFVideoFormat7680x4320p25" frameDuration="1/25s" width="7680" height="4320"/>
    <format id="r2" name="FFVideoFormat3840x2160p60" frameDuration="1/60s" width="3840" height="2160"/>
    <format id="r3" frameDuration="1/60s" width="2160" height="3840"/>
    <asset id="r4" name="FaceTrack_Sample" start="0s" duration="10s" hasVideo="1" format="r2">
      <media-rep kind="original-media" src="file:///Media/FaceTrack_Sample.mov"/>
    </asset>
    <asset id="r5" name="IMG_0151" start="0s" duration="10s" hasVideo="1" format="r3">
      <media-rep kind="original-media" src="file:///Media/IMG_0151.mov"/>
    </asset>
  </resources>
  <library>
    <event name="ConformTest">
      <project name="8K_Seq">
        <sequence format="r1" duration="6s" tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip ref="r4" offset="0s" name="Fit4K" duration="2s" format="r2"/>
            <asset-clip ref="r4" offset="2s" name="None4K" duration="2s" format="r2">
              <adjust-conform type="none"/>
            </asset-clip>
            <asset-clip ref="r5" offset="4s" name="FillPortrait" duration="2s" format="r3">
              <adjust-conform type="fill"/>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;

        let mut proj = parse_fcpxml_str(xml, "ConformTest").expect("parse");
        let clips = &proj.sequences[0].video_tracks[0].clips;
        // 4K in 8K default Spatial Conform = Fit -> 200% pixel-native scale (fits full 8K frame)
        assert!((clips[0].motion.scale - 200.0).abs() < 1e-3);
        // Spatial Conform = None -> 100% pixel-native scale
        assert!((clips[1].motion.scale - 100.0).abs() < 1e-3);
        // 2160x3840 in 7680x4320 Spatial Conform = Fill -> max(7680/2160, 4320/3840) = 355.555%
        assert!((clips[2].motion.scale - (7680.0 / 2160.0 * 100.0)).abs() < 1e-2);

        // Add an unused .ts media asset (which FCP rejects on import)
        proj.media_assets.push(MediaAsset {
            id: "unused-ts".into(),
            name: "proxy.ts".into(),
            path: "/Media/proxy.ts".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1440,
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
        });

        let out_path = std::env::temp_dir().join("nle_test_fcpxml_conform_ts.fcpxml");
        let report = write_fcpxml_file(&proj, &out_path, &ConversionOptions::default())
            .expect("write fcpxml");
        let written = std::fs::read_to_string(&out_path).expect("read fcpxml");
        let _ = std::fs::remove_file(&out_path);

        assert!(
            !written.contains("proxy.ts"),
            "unused .ts asset must be omitted from FCPXML <resources>"
        );
        assert!(
            report
                .messages
                .iter()
                .any(|m| m.code == "FCP_SKIPPED_UNSUPPORTED_UNUSED_MEDIA")
        );
        // Round-trip back to FCPXML preserves 200% pixel-native (no double scaling!)
        let back = parse_fcpxml_str(&written, "ConformTest").expect("reparse");
        let back_c0 = &back.sequences[0].video_tracks[0].clips[0];
        assert!(
            (back_c0.motion.scale - 200.0).abs() < 1e-2,
            "FCP->FCP round-trip must preserve 200% native scale, got {}",
            back_c0.motion.scale
        );
    }

    #[test]
    fn roundtrips_original_and_proxy_media_reps_in_fcpxml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.15">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="100/2500s" width="1920" height="1080"/>
    <asset id="r2" name="C2PA_20251212_TRA_MOV_0224" uid="6B9273D01B8F46B2D252FB15873F641B" start="0s" duration="240000/50000s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" sig="6B9273D01B8F46B2D252FB15873F641B" src="file:///Media/Original%20Media/C2PA_20251212_TRA_MOV_0224.mp4"/>
      <media-rep kind="proxy-media" sig="33C972223DA2CA0F05649B8A0A8B3D6B" src="file:///Media/Transcoded%20Media/Proxy%20Media/C2PA_20251212_TRA_MOV_0224.mov"/>
    </asset>
  </resources>
  <library>
    <event name="2026-11-27">
      <project name="ProxyEdit">
        <sequence format="r1" duration="24000/5000s" tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip ref="r2" offset="0s" name="C2PA_20251212_TRA_MOV_0224" duration="24000/5000s" format="r1"/>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;

        let proj = parse_fcpxml_str(xml, "ProxySample").expect("parse fcpxml with proxy-media");
        assert_eq!(proj.media_assets.len(), 1);
        assert_eq!(
            proj.media_assets[0].path,
            "/Media/Original Media/C2PA_20251212_TRA_MOV_0224.mp4"
        );
        assert_eq!(
            proj.media_assets[0].proxy_path.as_deref(),
            Some("/Media/Transcoded Media/Proxy Media/C2PA_20251212_TRA_MOV_0224.mov")
        );

        let out_path = std::env::temp_dir().join("nle_test_fcpxml_proxy_roundtrip.fcpxml");
        write_fcpxml_file(&proj, &out_path, &ConversionOptions::default()).expect("write fcpxml");
        let written = std::fs::read_to_string(&out_path).expect("read written fcpxml");
        let _ = std::fs::remove_file(&out_path);

        assert!(
            written.contains(r#"<media-rep kind="original-media" src="file:///Media/Original%20Media/C2PA_20251212_TRA_MOV_0224.mp4"/>"#),
            "written FCPXML must emit original-media rep:\n{written}"
        );
        assert!(
            written.contains(r#"<media-rep kind="proxy-media" src="file:///Media/Transcoded%20Media/Proxy%20Media/C2PA_20251212_TRA_MOV_0224.mov"/>"#),
            "written FCPXML must emit proxy-media rep:\n{written}"
        );

        let back = parse_fcpxml_str(&written, "ProxyRoundtrip").expect("reparse fcpxml");
        assert_eq!(
            back.media_assets[0].path,
            "/Media/Original Media/C2PA_20251212_TRA_MOV_0224.mp4"
        );
        assert_eq!(
            back.media_assets[0].proxy_path.as_deref(),
            Some("/Media/Transcoded Media/Proxy Media/C2PA_20251212_TRA_MOV_0224.mov")
        );
    }

    #[test]
    fn parses_complex_audio_roles_conform_rate_composite_keyframes_and_transitions() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.15">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="100/2500s" width="1920" height="1080"/>
    <format id="r2" name="FFVideoFormat1080p24" frameDuration="100/2400s" width="1920" height="1080"/>
    <asset id="r3" name="HDR_MultiAudioTrack" uid="HDR-1" start="3600s" duration="240s" hasVideo="1" format="r2" hasAudio="1" videoSources="1" audioSources="4" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/HDR_MultiAudioTrack.mov"/>
    </asset>
    <asset id="r4" name="Interview_MultiMono" uid="INT-1" start="3600s" duration="60s" hasVideo="1" format="r1" hasAudio="1" videoSources="1" audioSources="4" audioChannels="1" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Interview_MultiMono.mxf"/>
    </asset>
    <effect id="r5" name="Slide" uid="FxPlug:6AAB0D54-FCD8-4EBD-A62D-D352A5ED1648"/>
    <effect id="r6" name="Push" uid=".../Transitions.localized/Movements.localized/Push.localized/Push.motr"/>
    <effect id="r7" name="Wipe" uid="FxPlug:857E2FBA-98DB-411B-A88C-CE6ABC1F65D8"/>
    <effect id="r8" name="Fade To Color" uid="FxPlug:F779C565-486D-4633-8035-0374B4DB8F5C"/>
    <effect id="r9" name="Cross Dissolve" uid="FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265"/>
    <effect id="r10" name="Audio Crossfade" uid="FFAudioTransition"/>
  </resources>
  <library>
    <event name="RolesAndTransitions">
      <project name="RolesAndTransitions">
        <sequence format="r1" duration="50s" tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip ref="r3" offset="0s" name="HDR_MultiAudioTrack" start="29049/8s" duration="36100/2500s" audioStart="2511577283/691200s" audioDuration="8653117/720000s" format="r2" audioRole="dialogue">
              <conform-rate srcFrameRate="24"/>
              <audio-channel-source srcCh="1, 2" role="dialogue.dialogue-1"/>
              <audio-channel-source srcCh="3, 4" role="dialogue.dialogue-2">
                <adjust-volume>
                  <param name="amount">
                    <keyframeAnimation>
                      <keyframe time="2513259830/720000s" value="0dB"/>
                      <keyframe time="2516844278/720000s" value="-20dB"/>
                    </keyframeAnimation>
                  </param>
                </adjust-volume>
              </audio-channel-source>
              <audio-channel-source srcCh="5, 6" role="dialogue.dialogue-3" duration="5266995/720000s"/>
              <audio-channel-source srcCh="7, 8" role="dialogue.dialogue-4" start="251325983/72000s"/>
              <spine lane="-1" offset="29049/8s" format="r1">
                <transition name="Cross Dissolve" offset="0s" duration="1s">
                  <filter-video ref="r9" name="Cross Dissolve"/>
                </transition>
                <asset-clip ref="r4" offset="0s" name="Interview_MultiMono" start="3600s" duration="20s" audioStart="3600s" audioDuration="20s" format="r1" audioRole="dialogue">
                  <adjust-volume>
                    <param name="amount">
                      <fadeIn type="easeIn" duration="2s"/>
                      <keyframeAnimation>
                        <keyframe time="3600s" value="-6dB"/>
                        <keyframe time="3610s" value="0dB"/>
                      </keyframeAnimation>
                    </param>
                  </adjust-volume>
                  <audio-channel-source srcCh="1" role="music.music-1" duration="16s">
                    <adjust-volume>
                      <param name="amount">
                        <fadeIn type="easeIn" duration="3s"/>
                        <fadeOut type="easeIn" duration="1s"/>
                        <keyframeAnimation>
                          <keyframe time="3600s" value="6dB"/>
                          <keyframe time="3608s" value="-6dB"/>
                        </keyframeAnimation>
                      </param>
                    </adjust-volume>
                  </audio-channel-source>
                  <audio-channel-source srcCh="2" role="music.music-2" start="3604s">
                    <adjust-volume>
                      <param name="amount">
                        <keyframeAnimation>
                          <keyframe time="3600s" value="0dB"/>
                          <keyframe time="3612s" value="12dB"/>
                        </keyframeAnimation>
                      </param>
                    </adjust-volume>
                  </audio-channel-source>
                  <audio-channel-source srcCh="3" role="effects.effects-1">
                    <adjust-EQ mode="bass_boost"/>
                    <adjust-voiceIsolation amount="50"/>
                  </audio-channel-source>
                  <audio-channel-source srcCh="4" role="music.music-4" start="3605s" duration="10s"/>
                </asset-clip>
                <transition name="Cross Dissolve" offset="19s" duration="1s">
                  <filter-video ref="r9" name="Cross Dissolve"/>
                </transition>
              </spine>
            </asset-clip>
            <transition name="Slide" offset="34800/2500s" duration="1s">
              <filter-video ref="r5" name="Slide"/>
              <filter-audio ref="r10" name="Audio Crossfade"/>
            </transition>
            <asset-clip ref="r4" offset="36100/2500s" name="Main_Clip_2" start="3600s" duration="10s" format="r1" audioRole="dialogue"/>
            <transition name="Push" offset="60000/2500s" duration="1s">
              <filter-video ref="r6" name="Push"/>
            </transition>
            <asset-clip ref="r4" offset="61100/2500s" name="Main_Clip_3" start="3600s" duration="10s" format="r1" audioRole="dialogue"/>
            <transition name="Fade To Color" offset="85000/2500s" duration="1s">
              <filter-video ref="r8" name="Fade To Color"/>
            </transition>
            <asset-clip ref="r4" offset="86100/2500s" name="Main_Clip_4" start="3600s" duration="10s" format="r1" audioRole="dialogue"/>
            <transition name="Wipe" offset="108600/2500s" duration="1s">
              <filter-video ref="r7" name="Wipe"/>
              <filter-audio ref="r10" name="Audio Crossfade"/>
            </transition>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;

        let proj = parse_fcpxml_str(xml, "RolesAndTransitions").expect("parse fcpxml");
        assert_eq!(proj.media_assets[0].audio_stream_channels, vec![2, 2, 2, 2]);
        assert_eq!(proj.media_assets[1].audio_stream_channels, vec![1, 1, 1, 1]);

        let seq = &proj.sequences[0];
        // Role submix buses: Main + Dialogue + Effects + Music
        let bus_names: Vec<&str> = seq.audio_buses.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(bus_names, vec!["Main", "Dialogue", "Effects", "Music"]);

        // Video transitions: primary spine has Slide, Push, Fade To Color, Wipe on V1;
        // secondary storyline (`lane="-1"`) Cross Dissolve head & tail attach to V2 (NOT V1!).
        assert_eq!(seq.video_tracks[0].transitions.len(), 4);
        assert_eq!(seq.video_tracks[1].transitions.len(), 2);
        assert_eq!(seq.video_tracks[1].transitions[0].name, "Cross Dissolve");
        assert_eq!(seq.video_tracks[1].transitions[1].name, "Cross Dissolve");

        // Rate-conformed HDR_MultiAudioTrack (24fps -> 25fps):
        let hdr_v = &seq.video_tracks[0].clips[0];
        assert!((hdr_v.speed_percent - (2500.0 / 24.0)).abs() < 1e-2);
        assert_eq!(hdr_v.source_in_frame, 747);
        assert_eq!(hdr_v.source_out_frame, 1108);

        // HDR stereo ch 3-4 keyframes aligned to conformed audioStart (~2.337s -> ~7.315s):
        let d2 = seq
            .audio_tracks
            .iter()
            .find(|t| t.name == "Dialogue 2" && t.audio_channels == 2)
            .expect("Dialogue 2 stereo track");
        assert_eq!(d2.clips[0].audio_source_channels, vec![(2, 1), (2, 2)]);
        assert_eq!(d2.clips[0].volume_keyframes.len(), 2);
        assert!((d2.clips[0].volume_keyframes[0].time_sec - 2.337).abs() < 0.01);
        assert!((d2.clips[0].volume_keyframes[1].time_sec - 7.315).abs() < 0.01);

        // HDR stereo ch 7-8 (start specified, duration omitted) runs cleanly to clip audio end (frame 361):
        let d4 = seq
            .audio_tracks
            .iter()
            .find(|t| t.name == "Dialogue 4" && t.audio_channels == 2)
            .expect("Dialogue 4 stereo track");
        assert_eq!(d4.clips[0].start_frame, 119);
        assert_eq!(d4.clips[0].end_frame, 361);
        assert_eq!(d4.clips[0].audio_source_channels, vec![(4, 1), (4, 2)]);

        // Interview mono Music 1: parent (-6dB -> 0dB over 0..10s, fadeIn 2s) composed with
        // component (+6dB -> -6dB over 0..8s, fadeIn 3s, fadeOut 1s):
        // At t=0: -6 + 6 = 0 dB; at t=8s: parent is -1.2 dB, comp is -6 dB -> -7.2 dB; at t=10s: 0 + -6 = -6 dB.
        let m1 = seq
            .audio_tracks
            .iter()
            .find(|t| t.name == "Music 1" && t.audio_channels == 1)
            .expect("Music 1 mono track");
        assert_eq!(m1.output_bus_id.as_deref(), Some("bus-role-music"));
        assert_eq!(m1.clips[0].fade_in_frames, 75); // max(50, 75)
        assert_eq!(m1.clips[0].fade_out_frames, 25);
        assert!((m1.clips[0].volume_db - 0.0).abs() < 0.05);
        assert!(
            m1.clips[0]
                .volume_keyframes
                .iter()
                .any(|k| (k.time_sec - 8.0).abs() < 0.01 && (k.value - (-7.2)).abs() < 0.05),
            "expected composed -7.2dB knot at 8s, got {:?}",
            m1.clips[0].volume_keyframes
        );

        // Interview mono Music 2 (start=3604s, omitted duration -> ends at 20s = frame 500, NOT 600!):
        // Component keyframe at 3600s (-4s before start) -> interpolated at t=0s = +4 dB + parent(-3.6 dB) = +0.4 dB!
        let m2 = seq
            .audio_tracks
            .iter()
            .find(|t| t.name == "Music 2" && t.audio_channels == 1)
            .expect("Music 2 mono track");
        assert_eq!(m2.clips[0].start_frame, 100);
        assert_eq!(m2.clips[0].end_frame, 500);
        assert!(
            (m2.clips[0].volume_keyframes[0].time_sec - 0.0).abs() < 1e-4
                && (m2.clips[0].volume_keyframes[0].value - 0.4).abs() < 0.05,
            "expected boundary-interpolated +0.4dB at t=0s, got {:?}",
            m2.clips[0].volume_keyframes
        );

        // Interview mono Effects 1 preserves <adjust-EQ> and <adjust-voiceIsolation>:
        let fx1 = seq
            .audio_tracks
            .iter()
            .find(|t| t.name == "Effects 1" && t.audio_channels == 1)
            .expect("Effects 1 mono track");
        assert_eq!(fx1.output_bus_id.as_deref(), Some("bus-role-effects"));
        assert!(fx1.clips[0].effects.iter().any(|e| e.match_name == "fcp.eq"));
        assert!(
            fx1.clips[0]
                .effects
                .iter()
                .any(|e| e.match_name == "fcp.voice_isolation")
        );

        // Round-trip transitions through FCPXML writer and verify real FCP 11 UIDs are emitted:
        let out_path = std::env::temp_dir().join("nle_test_fcpxml_transitions_roles.fcpxml");
        write_fcpxml_file(&proj, &out_path, &ConversionOptions::default()).expect("write fcpxml");
        let written = std::fs::read_to_string(&out_path).expect("read written fcpxml");
        let _ = std::fs::remove_file(&out_path);
        assert!(written.contains("FxPlug:6AAB0D54-FCD8-4EBD-A62D-D352A5ED1648")); // Slide
        assert!(written.contains("Push.motr")); // Push
        assert!(written.contains("FxPlug:857E2FBA-98DB-411B-A88C-CE6ABC1F65D8")); // Wipe
        assert!(written.contains("FxPlug:F779C565-486D-4633-8035-0374B4DB8F5C")); // Fade To Color
    }

    #[test]
    fn fcpxml_solid_color_and_transition_params_round_trip() {
        let proj = Project {
            name: "SolidColorTest".into(),
            source_format: NleFormat::FinalCutPro,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 100,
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
                        id: "solid-1".into(),
                        name: "Orange Matte".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(SolidColorData {
                            color_rgb: [255, 128, 0],
                            alpha: 1.0,
                        }),
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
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
            }],
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!(
            "nle_fcpxml_solid_{}.fcpxml",
            std::process::id()
        ));
        write_fcpxml_file(&proj, &out, &ConversionOptions::default()).expect("write solid fcpxml");
        let reread = read_fcpxml_file(&out).expect("read solid fcpxml");
        let _ = std::fs::remove_file(&out);
        let c = &reread.sequences[0].video_tracks[0].clips[0];
        assert_eq!(c.source_kind, ClipSourceKind::SolidColor);
        let sc = c.solid_color.as_ref().expect("solid_color preserved");
        assert_eq!(sc.color_rgb, [255, 128, 0]);
    }

    #[test]
    fn fcpxml_corner_pin_adjust_corners_round_trip() {
        let cp = CornerPin {
            top_left: (0.71, 0.55),
            top_right: (0.37, 0.0),
            bot_left: (-0.16, 0.69),
            bot_right: (0.35, 0.16),
        };
        let proj = Project {
            name: "CornerPinTest".into(),
            source_format: NleFormat::FinalCutPro,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 100,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Video,
                    name: "V1".into(),
                    clips: vec![Clip {
                        id: "adj-1".into(),
                        name: "Adjustment Clip".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::AdjustmentLayer,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        motion: MotionTransform {
                            corner_pin: Some(cp),
                            ..Default::default()
                        },
                        ..Default::default()
                    }],
                    ..Default::default()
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
            "nle_fcpxml_corners_{}.fcpxml",
            std::process::id()
        ));
        write_fcpxml_file(&proj, &out, &ConversionOptions::default()).expect("write fcpxml");
        let reread = read_fcpxml_file(&out).expect("read fcpxml");
        let _ = std::fs::remove_file(&out);
        let got = reread.sequences[0].video_tracks[0].clips[0]
            .motion
            .corner_pin
            .expect("corner_pin preserved");
        assert!((got.top_left.0 - 0.71).abs() < 1e-4 && (got.top_left.1 - 0.55).abs() < 1e-4);
        assert!((got.bot_left.0 - (-0.16)).abs() < 1e-4 && (got.bot_left.1 - 0.69).abs() < 1e-4);
        assert!((got.top_right.0 - 0.37).abs() < 1e-4);
        assert!((got.bot_right.0 - 0.35).abs() < 1e-4 && (got.bot_right.1 - 0.16).abs() < 1e-4);
    }

    #[test]
    fn fcpxml_writer_escapes_role_attributes_sanitizes_transition_breadcrumbs_and_skips_nonfinite_corner_pin() {
        let media_path = "/tmp/role_escape_clip.mov";
        let mut v_clip = make_clip("v1", "Clip", "m1", media_path, 0, 100, 0, 100);
        v_clip.link_group_id = Some("lnk-1".into());
        v_clip.motion.corner_pin = Some(CornerPin {
            top_left: (f64::NAN, 0.0),
            top_right: (0.2, 0.0),
            bot_left: (0.0, 0.0),
            bot_right: (0.0, 0.0),
        });
        let mut a_clip = make_clip("a1", "Clip", "m1", media_path, 0, 100, 0, 100);
        a_clip.audio_channel = 1;
        a_clip.link_group_id = Some("lnk-1".into());
        let mut v_clip2 = make_clip("v2", "Clip2", "m1", media_path, 100, 200, 0, 100);
        v_clip2.link_group_id = None;

        let proj = Project {
            name: "EscapeTest".into(),
            source_format: NleFormat::FinalCutPro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Clip".into(),
                path: media_path.into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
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
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 200,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Video,
                    name: "V1".into(),
                    clips: vec![v_clip, v_clip2],
                    transitions: vec![Transition {
                        name: "Transitions → Blurs → Cross Zoom".into(),
                        effect_id: "fcp.cross_zoom".into(),
                        start_frame: 90,
                        end_frame: 110,
                        alignment: "center".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: r#"SFX & "Foley" 1"#.into(),
                    audio_channels: 1,
                    clips: vec![a_clip],
                    ..Default::default()
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out = std::env::temp_dir().join(format!(
            "nle_fcpxml_role_escape_{}.fcpxml",
            std::process::id()
        ));
        write_fcpxml_file(&proj, &out, &ConversionOptions::default()).expect("write fcpxml");
        let written = std::fs::read_to_string(&out).expect("read written fcpxml");
        // Must parse back as valid XML without error
        let _reread = read_fcpxml_file(&out).expect("re-read escaped fcpxml");
        let _ = std::fs::remove_file(&out);

        assert!(
            written.contains("role=\"sfx &amp; &quot;foley&quot;.sfx &amp; &quot;foley&quot;-1\""),
            "expected XML-escaped role attribute, got:\n{written}"
        );
        assert!(
            !written.contains("<adjust-corners"),
            "non-finite CornerPin must not be emitted"
        );
        assert!(
            written.contains("<transition name=\"Cross Zoom\""),
            "menu breadcrumb '→' must be stripped from transition name, got:\n{written}"
        );
        assert!(
            written.contains("Cross Zoom.motr"),
            "fcp.cross_zoom must map to Cross Zoom.motr"
        );
    }

    #[test]
    fn fcpxml_ignores_disabled_adjust_corners_and_nonfinite_solid_color_alpha() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.11">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <effect id="r2" name="Custom" uid=".../Generators.localized/Solids.localized/Custom.localized/Custom.motn"/>
  </resources>
  <library>
    <event name="Ev">
      <project name="P">
        <sequence format="r1" duration="4s" tcStart="0s" tcFormat="NDF">
          <spine>
            <video ref="r2" offset="0s" name="Solid" start="0s" duration="4s">
              <param name="Color" value="1 0.5 0 NaN"/>
              <adjust-corners enabled="0" botLeft="-0.5 0.5" topLeft="0.5 0.5" topRight="0.2 0.2" botRight="0.1 0.1"/>
            </video>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
        let path = std::env::temp_dir().join(format!(
            "nle_fcpxml_disabled_corners_{}.fcpxml",
            std::process::id()
        ));
        std::fs::write(&path, xml).unwrap();
        let proj = read_fcpxml_file(&path).expect("read fcpxml");
        let _ = std::fs::remove_file(&path);
        let c = &proj.sequences[0].video_tracks[0].clips[0];
        assert!(
            c.motion.corner_pin.is_none(),
            "adjust-corners enabled=\"0\" must be ignored"
        );
        let sc = c.solid_color.as_ref().expect("solid color");
        assert_eq!(sc.color_rgb, [255, 128, 0]);
        assert!(sc.alpha.is_finite() && (sc.alpha - 1.0).abs() < 1e-6);
    }

    #[test]
    fn fcpxml_secondary_spine_connected_video_does_not_clobber_transitions() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.11">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="Main" start="0s" duration="20s" hasVideo="1" hasAudio="1" format="r1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///tmp/main.mov"/>
    </asset>
    <asset id="r3" name="Broll" start="0s" duration="20s" hasVideo="1" format="r1">
      <media-rep kind="original-media" src="file:///tmp/broll.mov"/>
    </asset>
    <asset id="r4" name="VO" start="0s" duration="20s" hasAudio="1" audioSources="1" audioChannels="1" audioRate="48000">
      <media-rep kind="original-media" src="file:///tmp/vo.wav"/>
    </asset>
    <effect id="r5" name="Basic Title" uid=".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti"/>
    <effect id="r6" name="Cross Dissolve" uid="FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265"/>
    <effect id="r7" name="Audio Crossfade" uid="FFAudioTransition"/>
  </resources>
  <library>
    <event name="Ev">
      <project name="P">
        <sequence format="r1" duration="10s" tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip ref="r2" offset="0s" name="Main" start="0s" duration="10s">
              <!-- Video secondary spine on lane 1 (V2) with a connected title on lane 2 (V3) on its last clip -->
              <spine lane="1" offset="0s">
                <asset-clip ref="r3" offset="0s" name="Broll1" start="0s" duration="4s"/>
                <transition name="Cross Dissolve" offset="3s" duration="2s">
                  <filter-video ref="r6" name="Cross Dissolve"/>
                </transition>
                <asset-clip ref="r3" offset="4s" name="Broll2" start="4s" duration="4s">
                  <title ref="r5" lane="2" offset="5s" name="Overlay" start="0s" duration="2s">
                    <text><text-style ref="ts1">Hello</text-style></text>
                    <text-style-def id="ts1"><text-style font="Helvetica" fontSize="48"/></text-style-def>
                  </title>
                </asset-clip>
              </spine>
              <!-- Audio-only secondary spine on lane -1 with a connected title on lane 3 on its last clip -->
              <spine lane="-1" offset="0s">
                <asset-clip ref="r4" offset="0s" name="VO1" start="0s" duration="4s"/>
                <transition name="Cross Dissolve" offset="3s" duration="2s">
                  <filter-audio ref="r7" name="Audio Crossfade"/>
                </transition>
                <asset-clip ref="r4" offset="4s" name="VO2" start="4s" duration="4s">
                  <title ref="r5" lane="3" offset="5s" name="LowerThird" start="0s" duration="2s">
                    <text><text-style ref="ts2">Speaker</text-style></text>
                    <text-style-def id="ts2"><text-style font="Helvetica" fontSize="36"/></text-style-def>
                  </title>
                </asset-clip>
              </spine>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
        let path = std::env::temp_dir().join(format!(
            "nle_fcpxml_sec_spine_connected_{}.fcpxml",
            std::process::id()
        ));
        std::fs::write(&path, xml).unwrap();
        let proj = read_fcpxml_file(&path).expect("read fcpxml");
        let _ = std::fs::remove_file(&path);
        let seq = &proj.sequences[0];
        // V2 (index 1) holds Broll1 & Broll2 and MUST receive the video transition, NOT V3 (Overlay)
        let v2 = &seq.video_tracks[1];
        assert!(v2.clips.iter().any(|c| c.name == "Broll1"));
        assert_eq!(v2.transitions.len(), 1, "Broll track must own secondary spine transition");
        for vt in seq.video_tracks.iter().skip(2) {
            assert!(
                vt.transitions.is_empty(),
                "Connected title track {} must NOT steal secondary spine transitions",
                vt.name
            );
        }
    }

    #[test]
    fn fcpxml_conform_rate_with_constant_timemap_and_trimmed_volume_ramp() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.11">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <format id="r2" name="FFVideoFormat1080p24" frameDuration="1/24s" width="1920" height="1080"/>
    <asset id="r3" name="SlowMo24" start="3600s" duration="60s" hasVideo="1" hasAudio="1" format="r2" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///tmp/slowmo24.mov"/>
    </asset>
  </resources>
  <library>
    <event name="Ev">
      <project name="P">
        <sequence format="r1" duration="10s" tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip ref="r3" offset="0s" name="RetimedConformed" start="3610s" duration="4s" format="r2">
              <conform-rate srcFrameRate="24"/>
              <timeMap>
                <timept time="0s" value="3610s" interp="smooth2"/>
                <timept time="4s" value="3618s" interp="smooth2"/>
              </timeMap>
              <adjust-volume>
                <param name="amount">
                  <keyframeAnimation>
                    <keyframe time="3460s" value="0dB"/>
                    <keyframe time="3463s" value="-12dB"/>
                  </keyframeAnimation>
                </param>
              </adjust-volume>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
        let path = std::env::temp_dir().join(format!(
            "nle_fcpxml_conform_timemap_{}.fcpxml",
            std::process::id()
        ));
        std::fs::write(&path, xml).unwrap();
        let proj = read_fcpxml_file(&path).expect("read fcpxml");
        let _ = std::fs::remove_file(&path);
        let seq = &proj.sequences[0];
        let vc = &seq.video_tracks[0].clips[0];
        // timeMap goes 3610s -> 3618s in 4s = 200% speed (must NOT be divided by conform_scale 0.96)
        assert!(
            (vc.speed_percent - 200.0).abs() < 0.1,
            "expected 200% from timeMap, got {}",
            vc.speed_percent
        );
        // Source range at 24fps: [10s..18s] = [240..432]
        assert_eq!(vc.source_in_frame, 240);
        assert_eq!(vc.source_out_frame, 432);

        // Conformed clip start is 3610 * 0.96 = 3465.6s; volume ramp [3460s..3463s] was trimmed
        // off before clip start, so it must hold steady at -12dB instead of shifting into [0..3s].
        let ac = &seq.audio_tracks[0].clips[0];
        assert!(
            ac.volume_keyframes.is_empty(),
            "trimmed-off volume ramp must not shift into active clip: {:?}",
            ac.volume_keyframes
        );
        assert!(
            (ac.volume_db - (-12.0)).abs() < 0.05,
            "expected steady -12dB, got {}",
            ac.volume_db
        );
    }

    #[test]
    fn fcpxml_stereo_audio_compound_tcstart_boomerang_timemap_and_multimask_demorgan() {
        let fps = Rational::FPS_25;
        let audio_asset = MediaAsset {
            id: "aud-st".into(),
            name: "music.wav".into(),
            path: "/media/music.wav".into(),
            proxy_path: None,
            audio_stream_channels: vec![2],
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Audio,
            width: 0,
            height: 0,
            frame_rate: fps,
            duration_frames: 250,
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
        };
        let comp_seq = Sequence {
            id: "comp-tc".into(),
            name: "CompTC".into(),
            kind: SequenceKind::CompoundClip,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 100,
            start_tc_frame: 90_000, // 01:00:00:00 (3600s)
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let main_seq = Sequence {
            id: "main-tc".into(),
            name: "MainTC".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: fps,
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
                    id: "c-ref".into(),
                    name: "CompTC".into(),
                    media_id: "comp-tc".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::CompoundClip,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 25, // +1s into compound -> 3601s
                    source_out_frame: 75,
                    source_fps: fps,
                    enabled: true,
                    ..Default::default()
                }],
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
                audio_channels: 2,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "c-music".into(),
                    name: "music.wav".into(),
                    media_id: "aud-st".into(),
                    media_path: "/media/music.wav".into(),
                    media_kind: MediaKind::Audio,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
                    audio_channel: 1,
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
        };
        let proj = Project {
            name: "FcpFix".into(),
            source_format: NleFormat::FinalCutPro,
            media_assets: vec![audio_asset],
            sequences: vec![comp_seq, main_seq],
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!("nle_fcpxml_fixes_{}.fcpxml", std::process::id()));
        write_fcpxml_file(&proj, &out, &ConversionOptions::default()).expect("write fcpxml");
        let xml = std::fs::read_to_string(&out).unwrap();
        // 1. Standalone stereo <audio> must NOT emit mono srcCh="1"
        assert!(
            !xml.contains("srcCh=\"1\""),
            "stereo standalone <audio> should not collapse to mono srcCh=\"1\":\n{xml}"
        );
        // 2. <ref-clip> start includes compound tcStart (3600s + 1s = 3601s) and round-trips source_in_frame=25
        let rt = read_fcpxml_file(&out).expect("read fcpxml");
        let _ = std::fs::remove_file(&out);
        let main_rt = rt
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::Timeline)
            .unwrap();
        assert_eq!(main_rt.video_tracks[0].clips[0].source_in_frame, 25);
        assert_eq!(main_rt.audio_tracks[0].audio_channels, 2);

        // 3. Boomerang <timeMap> (0s->10s, 2s->15s, 4s->10s) preserves [10s..15s] = [250..375]
        let boom_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<fcpxml version="1.11">
  <resources>
    <format id="r1" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="B.mov" start="0s" duration="20s" hasVideo="1" format="r1">
      <media-rep kind="original-media" src="file:///media/B.mov"/>
    </asset>
  </resources>
  <library><event name="E"><project name="Boom"><sequence format="r1" duration="4s">
    <spine>
      <asset-clip ref="r2" offset="0s" name="Boom" start="10s" duration="4s">
        <timeMap>
          <timept time="0s" value="10s" interp="linear"/>
          <timept time="2s" value="15s" interp="linear"/>
          <timept time="4s" value="10s" interp="linear"/>
        </timeMap>
      </asset-clip>
    </spine>
  </sequence></project></event></library>
</fcpxml>"#;
        let bp = std::env::temp_dir().join(format!("nle_fcpxml_boom_{}.fcpxml", std::process::id()));
        std::fs::write(&bp, boom_xml).unwrap();
        let bproj = read_fcpxml_file(&bp).expect("read boomerang fcpxml");
        let _ = std::fs::remove_file(&bp);
        let bc = &bproj.sequences[0].video_tracks[0].clips[0];
        assert_eq!(bc.source_in_frame, 250);
        assert_eq!(bc.source_out_frame, 375);

        // 4. Multi-mask De Morgan inversion flips both masks and switches Add -> Intersect
        let m1 = MaskLayer {
            name: "A".into(),
            blend_mode: MaskBlendMode::Add,
            inverted: false,
            enabled: true,
            opacity: 100.0,
            feather: 0.0,
            expansion: 0.0,
            geometry: MaskGeometry::Ellipse {
                center_x: 0.3,
                center_y: 0.5,
                radius_x: 0.1,
                radius_y: 0.1,
                rotation_deg: 0.0,
            },
            keyframes: Vec::new(),
        };
        let mut m2 = m1.clone();
        m2.name = "B".into();
        let inv = color::invert_masks_for_outside_grade(&[m1, m2]);
        assert!(inv[0].inverted);
        assert!(inv[1].inverted);
        assert_eq!(inv[1].blend_mode, MaskBlendMode::Intersect);
    }

    #[test]
    fn fcpxml_retimed_audio_channel_source_and_subtract_demorgan_roundtrip() {
        // 1. Retimed 200% <asset-clip duration="4s"> with <audio-channel-source> keeps 4s (100f @ 25fps) audio
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<fcpxml version="1.11">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="Fast" start="0s" duration="20s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Fast.mov"/>
    </asset>
  </resources>
  <library>
    <event name="Ev">
      <project name="RetimedAcs">
        <sequence format="r1" duration="4s" tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip ref="r2" offset="0s" name="Fast" start="0s" duration="4s" format="r1">
              <timeMap>
                <timept time="0s" value="0s" interp="linear"/>
                <timept time="4s" value="8s" interp="linear"/>
              </timeMap>
              <audio-channel-source srcCh="1, 2" role="dialogue"/>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
        let proj = parse_fcpxml_str(xml, "RetimedAcs").expect("parse fcpxml");
        let v = &proj.sequences[0].video_tracks[0].clips[0];
        let a = &proj.sequences[0].audio_tracks[0].clips[0];
        assert_eq!((v.start_frame, v.end_frame), (0, 100));
        assert_eq!(
            (a.start_frame, a.end_frame),
            (0, 100),
            "retimed <audio-channel-source> must not double-divide timeline duration by speed"
        );

        // 2. De Morgan negation of Subtract: ¬(A \ B) = (¬A) ∪ B (B stays un-inverted)
        let m1 = MaskLayer {
            name: "A".into(),
            blend_mode: MaskBlendMode::Add,
            inverted: false,
            enabled: true,
            opacity: 100.0,
            feather: 0.0,
            expansion: 0.0,
            geometry: MaskGeometry::Ellipse {
                center_x: 0.4,
                center_y: 0.5,
                radius_x: 0.2,
                radius_y: 0.2,
                rotation_deg: 0.0,
            },
            keyframes: Vec::new(),
        };
        let mut m2 = m1.clone();
        m2.name = "B".into();
        m2.blend_mode = MaskBlendMode::Subtract;
        let inv = color::invert_masks_for_outside_grade(&[m1, m2]);
        assert!(inv[0].inverted);
        assert!(!inv[1].inverted, "¬(A \\ B) = (¬A) ∪ B must keep B un-inverted");
        assert_eq!(inv[1].blend_mode, MaskBlendMode::Add);

        // 3. Multi-mask outside grade roundtrip (¬(A ∪ B) = (¬A) ∩ (¬B)) through FCPXML writer -> reader
        let mut p = proj.clone();
        p.sequences[0].video_tracks[0].clips[0].lumetri_effects = vec![LumetriData {
            exposure: Some(0.5),
            masks: vec![
                MaskLayer {
                    name: "M1".into(),
                    blend_mode: MaskBlendMode::Add,
                    inverted: true,
                    enabled: true,
                    opacity: 100.0,
                    feather: 0.0,
                    expansion: 0.0,
                    geometry: MaskGeometry::Ellipse {
                        center_x: 0.3,
                        center_y: 0.5,
                        radius_x: 0.1,
                        radius_y: 0.1,
                        rotation_deg: 0.0,
                    },
                    keyframes: Vec::new(),
                },
                MaskLayer {
                    name: "M2".into(),
                    blend_mode: MaskBlendMode::Intersect,
                    inverted: true,
                    enabled: true,
                    opacity: 100.0,
                    feather: 0.0,
                    expansion: 0.0,
                    geometry: MaskGeometry::Ellipse {
                        center_x: 0.7,
                        center_y: 0.5,
                        radius_x: 0.1,
                        radius_y: 0.1,
                        rotation_deg: 0.0,
                    },
                    keyframes: Vec::new(),
                },
            ],
            ..Default::default()
        }];
        let out_path = std::env::temp_dir().join(format!(
            "nle_fcpxml_multimask_rt_{}.fcpxml",
            std::process::id()
        ));
        write_fcpxml_file(&p, &out_path, &ConversionOptions::default()).expect("write fcpxml");
        let rt = read_fcpxml_file(&out_path).expect("read fcpxml");
        let _ = std::fs::remove_file(&out_path);
        let rt_masks = &rt.sequences[0].video_tracks[0].clips[0].lumetri_effects[0].masks;
        assert_eq!(rt_masks.len(), 2);
        assert!(rt_masks[0].inverted);
        assert!(rt_masks[1].inverted);
        assert_eq!(rt_masks[1].blend_mode, MaskBlendMode::Intersect);
    }

    #[test]
    fn fcpxml_fixes_retimed_audio_clamp_disabled_adjustments_ref_mc_srcenable_and_title_fades() {
        let fps = Rational::FPS_25;
        // 1. Retimed 50% clip: 2s asset (50f) stretched to 4s (100f) on timeline with embedded audio.
        // Embedded audio must NOT be truncated to 2s by clamping against unretimed asset_end.
        let mut proj = Project {
            name: "RetimedAudioAndTr".into(),
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Short.mov".into(),
                path: "/Media/Short.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 50, // 2s unretimed asset
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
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
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: fps,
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
                        id: "v1".into(),
                        name: "Short.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Short.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100, // 4s on timeline
                        source_in_frame: 0,
                        source_out_frame: 50, // 2s source
                        source_fps: fps,
                        speed_percent: 50.0,
                        link_group_id: Some("lg1".into()),
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: vec![Track {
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
                        name: "Short.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Short.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
                        speed_percent: 50.0,
                        audio_channel: 1,
                        link_group_id: Some("lg1".into()),
                        ..Default::default()
                    }],
                    // Mid-clip A1 transition (40..60) with no V1 cut must NOT be appended at end of spine
                    transitions: vec![Transition {
                        name: "Cross Fade".into(),
                        effect_id: "Cross Fade".into(),
                        start_frame: 40,
                        end_frame: 60,
                        alignment: "center".into(),
                        parameters: BTreeMap::new(),
                    }],
                    markers: Vec::new(),
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        let out_path = std::env::temp_dir().join(format!(
            "nle_fcpxml_retimed_clamp_{}.fcpxml",
            std::process::id()
        ));
        write_fcpxml_file(&proj, &out_path, &ConversionOptions::default()).expect("write fcpxml");
        let xml = std::fs::read_to_string(&out_path).unwrap();
        assert!(
            !xml.contains("audioDuration="),
            "retimed 50% A/V clip should not emit truncated audioDuration: {xml}"
        );
        assert!(
            !xml.contains("<transition "),
            "unmatched mid-clip A1 transition must not be emitted out of order at spine tail: {xml}"
        );
        let rt = read_fcpxml_file(&out_path).expect("read fcpxml");
        let _ = std::fs::remove_file(&out_path);
        assert_eq!(rt.sequences[0].audio_tracks[0].clips[0].end_frame, 100);

        // 2. Reader: enabled="0" on adjust-transform/crop/blend/stabilization/filter-video-mask,
        // audio-only <ref-clip srcEnable="audio"/> and <mc-clip> audio-only, plus <title> fades.
        let sample = r#"<?xml version="1.0" encoding="UTF-8"?>
<fcpxml version="1.11">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="Clip.mov" start="0s" duration="10s" hasVideo="1" hasAudio="1" format="r1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Clip.mov"/>
    </asset>
    <effect id="r3" name="Basic Title" uid=".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti"/>
    <effect id="r4" name="Gaussian Blur" uid="FFGaussianBlur"/>
    <effect id="r5" name="Color Adjustments" uid="FFColorAdjustmentsEffect"/>
    <media id="r6" name="Comp">
      <sequence format="r1" duration="4s" tcStart="0s">
        <spine>
          <asset-clip ref="r2" offset="0s" name="Inner" duration="4s" start="0s"/>
        </spine>
      </sequence>
    </media>
    <media id="r7" name="MC">
      <multicam format="r1" tcStart="0s">
        <mc-angle name="Cam A" angleID="ang-a">
          <asset-clip ref="r2" offset="0s" name="CamA" duration="4s" start="0s"/>
        </mc-angle>
      </multicam>
    </media>
  </resources>
  <library>
    <event name="E">
      <project name="P">
        <sequence format="r1" duration="4s" tcStart="0s">
          <spine>
            <asset-clip ref="r2" offset="0s" name="DisabledAdj" duration="4s" start="0s">
              <adjust-transform position="50 25" scale="2 2" rotation="45" enabled="0"/>
              <adjust-crop mode="trim" enabled="0">
                <trim-rect left="20" right="20" top="10" bottom="10"/>
              </adjust-crop>
              <adjust-blend amount="0.2" mode="Multiply" enabled="0"/>
              <adjust-stabilization type="automatic" enabled="0"/>
              <filter-video-mask enabled="0">
                <mask-shape name="Shape Mask"/>
                <filter-video ref="r5" name="Color Adjustments">
                  <param name="Exposure" value="1.5"/>
                </filter-video>
                <filter-video ref="r4" name="Gaussian Blur"/>
              </filter-video-mask>
              <title ref="r3" lane="1" offset="0s" name="FadeTitle" duration="4s" start="0s">
                <text><text-style ref="ts1">Hello</text-style></text>
                <text-style-def id="ts1"><text-style font="Helvetica" fontSize="48"/></text-style-def>
                <adjust-blend amount="1">
                  <param name="Amount">
                    <fadeIn type="linear" duration="10/25s"/>
                    <fadeOut type="linear" duration="15/25s"/>
                  </param>
                </adjust-blend>
              </title>
              <ref-clip ref="r6" lane="-1" offset="0s" name="CompAudioOnly" duration="4s" start="0s" srcEnable="audio"/>
              <mc-clip ref="r7" lane="-2" offset="0s" name="McAudioOnly" duration="4s" start="0s">
                <mc-source angleID="ang-a" srcEnable="audio"/>
              </mc-clip>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
        let parsed = parse_fcpxml_str(sample, "Test").expect("parse fcpxml");
        let seq = &parsed.sequences[0];
        let v_clips: Vec<&Clip> = seq.video_tracks.iter().flat_map(|t| &t.clips).collect();
        // Only DisabledAdj (V1) + FadeTitle (V2) — NO phantom video clips from audio-only ref-clip / mc-clip!
        assert_eq!(v_clips.len(), 2, "expected only 2 video clips, got: {v_clips:?}");
        let main_clip = v_clips.iter().find(|c| c.name == "DisabledAdj").unwrap();
        assert!((main_clip.motion.scale - 100.0).abs() < 1e-4);
        assert!(main_clip.motion.crop_left.abs() < 1e-4);
        assert!((main_clip.opacity - 100.0).abs() < 1e-4);
        assert!(main_clip.blend_mode.is_normal());
        assert!(main_clip.lumetri_effects.is_empty());
        let stab = main_clip
            .effects
            .iter()
            .find(|e| e.match_name == "fcp.stabilization")
            .unwrap();
        assert!(!stab.enabled);
        let blur = main_clip
            .effects
            .iter()
            .find(|e| e.display_name == "Gaussian Blur")
            .unwrap();
        assert!(!blur.enabled);

        let title = v_clips.iter().find(|c| c.source_kind == ClipSourceKind::Title).unwrap();
        assert_eq!(title.fade_in_frames, 10);
        assert_eq!(title.fade_out_frames, 15);
        let _ = &mut proj;
    }

    #[test]
    fn fcpxml_roundtrips_browser_notes_ratings_keywords_and_fcp_note_mapping_modes() {
        use nle_core::FcpNoteMapping;

        let asset = MediaAsset {
            id: "a1".into(),
            name: "Interview_01.mov".into(),
            path: "/Volumes/Media/Interview_01.mov".into(),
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
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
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
            metadata: BTreeMap::from([
                ("Description".into(), "Main description".into()),
                ("Comments".into(), "Editor comment".into()),
                ("Log Note".into(), "Log note text".into()),
                ("Scene".into(), "12".into()),
                ("Shot".into(), "3A".into()),
                ("Camera #".into(), "Cam A".into()),
                ("Angle".into(), "Wide".into()),
                ("Tape Name".into(), "REEL_01".into()),
                ("Keywords".into(), "interview, daylight; hero".into()),
                ("Good Take".into(), "true".into()),
                ("Hide".into(), "true".into()),
            ]),
            custom_metadata: BTreeMap::new(),
        };
        let proj = Project {
            name: "FcpMetaTest".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![asset],
            sequences: Vec::new(), // 0-sequence media-only project
            ..Project::default()
        };

        // 1. Default mode: Description -> <note>, Good Take -> favorite, Hide -> rejected, Keywords -> <keyword>
        let out_def = std::env::temp_dir().join(format!(
            "nle_fcpxml_meta_def_{}.fcpxml",
            std::process::id()
        ));
        let opts_def = ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            fcp_note_mapping: FcpNoteMapping::Description,
            ..Default::default()
        };
        write_fcpxml_file(&proj, &out_def, &opts_def).expect("write fcpxml default");
        let xml_def = std::fs::read_to_string(&out_def).unwrap();
        assert!(xml_def.contains("<note>Main description</note>"));
        assert!(xml_def.contains("value=\"favorite\""));
        assert!(xml_def.contains("value=\"rejected\""));
        assert!(xml_def.contains("value=\"interview\""));
        let rt_def = read_fcpxml_file(&out_def).expect("read fcpxml default");
        let _ = std::fs::remove_file(&out_def);
        let a_def = &rt_def.media_assets[0];
        assert_eq!(
            a_def.metadata.get("Description").map(String::as_str),
            Some("Main description")
        );
        assert_eq!(
            a_def.metadata.get("Good Take").map(String::as_str),
            Some("true")
        );
        assert_eq!(a_def.metadata.get("Hide").map(String::as_str), Some("true"));
        assert_eq!(
            a_def.metadata.get("Keywords").map(String::as_str),
            Some("interview, daylight, hero")
        );

        // 2. Combine mode: combines Description + Comments + Log Note into <note> and splits back on import
        let out_comb = std::env::temp_dir().join(format!(
            "nle_fcpxml_meta_comb_{}.fcpxml",
            std::process::id()
        ));
        let opts_comb = ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            fcp_note_mapping: FcpNoteMapping::Combine,
            ..Default::default()
        };
        write_fcpxml_file(&proj, &out_comb, &opts_comb).expect("write fcpxml combine");
        let mut rt_comb = read_fcpxml_file(&out_comb).expect("read fcpxml combine");
        let _ = std::fs::remove_file(&out_comb);
        FcpNoteMapping::Combine.apply_from_fcp(&mut rt_comb.media_assets[0].metadata);
        let a_comb = &rt_comb.media_assets[0];
        assert_eq!(
            a_comb.metadata.get("Description").map(String::as_str),
            Some("Main description")
        );
        assert_eq!(
            a_comb.metadata.get("Comments").map(String::as_str),
            Some("Editor comment")
        );
        assert_eq!(
            a_comb.metadata.get("Log Note").map(String::as_str),
            Some("Log note text")
        );
    }

    #[test]
    fn fcpxml_roundtrips_browser_source_clip_markers_chapters_and_marker_keywords() {
        use nle_core::{
            AlphaMode, ConversionOptions, DataLevels, Marker, MarkerScope, MarkerType, MediaAsset,
            MediaKind, NleFormat, Project, Rational,
        };
        use std::collections::BTreeMap;

        let proj = Project {
            name: "FcpSourceMarkers".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![MediaAsset {
                id: "fcp-sm-1".into(),
                name: "Broll.mov".into(),
                path: "/Volumes/Media/Broll.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
                source_tc_frame: 90_000,
                source_tc_string: "01:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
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
                markers: vec![
                    Marker {
                        frame: 50,
                        duration_frames: 25,
                        name: "Hero Beat".into(),
                        comment: "Great light".into(),
                        color: "Blue".into(),
                        scope: MarkerScope::Clip,
                        keywords: vec!["golden hour".into()],
                        ..Default::default()
                    },
                    Marker {
                        frame: 120,
                        duration_frames: 1,
                        name: "Act Break".into(),
                        comment: "Chapter note".into(),
                        color: "Orange".into(),
                        scope: MarkerScope::Clip,
                        marker_type: MarkerType::Chapter,
                        ..Default::default()
                    },
                    Marker {
                        frame: 200,
                        duration_frames: 1,
                        name: "Fix Mic".into(),
                        comment: String::new(),
                        color: "Red".into(),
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
            "nle_fcpxml_src_markers_{}.fcpxml",
            std::process::id()
        ));
        let opts = ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            include_unused_media: true,
            include_markers: true,
            ..Default::default()
        };
        write_fcpxml_file(&proj, &out, &opts).expect("write fcpxml source markers");
        let xml = std::fs::read_to_string(&out).unwrap();
        assert!(xml.contains("<chapter-marker "));
        assert!(xml.contains("value=\"golden hour\""));
        assert!(xml.contains("completed=\"0\""));

        let rt = read_fcpxml_file(&out).expect("read fcpxml source markers");
        let _ = std::fs::remove_file(&out);
        let a = &rt.media_assets[0];
        assert_eq!(a.markers.len(), 3);
        assert_eq!(a.markers[0].frame, 50);
        assert_eq!(a.markers[0].duration_frames, 25);
        assert_eq!(a.markers[0].name, "Hero Beat");
        assert_eq!(a.markers[0].comment, "Great light");
        assert_eq!(a.markers[1].frame, 120);
        assert_eq!(a.markers[1].marker_type, MarkerType::Chapter);
        assert_eq!(a.markers[1].color, "Orange");
        assert_eq!(a.markers[2].frame, 200);
        assert_eq!(a.markers[2].color, "Red");
        assert_eq!(
            a.metadata.get("Keywords").map(String::as_str),
            Some("golden hour")
        );
    }
}
