use super::make_clip;
use super::super::*;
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
fn fcpxml_guards_i32_min_lane_extreme_audio_channels_and_include_lumetri_false() {
    // 1. i32::MIN lane on <ref-clip> must not panic on negation overflow
    let hostile_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<fcpxml version="1.11">
  <resources>
    <format id="r1" frameDuration="100/2500s" width="1920" height="1080"/>
    <asset id="r2" name="clip.mov" start="0s" duration="100/25s" hasVideo="1" hasAudio="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///tmp/clip.mov"/>
    </asset>
    <media id="r3" name="Comp">
      <sequence format="r1" duration="100/25s">
        <spine>
          <asset-clip ref="r2" offset="0s" name="clip" duration="100/25s"/>
        </spine>
      </sequence>
    </media>
  </resources>
  <library>
    <event name="E">
      <project name="P">
        <sequence format="r1" duration="100/25s">
          <spine>
            <asset-clip ref="r2" offset="0s" name="Base" duration="100/25s">
              <ref-clip ref="r3" lane="-2147483648" offset="0s" name="HostileRef" duration="100/25s"/>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
    let parsed = parse_fcpxml_str(hostile_xml, "Hostile").expect("parse hostile lane");
    assert_eq!(parsed.sequences.len(), 2);

    // 2. Extreme audio_channels (u32::MAX) must be bounded, and include_lumetri_grades=false must suppress grades
    let proj = Project {
        name: "BoundAndGrades".into(),
        media_assets: vec![MediaAsset {
            id: "a1".into(),
            name: "huge.mov".into(),
            path: "/tmp/huge.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 50,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: u32::MAX,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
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
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "Huge".into(),
                    media_id: "a1".into(),
                    media_path: "/tmp/huge.mov".into(),
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: Rational::FPS_25,
                    enabled: true,
                    lumetri_effects: vec![LumetriData {
                        exposure: Some(1.5),
                        ..Default::default()
                    }],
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

    let out_path = std::env::temp_dir().join(format!(
        "aagedal_nle_fcpxml_bounds_{}.fcpxml",
        std::process::id()
    ));
    let opts = ConversionOptions {
        include_lumetri_grades: false,
        ..Default::default()
    };
    let report = write_fcpxml_file(&proj, &out_path, &opts).expect("write fcpxml");
    let xml = std::fs::read_to_string(&out_path).expect("read fcpxml");
    let _ = std::fs::remove_file(&out_path);
    assert_eq!(report.grades_attached, 0);
    assert!(
        !xml.contains("Color Adjustments"),
        "include_lumetri_grades=false must not emit Color Adjustments:\n{xml}"
    );
    assert!(
        xml.contains("audioChannels=\"64\""),
        "extreme audio_channels must be capped to 64:\n{xml}"
    );
}

