use super::make_clip;
use super::super::*;
use nle_core::*;
use std::collections::BTreeMap;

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

