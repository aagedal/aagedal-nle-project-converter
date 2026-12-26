use super::super::*;
use nle_core::*;
use std::collections::BTreeMap;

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
