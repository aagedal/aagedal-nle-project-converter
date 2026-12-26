use crate::*;

#[test]
fn roundtrips_non_uniform_scale_and_parses_time_remapping_speed_ramp() {
    use nle_core::*;
    use std::collections::BTreeMap;

    // 1. Non-uniform scale roundtrip (Scale Width = 80, Scale Height = 135)
    let project = Project {
        name: "NonUniformScale".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Shot.mov".into(),
            path: "/Media/Shot.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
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
        }],
        sequences: vec![Sequence {
            id: "seq-1".into(),
            name: "ScaleTest".into(),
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
                    id: "c1".into(),
                    name: "Shot.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/Shot.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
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
                    link_group_id: None,
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform {
                        scale: 80.0,
                        scale_y: Some(135.0),
                        ..Default::default()
                    },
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
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let (xml, _rep) = build_prproj_xml(
        &project,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("build prproj");
    let reread = parse_prproj_xml(&xml, "NonUniformScale").expect("reread prproj");
    let clip = &reread.sequences[0].video_tracks[0].clips[0];
    assert!(
        (clip.motion.scale - 80.0).abs() < 1e-4,
        "expected width scale 80, got {}",
        clip.motion.scale
    );
    assert_eq!(
        clip.motion.scale_y.map(|v| (v - 135.0).abs() < 1e-4),
        Some(true)
    );

    // 2. Parse Premiere AE.ADBE Time Remapping variable speed ramp keyframes
    // 4s clip at 25fps: 0s=50%, 2s=50% (1s source), 4s=250% (+3s source => 4s total source => 100% avg)
    let tr_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-tr-1">
<Name>SpeedRampSeq</Name>
<TrackGroups><TrackGroup><Second ObjectRef="2"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="2">
<FrameRect>0,0,1920,1080</FrameRect>
<TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="3"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectID="3">
<ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="4"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="4">
<ClipTrackItem>
  <ComponentOwner><Components ObjectRef="10"/></ComponentOwner>
  <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
  <SubClip ObjectRef="5"/>
</ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="5"><Name>RampClip.mov</Name><Clip ObjectRef="6"/></SubClip>
  <VideoClip ObjectID="6"><Clip><Source ObjectRef="7"/><InPoint>0</InPoint><OutPoint>1016064000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="7"><MediaSource><Media ObjectURef="m-tr-1"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m-tr-1"><FilePath>/Media/RampClip.mov</FilePath></Media>
  <VideoComponentChain ObjectID="10">
<ComponentChain><Components><Component ObjectRef="11"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="11">
<Component><DisplayName>Time Remapping</DisplayName><Params><Param ObjectRef="12"/></Params></Component>
<MatchName>AE.ADBE Time Remapping</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="12">
<Name>Speed</Name>
<ParameterID>1</ParameterID>
<UnitsString>%</UnitsString>
<IsTimeVarying>true</IsTimeVarying>
<Keyframes>0,50.0,0,0,0,0,0,0;508032000000,50.0,0,0,0,0,0,0;1016064000000,250.0,0,0,0,0,0,0;</Keyframes>
  </VideoComponentParam>
</PremiereData>"#;

    let parsed = parse_prproj_xml(tr_xml, "SpeedRampTest").expect("parse time remapping");
    let rclip = &parsed.sequences[0].video_tracks[0].clips[0];
    assert!(
        rclip.effects.is_empty(),
        "Time Remapping should not leak into unmapped effects"
    );
    assert_eq!(rclip.speed_keyframes.len(), 6);
    assert!((rclip.speed_keyframes[0].timeline_sec - 0.0).abs() < 1e-6);
    assert!((rclip.speed_keyframes[1].timeline_sec - 2.0).abs() < 1e-6);
    assert!((rclip.speed_keyframes[1].source_sec - 1.0).abs() < 1e-6);
    // Parabolic midpoint at t=3.0s for 50% -> 250% ramp: 1.0 + 1.0*(0.5 + 0.5*1.0) = 2.0s (not 2.5s chord)
    assert!((rclip.speed_keyframes[3].timeline_sec - 3.0).abs() < 1e-6);
    assert!((rclip.speed_keyframes[3].source_sec - 2.0).abs() < 1e-6);
    assert!((rclip.speed_keyframes[5].timeline_sec - 4.0).abs() < 1e-6);
    assert!((rclip.speed_keyframes[5].source_sec - 4.0).abs() < 1e-6);
    assert!((rclip.speed_percent - 100.0).abs() < 1e-3);
}

#[test]
fn roundtrips_motion_opacity_keyframes_fade_handles_and_reads_audio_volume() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let project = Project {
        name: "KeyframeTest".into(),
        source_format: NleFormat::FinalCutPro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Interview.mov".into(),
            path: "/Media/Interview.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 300,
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
        }],
        sequences: vec![Sequence {
            id: "seq-kf".into(),
            name: "KF_Seq".into(),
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
                    id: "v1".into(),
                    name: "Interview.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/Interview.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 25,
                    source_out_frame: 125,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    motion: MotionTransform {
                        position_x: -0.1,
                        position_y: 0.05,
                        scale: 100.0,
                        rotation: 0.0,
                        anchor_x: 0.05,
                        anchor_y: -0.05,
                        has_keyframes: true,
                        position_keyframes: vec![
                            PointKeyframe {
                                time_sec: 0.0,
                                x: -0.1,
                                y: 0.05,
                                interpolation: Default::default(),
                            },
                            PointKeyframe {
                                time_sec: 2.0,
                                x: 0.15,
                                y: -0.05,
                                interpolation: Default::default(),
                            },
                            PointKeyframe {
                                time_sec: 4.0,
                                x: 0.0,
                                y: 0.0,
                                interpolation: Default::default(),
                            },
                        ],
                        scale_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 100.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 130.0,
                                interpolation: Default::default(),
                            },
                        ],
                        rotation_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 12.5,
                                interpolation: Default::default(),
                            },
                        ],
                        anchor_keyframes: vec![
                            PointKeyframe {
                                time_sec: 0.0,
                                x: 0.05,
                                y: -0.05,
                                interpolation: Default::default(),
                            },
                            PointKeyframe {
                                time_sec: 4.0,
                                x: 0.10,
                                y: 0.0,
                                interpolation: Default::default(),
                            },
                        ],
                        ..Default::default()
                    },
                    opacity: 0.0,
                    opacity_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: 0.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 1.0,
                            value: 100.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 4.0,
                            value: 50.0,
                            interpolation: Default::default(),
                        },
                    ],
                    fade_in_frames: 12,
                    fade_out_frames: 15,
                    ..Default::default()
                }],
                transitions: vec![],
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
                clips: vec![
                    Clip {
                        id: "a1".into(),
                        name: "Interview.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        volume_db: -12.0,
                        volume_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: -12.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: 3.5,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: -6.0,
                                interpolation: Default::default(),
                            },
                        ],
                        fade_in_frames: 10,
                        fade_out_frames: 20,
                        ..Default::default()
                    },
                    Clip {
                        id: "a2".into(),
                        name: "Interview.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 100,
                        end_frame: 150,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        volume_db: -4.5,
                        ..Default::default()
                    },
                ],
                transitions: vec![],
                markers: vec![],
            }],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let (xml, report) = build_prproj_xml(
        &project,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("build prproj");
    assert!(
        !report
            .messages
            .iter()
            .any(|m| m.code == "CLIP_VOLUME_NOT_WRITTEN"),
        "clip audio volume should now be written natively without warning"
    );

    let reread = parse_prproj_xml(&xml, "KF_Reread").expect("reread prproj");
    let vseq = &reread.sequences[0];
    let vclip = &vseq.video_tracks[0].clips[0];
    assert_eq!(vclip.motion.position_keyframes.len(), 3);
    assert!((vclip.motion.position_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((vclip.motion.position_keyframes[1].x - 0.15).abs() < 1e-4);
    assert!((vclip.motion.position_keyframes[1].y - (-0.05)).abs() < 1e-4);
    assert_eq!(vclip.motion.scale_keyframes.len(), 2);
    assert!((vclip.motion.scale_keyframes[1].value - 130.0).abs() < 1e-3);
    assert_eq!(vclip.motion.rotation_keyframes.len(), 2);
    assert!((vclip.motion.rotation_keyframes[1].value - 12.5).abs() < 1e-3);
    assert_eq!(vclip.motion.anchor_keyframes.len(), 2);
    assert!((vclip.motion.anchor_keyframes[1].x - 0.10).abs() < 1e-4);
    assert_eq!(vclip.opacity_keyframes.len(), 3);
    assert!((vclip.opacity_keyframes[0].value - 0.0).abs() < 1e-3);
    assert!((vclip.opacity_keyframes[1].value - 100.0).abs() < 1e-3);
    assert!((vclip.opacity_keyframes[2].value - 50.0).abs() < 1e-3);
    assert!(
        vclip.effects.is_empty(),
        "standard Opacity keyframes should not be flagged as unmapped"
    );

    // Native audio clip volume (both animated and static) round-trips cleanly
    let aclip1 = &vseq.audio_tracks[0].clips[0];
    assert!((aclip1.volume_db - (-12.0)).abs() < 0.05);
    assert_eq!(aclip1.volume_keyframes.len(), 3);
    assert!((aclip1.volume_keyframes[0].time_sec - 0.0).abs() < 1e-3);
    assert!((aclip1.volume_keyframes[0].value - (-12.0)).abs() < 0.05);
    assert!((aclip1.volume_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((aclip1.volume_keyframes[1].value - 3.5).abs() < 0.05);
    assert!((aclip1.volume_keyframes[2].time_sec - 4.0).abs() < 1e-3);
    assert!((aclip1.volume_keyframes[2].value - (-6.0)).abs() < 0.05);

    let aclip2 = &vseq.audio_tracks[0].clips[1];
    assert!((aclip2.volume_db - (-4.5)).abs() < 0.05);
    assert!(aclip2.volume_keyframes.is_empty());

    // Video & audio fade handles synthesized into head/tail transitions
    assert_eq!(vseq.video_tracks[0].transitions.len(), 2);
    assert_eq!(vseq.video_tracks[0].transitions[0].end_frame, 12);
    assert_eq!(vseq.video_tracks[0].transitions[1].start_frame, 85);
    assert_eq!(vseq.audio_tracks[0].transitions.len(), 2);
    assert_eq!(vseq.audio_tracks[0].transitions[0].end_frame, 10);
    assert_eq!(vseq.audio_tracks[0].transitions[1].start_frame, 80);

    // Also test reading Premiere 2026 Internal Volume Stereo keyframes
    // (`0.177827941 = 0 dB`, `1.0 = +15 dB`, `0.044668359 = -12 dB`)
    let vol_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-vol-1">
<Name>VolSeq</Name>
<TrackGroups><TrackGroup><Second ObjectRef="2"/></TrackGroup></TrackGroups>
  </Sequence>
  <AudioTrackGroup ObjectID="2">
<TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="3"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <AudioClipTrack ObjectID="3">
<ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="4"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <AudioClipTrackItem ObjectID="4">
<ClipTrackItem>
  <ComponentOwner><Components ObjectRef="10"/></ComponentOwner>
  <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
  <SubClip ObjectRef="5"/>
</ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="5"><Name>Voice.wav</Name><Clip ObjectRef="6"/></SubClip>
  <AudioClip ObjectID="6"><Clip><Source ObjectRef="7"/><InPoint>0</InPoint><OutPoint>1016064000000</OutPoint></Clip></AudioClip>
  <AudioMediaSource ObjectID="7"><MediaSource><Media ObjectURef="m-vol-1"/></MediaSource></AudioMediaSource>
  <Media ObjectUID="m-vol-1"><FilePath>/Media/Voice.wav</FilePath></Media>
  <AudioComponentChain ObjectID="10">
<ComponentChain><Components><Component ObjectRef="11"/></Components></ComponentChain>
  </AudioComponentChain>
  <AudioFilterComponent ObjectID="11">
<AudioComponent><Component><Intrinsic>true</Intrinsic><Params><Param Index="0" ObjectRef="12"/></Params></Component></AudioComponent>
<FilterMatchName>Internal Volume Stereo</FilterMatchName>
  </AudioFilterComponent>
  <AudioComponentParam ObjectID="12">
<Name>Level</Name>
<UnitsString>dB</UnitsString>
<CurrentValue>0.177827941004</CurrentValue>
<Keyframes>0,0.089125093813,0,0,0,0,0,0;508032000000,0.177827941004,0,0,0,0,0,0;1016064000000,1.0,0,0,0,0,0,0;</Keyframes>
  </AudioComponentParam>
</PremiereData>"#;
    let parsed_vol = parse_prproj_xml(vol_xml, "VolTest").expect("parse volume");
    let aclip = &parsed_vol.sequences[0].audio_tracks[0].clips[0];
    assert!((aclip.volume_db - (-6.0)).abs() < 0.05);
    assert_eq!(aclip.volume_keyframes.len(), 3);
    assert!((aclip.volume_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((aclip.volume_keyframes[1].value - 0.0).abs() < 0.05);
    assert!((aclip.volume_keyframes[2].value - 15.0).abs() < 0.05);
}

#[test]
fn roundtrips_time_remapping_flip_and_audio_pan_pitch() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let project = Project {
        name: "PremiereRampFlipPanPitch".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Action.mov".into(),
            path: "/Media/Action.mov".into(),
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
        }],
        sequences: vec![Sequence {
            id: "seq-1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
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
                clips: vec![
                    Clip {
                        id: "v1".into(),
                        name: "RampAndFlipH.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 50,
                        source_out_frame: 175,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 125.0,
                        speed_keyframes: vec![
                            SpeedKeyframe::linear(0.0, 2.0),
                            SpeedKeyframe::linear(2.0, 3.0),
                            SpeedKeyframe::linear(4.0, 7.0),
                        ],
                        motion: MotionTransform {
                            flip_h: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    Clip {
                        id: "v2".into(),
                        name: "FlipBothOnly.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 150,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        motion: MotionTransform {
                            flip_h: true,
                            flip_v: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                ],
                transitions: vec![],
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
                clips: vec![
                    Clip {
                        id: "a1".into(),
                        name: "StaticPanPitch.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        volume_db: -4.0,
                        pan: -35.0,
                        pitch_semitones: 2.5,
                        ..Default::default()
                    },
                    Clip {
                        id: "a2".into(),
                        name: "AnimPanPitch.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Action.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 50,
                        end_frame: 150,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        pan: -75.0,
                        pan_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: -75.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 75.0,
                                interpolation: Default::default(),
                            },
                        ],
                        pitch_semitones: -3.0,
                        ..Default::default()
                    },
                ],
                transitions: vec![],
                markers: vec![],
            }],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let (xml, report) = build_prproj_xml(
        &project,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("build prproj");
    assert!(
        report
            .messages
            .iter()
            .any(|m| m.code == "SPEED_RAMP_NATIVE" && m.severity == Severity::Info),
        "expected native Time Remapping info message"
    );
    assert!(
        !report.messages.iter().any(|m| m.code == "SPEED_RAMP"),
        "should not emit fallback SPEED_RAMP warning"
    );

    let reread = parse_prproj_xml(&xml, "Roundtrip").expect("reread prproj");
    let seq = &reread.sequences[0];

    let v1 = &seq.video_tracks[0].clips[0];
    assert!(
        v1.effects.is_empty(),
        "Flip/Time Remapping must not leak into unmapped effects"
    );
    assert!(v1.motion.flip_h);
    assert!(!v1.motion.flip_v);
    assert_eq!(v1.speed_keyframes.len(), 3);
    assert!((v1.speed_keyframes[0].timeline_sec - 0.0).abs() < 1e-4);
    assert!((v1.speed_keyframes[0].source_sec - 2.0).abs() < 1e-4);
    assert!((v1.speed_keyframes[1].timeline_sec - 2.0).abs() < 1e-4);
    assert!((v1.speed_keyframes[1].source_sec - 3.0).abs() < 1e-4);
    assert!((v1.speed_keyframes[2].timeline_sec - 4.0).abs() < 1e-4);
    assert!((v1.speed_keyframes[2].source_sec - 7.0).abs() < 1e-4);
    assert!((v1.speed_percent - 125.0).abs() < 1e-2);

    let v2 = &seq.video_tracks[0].clips[1];
    assert!(v2.motion.flip_h);
    assert!(v2.motion.flip_v);
    assert!(v2.effects.is_empty());

    let a1 = &seq.audio_tracks[0].clips[0];
    assert!(
        a1.effects.is_empty(),
        "Panner/PitchShifter must not leak into unmapped effects"
    );
    assert!((a1.volume_db - (-4.0)).abs() < 0.05);
    assert!((a1.pan - (-35.0)).abs() < 1e-3);
    assert!(a1.pan_keyframes.is_empty());
    assert!((a1.pitch_semitones - 2.5).abs() < 1e-3);

    let a2 = &seq.audio_tracks[0].clips[1];
    assert!(a2.effects.is_empty());
    assert!(a2.volume_db.abs() < 0.05);
    assert!((a2.pan - (-75.0)).abs() < 1e-3);
    assert_eq!(a2.pan_keyframes.len(), 3);
    assert!((a2.pan_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((a2.pan_keyframes[1].value - 0.0).abs() < 1e-3);
    assert!((a2.pan_keyframes[2].value - 75.0).abs() < 1e-3);
    assert!((a2.pitch_semitones - (-3.0)).abs() < 1e-3);

    // Also verify a 2-keyframe smooth acceleration ramp (50% -> 250% over 4s) subdivides into a parabolic curve
    let two_kf_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-tr2">
<Name>TwoKfRamp</Name>
<TrackGroups><TrackGroup><Second ObjectRef="2"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="2">
<FrameRect>0,0,1920,1080</FrameRect>
<TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="3"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectID="3">
<ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="4"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="4">
<ClipTrackItem>
  <ComponentOwner><Components ObjectRef="10"/></ComponentOwner>
  <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
  <SubClip ObjectRef="5"/>
</ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="5"><Name>SmoothRamp.mov</Name><Clip ObjectRef="6"/></SubClip>
  <VideoClip ObjectID="6"><Clip><Source ObjectRef="7"/><InPoint>0</InPoint><OutPoint>1524096000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="7"><MediaSource><Media ObjectURef="m-tr2"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m-tr2"><FilePath>/Media/SmoothRamp.mov</FilePath></Media>
  <VideoComponentChain ObjectID="10">
<ComponentChain><Components><Component ObjectRef="11"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="11">
<Component><DisplayName>Time Remapping</DisplayName><Params><Param ObjectRef="12"/></Params></Component>
<MatchName>AE.ADBE Time Remapping</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="12">
<Name>Speed</Name>
<ParameterID>1</ParameterID>
<UnitsString>%</UnitsString>
<IsTimeVarying>true</IsTimeVarying>
<Keyframes>0,50.0,0,0,0,0,0,0;1016064000000,250.0,0,0,0,0,0,0;</Keyframes>
  </VideoComponentParam>
</PremiereData>"#;
    let parsed2 = parse_prproj_xml(two_kf_xml, "SmoothRamp").expect("parse 2-kf ramp");
    let c2 = &parsed2.sequences[0].video_tracks[0].clips[0];
    assert_eq!(c2.speed_keyframes.len(), 5);
    // At t=2.0s (u=0.5): source_sec = 2.0 * (50 + 0.5*0.5*200)/100 = 2.0s; at t=4.0s: 6.0s (150% avg)
    assert!((c2.speed_keyframes[2].timeline_sec - 2.0).abs() < 1e-4);
    assert!((c2.speed_keyframes[2].source_sec - 2.0).abs() < 1e-4);
    assert!((c2.speed_keyframes[4].source_sec - 6.0).abs() < 1e-4);
    assert!((c2.speed_percent - 150.0).abs() < 1e-2);
}

#[test]
fn parses_and_roundtrips_native_clip_time_remapping_ease_and_combined_static_reverse() {
    use nle_core::*;

    // Mirrors Premiere Pro 2026 Retime_v1.prproj:
    // - Clip 1: native <Clip><TimeRemapping> with type=7/8 split-ease transition (29% -> 100%)
    // - Clip 2: BOTH static PlaybackSpeed=0.938 + PlayBackwards=true AND <TimeRemapping> (100% -> 71% -> 100%)
    // - Audio clip: MaintainAudioPitch=true + AudioTimeScalerSettings
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-native-tr">
<Name>NativeRetime</Name>
<TrackGroups>
  <TrackGroup><Second ObjectRef="2"/></TrackGroup>
  <TrackGroup><Second ObjectRef="3"/></TrackGroup>
</TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="2">
<FrameRect>0,0,1920,1080</FrameRect>
<TrackGroup><FrameRate>5080320000</FrameRate><Tracks><Track ObjectRef="4"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="3">
<TrackGroup><FrameRate>5080320000</FrameRate><Tracks><Track ObjectRef="5"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoClipTrack ObjectID="4">
<ClipTrack><ClipItems><TrackItems>
  <TrackItem ObjectRef="10"/>
  <TrackItem ObjectRef="11"/>
</TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="5">
<ClipTrack><ClipItems><TrackItems>
  <TrackItem ObjectRef="12"/>
</TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <VideoClipTrackItem ObjectID="10">
<ClipTrackItem>
  <TrackItem><Start>0</Start><End>5126042880000</End></TrackItem>
  <SubClip ObjectRef="20"/>
</ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="11">
<ClipTrackItem>
  <TrackItem><Start>6350400000000</Start><End>11293551360000</End></TrackItem>
  <SubClip ObjectRef="21"/>
</ClipTrackItem>
  </VideoClipTrackItem>
  <AudioClipTrackItem ObjectID="12">
<ClipTrackItem>
  <TrackItem><Start>6350400000000</Start><End>10607708160000</End></TrackItem>
  <SubClip ObjectRef="22"/>
</ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="20"><Name>EaseRamp.mov</Name><Clip ObjectRef="30"/></SubClip>
  <SubClip ObjectID="21"><Name>CombinedRevRamp.mov</Name><Clip ObjectRef="31"/></SubClip>
  <SubClip ObjectID="22"><Name>CombinedRevRamp.mov</Name><Clip ObjectRef="32"/></SubClip>
  <VideoClip ObjectID="30">
<Clip>
  <Source ObjectRef="40"/>
  <TimeRemapping ObjectRef="50"/>
  <PlaybackSpeed>1</PlaybackSpeed>
  <InPoint>4155701760000</InPoint>
  <OutPoint>9281744640000</OutPoint>
</Clip>
<TimeInterpolationType>2</TimeInterpolationType>
  </VideoClip>
  <VideoClip ObjectID="31">
<Clip>
  <Source ObjectRef="40"/>
  <TimeRemapping ObjectRef="51"/>
  <PlaybackSpeed>0.938</PlaybackSpeed>
  <PlayBackwards>true</PlayBackwards>
  <InPoint>2062831269911</InPoint>
  <OutPoint>6699507245589</OutPoint>
</Clip>
<TimeInterpolationType>1</TimeInterpolationType>
  </VideoClip>
  <AudioClip ObjectID="32">
<Clip>
  <Source ObjectRef="41"/>
  <MaintainAudioPitch>true</MaintainAudioPitch>
  <PlaybackSpeed>0.938</PlaybackSpeed>
  <PlayBackwards>true</PlayBackwards>
  <InPoint>2062831269912</InPoint>
  <OutPoint>6056186323991</OutPoint>
</Clip>
<AudioTimeScalerSettings>{"m":2,"mp":true,"p":0,"t":0,"v":1}</AudioTimeScalerSettings>
  </AudioClip>
  <TimeRemapping ObjectID="50"><Keyframes ObjectRef="60"/></TimeRemapping>
  <TimeComponentParam ObjectID="60">
<Name>Speed</Name>
<IsTimeVarying>true</IsTimeVarying>
<LowerBound>0</LowerBound>
<UpperBound>30.896551401458964</UpperBound>
<Keyframes>0,0.0,6,0,0,0,0,0;4158938939903,16.372744,6,0,0,0,0,0;4953620112646,17.28,7,0,0,0,0,0;5151752592646,17.7831,8,0,0,0,0,0;11105062041565,30.896551401458964,6,0,0,0,0,0;</Keyframes>
  </TimeComponentParam>
  <TimeRemapping ObjectID="51"><Keyframes ObjectRef="61"/></TimeRemapping>
  <TimeComponentParam ObjectID="61">
<Name>Speed</Name>
<IsTimeVarying>true</IsTimeVarying>
<LowerBound>0</LowerBound>
<UpperBound>30.896551401458964</UpperBound>
<Keyframes>0,0.0,6,0,0,0,0,0;3384185618420,13.3227262,6,0,0,0,0,0;5599062030814,19.5135262,6,0,0,0,0,0;8490532560387,30.896551401458964,6,0,0,0,0,0;</Keyframes>
  </TimeComponentParam>
  <VideoMediaSource ObjectID="40"><MediaSource><Media ObjectURef="m-nat"/></MediaSource></VideoMediaSource>
  <AudioMediaSource ObjectID="41"><MediaSource><Media ObjectURef="m-nat"/></MediaSource></AudioMediaSource>
  <Media ObjectUID="m-nat"><FilePath>/Media/FaceTrack_Sample.MOV</FilePath></Media>
</PremiereData>"#;

    let parsed = parse_prproj_xml(xml, "NativeRetime").expect("parse native time remapping");
    let seq = &parsed.sequences[0];
    let v0 = &seq.video_tracks[0].clips[0];
    assert_eq!(v0.retime_interpolation, RetimeInterpolation::OpticalFlow);
    assert!(!v0.reversed);
    assert_eq!(v0.speed_keyframes.len(), 4);
    // Split-ease pair [19.5012s, 20.2812s] -> midpoint knot at clip-local 3.5312s with ease_in = ease_out = 0.39s
    assert!((v0.speed_keyframes[2].timeline_sec - 3.531213).abs() < 1e-3);
    assert!((v0.speed_keyframes[2].ease_in_sec - 0.39).abs() < 1e-3);
    assert!((v0.speed_keyframes[2].ease_out_sec - 0.39).abs() < 1e-3);

    // Clip 2: combined PlaybackSpeed=0.938 + PlayBackwards=true + TimeRemapping (100%->71%->100%)
    // -> reversed speed ramp (-93.8% -> -66.6% -> -93.8%) from 23.8457s down to 8.1209s.
    let v1 = &seq.video_tracks[0].clips[1];
    assert!(v1.reversed);
    assert!(v1.speed_percent < -75.0 && v1.speed_percent > -85.0);
    assert_eq!(v1.speed_keyframes.len(), 4);
    assert!((v1.speed_keyframes[0].source_sec - 23.8457).abs() < 1e-3);
    assert!((v1.speed_keyframes[3].source_sec - 8.1209).abs() < 1e-3);

    let a0 = &seq.audio_tracks[0].clips[0];
    assert_eq!(a0.maintain_audio_pitch, Some(true));
    assert!(a0.reversed);
    assert!((a0.speed_percent - (-93.8)).abs() < 0.05);

    // Round-trip back through native .prproj writer and verify XML uses native <TimeRemapping>
    let (out_xml, report) =
        build_prproj_xml(&parsed, &ConversionOptions::default()).expect("build native prproj");
    assert!(out_xml.contains("<TimeRemapping ObjectID="));
    assert!(out_xml.contains("<TimeComponentParam ObjectID="));
    assert!(out_xml.contains(",7,0,0,0,0,0;"));
    assert!(out_xml.contains(",8,0,0,0,0,0;"));
    assert!(out_xml.contains("<MaintainAudioPitch>true</MaintainAudioPitch>"));
    assert!(!out_xml.contains("AE.ADBE Time Remapping"));
    assert!(
        report
            .messages
            .iter()
            .any(|m| m.code == "SPEED_RAMP_NATIVE")
    );

    let reread = parse_prproj_xml(&out_xml, "NativeRetimeRT").expect("re-read native prproj");
    let rv0 = &reread.sequences[0].video_tracks[0].clips[0];
    assert_eq!(rv0.speed_keyframes.len(), 4);
    assert!((rv0.speed_keyframes[2].ease_in_sec - 0.39).abs() < 1e-3);
    assert!((rv0.speed_keyframes[2].ease_out_sec - 0.39).abs() < 1e-3);

    let rv1 = &reread.sequences[0].video_tracks[0].clips[1];
    assert!(rv1.reversed);
    assert_eq!(rv1.speed_keyframes.len(), 4);
    assert!((rv1.speed_keyframes[0].source_sec - 23.8457).abs() < 1e-3);
    assert!((rv1.speed_keyframes[3].source_sec - 8.1209).abs() < 1e-3);
    assert_eq!(
        reread.sequences[0].audio_tracks[0].clips[0].maintain_audio_pitch,
        Some(true)
    );
}

#[test]
fn parses_ae_adbe_aecrop_into_motion_crop_without_unmapped_effect() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" Version="45"><RootProjectItem ObjectURef="root"/></Project>
  <RootProjectItem ObjectUID="root"><ProjectItem><Name>CropTest</Name></ProjectItem></RootProjectItem>
  <Sequence ObjectUID="seq-1" ObjectID="10">
<Name>Main</Name>
<TrackGroups>
  <TrackGroup Index="0"><Second ObjectRef="11"/></TrackGroup>
</TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="11">
<FrameRect>0,0,1920,1080</FrameRect>
<TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="12"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectID="12">
<ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="20"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="20">
<ClipTrackItem>
  <TrackItem><Start>0</Start><End>508032000000</End></TrackItem>
  <SubClip ObjectRef="21"/>
  <ComponentOwner><Components ObjectRef="30"/></ComponentOwner>
</ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="21"><Name>Cropped.mov</Name><Clip ObjectRef="22"/></SubClip>
  <VideoClip ObjectID="22"><Clip><Source ObjectRef="23"/><InPoint>0</InPoint><OutPoint>508032000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="23"><MediaSource><Media ObjectURef="m1"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m1"><Title>Cropped.mov</Title><FilePath>/Media/Cropped.mov</FilePath></Media>
  <VideoComponentChain ObjectID="30">
<ComponentChain><Components><Component ObjectRef="31"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="31">
<Component>
  <DisplayName>Crop</DisplayName>
  <Params>
    <Param ObjectRef="41"/>
    <Param ObjectRef="42"/>
    <Param ObjectRef="43"/>
    <Param ObjectRef="44"/>
    <Param ObjectRef="45"/>
    <Param ObjectRef="46"/>
  </Params>
</Component>
<MatchName>AE.ADBE AECrop</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="41"><ParameterID>1</ParameterID><Name>Left</Name><StartKeyframe>-91445760000000000,4.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="42"><ParameterID>2</ParameterID><Name>Top</Name><StartKeyframe>-91445760000000000,2.0,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="43"><ParameterID>3</ParameterID><Name>Right</Name><StartKeyframe>-91445760000000000,6.0,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="44"><ParameterID>4</ParameterID><Name>Bottom</Name><StartKeyframe>-91445760000000000,1.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="45"><ParameterID>5</ParameterID><Name>Zoom</Name><StartKeyframe>-91445760000000000,false,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="46"><ParameterID>6</ParameterID><Name>Edge Feather</Name><StartKeyframe>-91445760000000000,12.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
</PremiereData>"#;
    let path = std::env::temp_dir().join(format!(
        "nle_pr_aecrop_{}.prproj",
        std::process::id()
    ));
    std::fs::write(&path, xml).unwrap();
    let proj = read_prproj_file(&path).expect("read aecrop prproj");
    let _ = std::fs::remove_file(&path);
    let clip = &proj.sequences[0].video_tracks[0].clips[0];
    assert!((clip.motion.crop_left - 4.5).abs() < 1e-4);
    assert!((clip.motion.crop_top - 2.0).abs() < 1e-4);
    assert!((clip.motion.crop_right - 6.0).abs() < 1e-4);
    assert!((clip.motion.crop_bottom - 1.5).abs() < 1e-4);
    assert!((clip.motion.crop_softness - (-12.5)).abs() < 1e-4);
    assert!(clip.effects.is_empty(), "AECrop should not leak as unmapped effect");
}

#[test]
fn premiere_lumetri_extra_controls_and_transition_params_parsed() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1" Version="45"><RootProjectItem ObjectURef="root"/></Project>
  <RootProjectItem ObjectUID="root"><ProjectItem><Name>S2Extras</Name></ProjectItem></RootProjectItem>
  <Sequence ObjectUID="seq-1" ObjectID="2">
<Name>Main</Name>
<TrackGroups>
  <TrackGroup Index="0"><Second ObjectRef="10"/></TrackGroup>
  <TrackGroup Index="1"><Second ObjectRef="11"/></TrackGroup>
</TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="10">
<FrameRect>0,0,1920,1080</FrameRect>
<TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track Index="0" ObjectRef="20"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="11">
<TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track Index="0" ObjectRef="21"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoClipTrack ObjectID="20">
<ClipTrack>
  <ClipItems><TrackItems><TrackItem Index="0" ObjectRef="30"/></TrackItems></ClipItems>
  <TransitionItems><TrackItems><TrackItem Index="0" ObjectRef="32"/></TrackItems></TransitionItems>
</ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="21">
<ClipTrack>
  <TransitionItems><TrackItems><TrackItem Index="0" ObjectRef="33"/></TrackItems></TransitionItems>
</ClipTrack>
  </AudioClipTrack>
  <VideoClipTrackItem ObjectID="30">
<ClipTrackItem>
  <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
  <SubClip ObjectRef="31"/>
  <ComponentOwner><Components ObjectRef="35"/></ComponentOwner>
</ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="31"><Name>Graded.mov</Name><Clip ObjectRef="34"/></SubClip>
  <VideoClip ObjectID="34"><Clip><Source ObjectRef="36"/><InPoint>0</InPoint><OutPoint>1016064000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="36"><MediaSource><Media ObjectURef="m1"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m1"><Title>Graded.mov</Title><FilePath>/Media/Graded.mov</FilePath></Media>
  <VideoTransitionTrackItem ObjectID="32">
<TransitionTrackItem>
  <TrackItem><Start>914457600000</Start><End>1117670400000</End></TrackItem>
  <MatchName>AE.Impact_Whip</MatchName>
  <DisplayName>Whip</DisplayName>
</TransitionTrackItem>
<BorderWidth>4</BorderWidth>
<VideoFilterComponent ObjectRef="60"/>
  </VideoTransitionTrackItem>
  <AudioTransitionTrackItem ObjectID="33">
<TransitionTrackItem>
  <TrackItem><Start>914457600000</Start><End>1117670400000</End></TrackItem>
  <MatchName>Custom Fade</MatchName>
  <DisplayName>Custom Fade</DisplayName>
</TransitionTrackItem>
<FadeShapeValue>-31</FadeShapeValue>
  </AudioTransitionTrackItem>
  <VideoComponentChain ObjectID="35">
<ComponentChain><Components><Component Index="0" ObjectRef="40"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="40">
<Component>
  <DisplayName>Lumetri Color</DisplayName>
  <Params>
    <Param ObjectRef="41"/>
    <Param ObjectRef="42"/>
    <Param ObjectRef="43"/>
    <Param ObjectRef="44"/>
    <Param ObjectRef="45"/>
    <Param ObjectRef="46"/>
    <Param ObjectRef="47"/>
  </Params>
</Component>
<MatchName>AE.ADBE Lumetri</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="41"><ParameterID>23</ParameterID><Name> </Name><StartKeyframe>-91445760000000000,true,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="42"><ParameterID>28</ParameterID><Name>Faded Film</Name><StartKeyframe>-91445760000000000,15.,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="43"><ParameterID>31</ParameterID><Name>Saturation</Name><StartKeyframe>-91445760000000000,120.,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="44"><ParameterID>50</ParameterID><Name> </Name><StartKeyframe>-91445760000000000,true,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="45"><ParameterID>51</ParameterID><Name>Amount</Name><StartKeyframe>-91445760000000000,-1.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="46"><ParameterID>68</ParameterID><Name> </Name><StartKeyframe>-91445760000000000,true,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="47"><ParameterID>81</ParameterID><Name>Denoise</Name><StartKeyframe>-91445760000000000,3.,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoFilterComponent ObjectID="60">
<Component>
  <Params>
    <Param ObjectRef="61"/>
  </Params>
</Component>
<MatchName>AE.Impact_Whip</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="61"><ParameterID>10</ParameterID><Name>Direction</Name><StartKeyframe>-91445760000000000,2,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
</PremiereData>"#;
    let path = std::env::temp_dir().join(format!(
        "nle_pr_s2_extras_{}.prproj",
        std::process::id()
    ));
    std::fs::write(&path, xml).unwrap();
    let proj = read_prproj_file(&path).expect("read s2 prproj");
    let _ = std::fs::remove_file(&path);
    let seq = &proj.sequences[0];
    let lum = &seq.video_tracks[0].clips[0].lumetri_effects[0];
    assert_eq!(lum.saturation, Some(120.0));
    assert!(lum.unmapped_controls.iter().any(|s| s == "Creative Faded Film"));
    assert!(lum.unmapped_controls.iter().any(|s| s == "Vignette"));
    assert!(lum.unmapped_controls.iter().any(|s| s == "HSL Secondary"));

    let vtr = &seq.video_tracks[0].transitions[0];
    assert_eq!(vtr.parameters.get("border_width").map(String::as_str), Some("4"));
    assert_eq!(vtr.parameters.get("Direction").map(String::as_str), Some("2"));

    let atr = &seq.audio_tracks[0].transitions[0];
    assert_eq!(atr.parameters.get("fade_shape").map(String::as_str), Some("-31"));
}

#[test]
fn premiere_preserves_native_transitions_non_uniform_width_animation_and_third_party_stabilizer() {
    use nle_core::{
        Clip, ConversionOptions, EffectCategory, EffectInstance, KeyframeInterpolation,
        MotionTransform, Project, Rational, ScalarKeyframe, Sequence, SequenceKind, Track,
        TrackKind, Transition,
    };

    let proj = Project {
        name: "PremiereEdgeFixes".into(),
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
                clips: vec![
                    Clip {
                        id: "c1".into(),
                        name: "Clip1".into(),
                        media_path: "/tmp/a.mov".into(),
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        enabled: true,
                        motion: MotionTransform {
                            scale: 100.0,
                            scale_y: Some(100.0),
                            scale_keyframes: vec![
                                ScalarKeyframe {
                                    time_sec: 0.0,
                                    value: 100.0,
                                    interpolation: KeyframeInterpolation::Linear,
                                },
                                ScalarKeyframe {
                                    time_sec: 2.0,
                                    value: 200.0,
                                    interpolation: KeyframeInterpolation::Linear,
                                },
                            ],
                            ..Default::default()
                        },
                        effects: vec![EffectInstance {
                            id: "fx1".into(),
                            display_name: "Mercalli Stabilizer".into(),
                            match_name: "AE.proDAD.MercalliStabilizer".into(),
                            category: EffectCategory::Stabilization,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: Vec::new(),
                            masks: Vec::new(),
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c2".into(),
                        name: "Clip2".into(),
                        media_path: "/tmp/b.mov".into(),
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        enabled: true,
                        ..Default::default()
                    },
                ],
                transitions: vec![
                    Transition {
                        name: "Zoom Blur".into(),
                        effect_id: "AE.AE_Impact_Zoom_Blur".into(),
                        start_frame: 90,
                        end_frame: 110,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Custom Whip".into(),
                        effect_id: "AE.Impact_Whip".into(),
                        start_frame: 185,
                        end_frame: 200,
                        alignment: "end".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: Default::default(),
        }],
        ..Default::default()
    };

    let out = std::env::temp_dir().join(format!(
        "nle_pr_edge_fixes_{}.prproj",
        std::process::id()
    ));
    crate::write_prproj_file(&proj, &out, &ConversionOptions::default()).expect("write prproj");
    let rt = read_prproj_file(&out).expect("read prproj");
    let _ = std::fs::remove_file(&out);

    let seq = &rt.sequences[0];
    let c1 = &seq.video_tracks[0].clips[0];
    // Non-uniform width-only animation must survive round-trip with scale_y preserved
    assert_eq!(c1.motion.scale_y, Some(100.0));
    assert_eq!(c1.motion.scale_keyframes.len(), 2);
    assert!((c1.motion.scale_keyframes[1].value - 200.0).abs() < 1e-3);

    // Third-party AE.* stabilizer must NOT spawn an unrequested AE.ADBE SubspaceStabilizer
    assert!(
        !c1.effects
            .iter()
            .any(|e| e.match_name.to_ascii_lowercase().contains("subspacestabilizer")),
        "unexpected duplicate Warp Stabilizer: {:?}",
        c1.effects
    );
    assert!(
        c1.effects
            .iter()
            .any(|e| e.match_name == "AE.proDAD.MercalliStabilizer")
    );

    // Native Zoom Blur and custom AE.* transitions must NOT collapse into Cross Dissolve
    let trs = &seq.video_tracks[0].transitions;
    assert_eq!(trs.len(), 2);
    assert_eq!(trs[0].effect_id, "AE.AE_Impact_Zoom_Blur");
    assert_eq!(trs[1].effect_id, "AE.Impact_Whip");
}
