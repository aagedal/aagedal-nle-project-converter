use nle_core::{ConversionOptions, NleFormat, ProjectInspection};
use nle_effects::{MappingAction, UserEffectDecisions, analyze_project_effects, apply_effect_decisions};

#[test]
fn full_premiere_to_resolve_and_interchange_pipeline() {
    let dir = std::env::temp_dir().join("aagedal_nle_e2e");
    let _ = std::fs::create_dir_all(&dir);

    let prproj_path = dir.join("demo_studio.prproj");
    let drp_path = dir.join("demo_studio.drp");
    let fcpxml_path = dir.join("demo_studio.fcpxml");
    let otio_path = dir.join("demo_studio.otio");
    let fcp7_path = dir.join("demo_studio.xml");

    // 1. Generate a real gzipped .prproj file and read it directly
    nle_premiere::write_sample_prproj(&prproj_path).expect("write demo .prproj");
    let mut project = nle_premiere::read_prproj_file(&prproj_path).expect("read demo .prproj");

    // Attach standard file metadata + custom third-party project metadata to verify
    // Premiere <-> Resolve transfer AND verify custom metadata does NOT leak into other NLE formats.
    project
        .custom_metadata_schema
        .insert("External.Item.Id".into(), "External Item ID".into());
    project
        .custom_metadata_schema
        .insert("External.Artifact".into(), "External Artifact".into());
    if let Some(asset) = project.media_assets.first_mut() {
        asset
            .metadata
            .insert("Description".into(), "Studio interview A-cam".into());
        asset
            .custom_metadata
            .insert("External.Item.Id".into(), "ext-item-12345".into());
        asset
            .custom_metadata
            .insert("External.Artifact".into(), r#"{"id":"art-99"}"#.into());
    }

    let inspection = ProjectInspection::from_project(&project);
    assert_eq!(inspection.sequences.len(), 1);
    assert_eq!(inspection.bin_count, 2);

    // 2. Analyze effects for DaVinci Resolve target
    let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    // Motion + Lumetri are NativeAutomatic; Warp Stabilizer, Gaussian Blur, Ultra Key, DeNoise are AskUserSuggested; FilmConvert is Unmapped
    assert_eq!(plan.native_auto_count, 2);
    assert_eq!(plan.needs_user_review_count, 4);
    assert_eq!(plan.unmapped_count, 1);

    // 3. Apply user decisions (override Warp Stabilizer to Fusion Planar Tracker, skip FilmConvert)
    let mut decisions = UserEffectDecisions::default();
    decisions.actions.insert(
        "ae.adbe subspacestabilizer".into(),
        MappingAction::MapToEquivalent {
            target_effect_id: "resolve.fusion.planar_tracker".into(),
            target_display_name: "Fusion → Planar Tracker / Camera Lock".into(),
            add_review_marker: true,
        },
    );
    decisions.actions.insert(
        "ae.rubbermonkey.filmconvertnitrate".into(),
        MappingAction::Skip,
    );

    let fx_summary = apply_effect_decisions(&mut project, &plan, &decisions, true);
    // 4 effects mapped with markers (Ultra Key, Warp Stabilizer, Gaussian Blur, DeNoise); FilmConvert skipped
    assert_eq!(fx_summary.markers_injected, 4);

    // 4. Write native DaVinci Resolve .drp
    let opts = ConversionOptions::default();
    let drp_report = nle_resolve::write_drp_file(&project, &drp_path, &opts).expect("write .drp");
    assert_eq!(drp_report.sequences_converted, 1);
    assert_eq!(drp_report.video_clips_converted, 2);
    assert_eq!(drp_report.audio_clips_converted, 1);
    assert_eq!(drp_report.grades_attached, 1);
    assert_eq!(drp_report.bins_created, 2);
    // 1 original Premiere marker + 4 injected effect review markers = 5 markers
    assert_eq!(drp_report.markers_written, 5);

    // 5. Read the generated .drp back (bidirectional proof!) and export to FCPXML, OTIO, and FCP7 XML
    let resolve_project = nle_resolve::read_drp_file(&drp_path).expect("re-read generated .drp");
    assert_eq!(resolve_project.source_format, NleFormat::DaVinciResolve);
    assert_eq!(resolve_project.sequences.len(), 1);
    assert_eq!(resolve_project.sequences[0].video_tracks[0].clips.len(), 2);
    // Verify Lumetri Basic Correction survived Premiere -> Resolve DRX -> Readback
    let clip0_grades = &resolve_project.sequences[0].video_tracks[0].clips[0].lumetri_effects;
    assert_eq!(
        clip0_grades.len(),
        1,
        "expected 1 decoded Resolve primary grade node on clip 1"
    );
    assert!((clip0_grades[0].exposure.unwrap() - 0.45).abs() < 0.01);
    assert!((clip0_grades[0].contrast.unwrap() - 18.0).abs() < 0.05);
    assert!((clip0_grades[0].saturation.unwrap() - 112.0).abs() < 0.05);

    // Verify Premiere Warp Stabilizer activated Resolve Inspector Stabilization on clip 2
    assert!(
        resolve_project.sequences[0].video_tracks[0].clips[1]
            .effects
            .iter()
            .any(|e| e.match_name == "resolve.inspector.stabilization"),
        "expected activated Resolve Inspector Stabilization on clip 2"
    );
    // Verify standard + custom/third-party metadata survived Premiere -> Resolve
    assert!(
        resolve_project.media_assets.iter().any(|a| {
            a.metadata.get("Description").map(String::as_str) == Some("Studio interview A-cam")
                && a.custom_metadata
                    .get("External.Item.Id")
                    .map(String::as_str)
                    == Some("ext-item-12345")
                && a.custom_metadata
                    .get("External.Artifact")
                    .map(String::as_str)
                    == Some(r#"{"id":"art-99"}"#)
        }),
        "expected standard & custom metadata on Resolve media asset"
    );

    let fcp_rep = nle_interchange::write_fcpxml_file(&resolve_project, &fcpxml_path, &opts)
        .expect("write .fcpxml from .drp");
    assert_eq!(fcp_rep.video_clips_converted, 2);

    let otio_rep = nle_interchange::write_otio_file(&resolve_project, &otio_path, &opts)
        .expect("write .otio from .drp");
    assert_eq!(otio_rep.video_clips_converted, 2);

    let xmeml_rep = nle_interchange::write_fcp7_xml_file(&resolve_project, &fcp7_path, &opts)
        .expect("write FCP7 .xml from .drp");
    assert_eq!(xmeml_rep.video_clips_converted, 2);

    // Verify custom/third-party MAM metadata does NOT leak into non-Resolve/Premiere formats
    for other_path in [&fcpxml_path, &otio_path, &fcp7_path] {
        let content = std::fs::read_to_string(other_path).expect("read interchange output");
        assert!(
            !content.contains("External.Item.Id") && !content.contains("ext-item-12345"),
            "custom metadata must not leak into {:?}",
            other_path
        );
    }

    // 6. Native Resolve .drp -> Adobe Premiere Pro .prproj conversion + re-read!
    let back_prproj_path = dir.join("from_resolve.prproj");
    let prproj_opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        ..Default::default()
    };
    let prproj_rep =
        nle_premiere::write_prproj_file(&resolve_project, &back_prproj_path, &prproj_opts)
            .expect("write native .prproj from .drp");
    assert_eq!(prproj_rep.sequences_converted, 1);
    assert_eq!(prproj_rep.video_clips_converted, 2);
    assert_eq!(prproj_rep.audio_clips_converted, 1);
    assert!(prproj_rep.markers_written >= 1);

    let reread_prproj = nle_premiere::read_prproj_file(&back_prproj_path)
        .expect("read back native .prproj generated from .drp");
    assert_eq!(reread_prproj.sequences.len(), 1);
    assert_eq!(reread_prproj.sequences[0].video_tracks[0].clips.len(), 2);
    assert!(!reread_prproj.sequences[0].markers.is_empty());
    // Verify Resolve Inspector Stabilization round-tripped back to Premiere Warp Stabilizer on clip 2
    assert!(
        reread_prproj.sequences[0].video_tracks[0].clips[1]
            .effects
            .iter()
            .any(|e| e.match_name == "AE.ADBE SubspaceStabilizer"),
        "expected Warp Stabilizer attached on round-tripped Premiere clip 2"
    );
    assert!(
        reread_prproj.media_assets.iter().any(|a| {
            a.metadata.get("Description").map(String::as_str) == Some("Studio interview A-cam")
                && a.custom_metadata
                    .get("External.Item.Id")
                    .map(String::as_str)
                    == Some("ext-item-12345")
                && a.custom_metadata
                    .get("External.Artifact")
                    .map(String::as_str)
                    == Some(r#"{"id":"art-99"}"#)
        }),
        "expected standard & custom metadata on round-tripped Premiere media asset"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bidirectional_premiere_resolve_time_remapping_flip_pan_and_pitch() {
    use nle_core::{
        AlphaMode, Clip, ConversionOptions, DataLevels, MediaAsset, MediaKind, MotionTransform,
        NleFormat, Project, Rational, ScalarKeyframe, Sequence, SequenceKind, SpeedKeyframe, Track,
        TrackKind,
    };
    use std::collections::BTreeMap;

    let dir = crate::common::fresh_temp_dir("aagedal_nle_pr_drp_ramp_flip_pan_pitch");

    let source_project = Project {
        name: "BiDirPremiereResolve".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Hero.mov".into(),
            path: "/Media/Hero.mov".into(),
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
            id: "s1".into(),
            name: "MainEdit".into(),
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
                        name: "RampedFlipH.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 150,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 125.0,
                        speed_keyframes: vec![
                            SpeedKeyframe::linear(0.0, 1.0),
                            SpeedKeyframe::linear(2.0, 2.0),
                            SpeedKeyframe::linear(4.0, 6.0),
                        ],
                        motion: MotionTransform {
                            flip_h: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    Clip {
                        id: "v2".into(),
                        name: "FlipV.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 150,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        motion: MotionTransform {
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
                        name: "Dialogue.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        volume_db: -3.5,
                        pan: -35.0,
                        pitch_semitones: 2.0,
                        ..Default::default()
                    },
                    Clip {
                        id: "a2".into(),
                        name: "Whoosh.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 50,
                        end_frame: 150,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        pan: -80.0,
                        pan_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: -80.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 80.0,
                                interpolation: Default::default(),
                            },
                        ],
                        pitch_semitones: -3.5,
                        ..Default::default()
                    },
                ],
                transitions: vec![],
                markers: vec![],
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    // 1. Write initial Premiere Pro .prproj
    let pr1_path = dir.join("step1.prproj");
    nle_premiere::write_prproj_file(
        &source_project,
        &pr1_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write initial .prproj");

    // 2. Read Premiere .prproj -> write DaVinci Resolve .drp
    let parsed_pr1 = nle_premiere::read_prproj_file(&pr1_path).expect("read initial .prproj");
    let drp_path = dir.join("step2.drp");
    nle_resolve::write_drp_file(
        &parsed_pr1,
        &drp_path,
        &ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            ..Default::default()
        },
    )
    .expect("write .drp from .prproj");

    // 3. Read Resolve .drp -> verify all attributes survived PR -> DRP
    let parsed_drp = nle_resolve::read_drp_file(&drp_path).expect("read .drp");
    let drp_seq = &parsed_drp.sequences[0];
    let drp_v1 = &drp_seq.video_tracks[0].clips[0];
    assert!(drp_v1.motion.flip_h && !drp_v1.motion.flip_v);
    assert_eq!(drp_v1.speed_keyframes.len(), 3);
    assert!((drp_v1.speed_keyframes[0].source_sec - 1.0).abs() < 1e-3);
    assert!((drp_v1.speed_keyframes[1].source_sec - 2.0).abs() < 1e-3);
    assert!((drp_v1.speed_keyframes[2].source_sec - 6.0).abs() < 1e-3);
    let drp_v2 = &drp_seq.video_tracks[0].clips[1];
    assert!(!drp_v2.motion.flip_h && drp_v2.motion.flip_v);
    let drp_a1 = &drp_seq.audio_tracks[0].clips[0];
    assert!((drp_a1.pan - (-35.0)).abs() < 1e-3);
    assert!((drp_a1.pitch_semitones - 2.0).abs() < 1e-3);
    let drp_a2 = &drp_seq.audio_tracks[0].clips[1];
    assert_eq!(drp_a2.pan_keyframes.len(), 3);
    assert!((drp_a2.pan_keyframes[0].value - (-80.0)).abs() < 1e-3);
    assert!((drp_a2.pan_keyframes[2].value - 80.0).abs() < 1e-3);
    assert!((drp_a2.pitch_semitones - (-3.5)).abs() < 1e-3);

    // 4. Write back to Premiere Pro .prproj -> re-read and verify DRP -> PR parity!
    let pr2_path = dir.join("step3_back.prproj");
    nle_premiere::write_prproj_file(
        &parsed_drp,
        &pr2_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from .drp");

    let parsed_pr2 = nle_premiere::read_prproj_file(&pr2_path).expect("read round-tripped .prproj");
    let pr2_seq = &parsed_pr2.sequences[0];
    let pr2_v1 = &pr2_seq.video_tracks[0].clips[0];
    assert!(pr2_v1.motion.flip_h && !pr2_v1.motion.flip_v);
    assert!(pr2_v1.effects.is_empty());
    assert_eq!(pr2_v1.speed_keyframes.len(), 3);
    assert!((pr2_v1.speed_keyframes[0].source_sec - 1.0).abs() < 1e-3);
    assert!((pr2_v1.speed_keyframes[1].source_sec - 2.0).abs() < 1e-3);
    assert!((pr2_v1.speed_keyframes[2].source_sec - 6.0).abs() < 1e-3);
    let pr2_v2 = &pr2_seq.video_tracks[0].clips[1];
    assert!(!pr2_v2.motion.flip_h && pr2_v2.motion.flip_v);
    let pr2_a1 = &pr2_seq.audio_tracks[0].clips[0];
    assert!(pr2_a1.effects.is_empty());
    assert!((pr2_a1.volume_db - (-3.5)).abs() < 0.05);
    assert!((pr2_a1.pan - (-35.0)).abs() < 1e-3);
    assert!((pr2_a1.pitch_semitones - 2.0).abs() < 1e-3);
    let pr2_a2 = &pr2_seq.audio_tracks[0].clips[1];
    assert!(pr2_a2.effects.is_empty());
    assert_eq!(pr2_a2.pan_keyframes.len(), 3);
    assert!((pr2_a2.pan_keyframes[0].value - (-80.0)).abs() < 1e-3);
    assert!((pr2_a2.pan_keyframes[1].value - 0.0).abs() < 1e-3);
    assert!((pr2_a2.pan_keyframes[2].value - 80.0).abs() < 1e-3);
    assert!((pr2_a2.pitch_semitones - (-3.5)).abs() < 1e-3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn premiere_renamed_clip_name_maps_to_resolve_clip_name_not_file_name() {
    let dir = std::env::temp_dir().join(format!(
        "aagedal_nle_pr_to_resolve_clip_name_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Build a Premiere project where the user renamed clips in the Project Panel ("Name")
    // so they no longer match the disk File Name.
    let pr_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
    <Node Version="1"/>
  </Project>
  <ClipProjectItem ObjectID="cpi-1">
    <ProjectItem><Name>Interview Host Wide</Name></ProjectItem>
    <MasterClip ObjectURef="mc-1"/>
  </ClipProjectItem>
  <ClipProjectItem ObjectID="cpi-2">
    <ProjectItem><Name>Lav Mic Dialogue</Name></ProjectItem>
    <MasterClip ObjectURef="mc-2"/>
  </ClipProjectItem>
  <VideoStream ObjectID="vs-1"><FrameRect>0,0,1920,1080</FrameRect></VideoStream>
  <Media ObjectUID="media-1">
    <FilePath>/Media/Cards/A001C004.MXF</FilePath>
    <Title>A001C004.MXF</Title>
    <VideoStream ObjectRef="vs-1"/>
  </Media>
  <VideoClipSource ObjectID="src-1">
    <MediaSource><Media ObjectURef="media-1"/></MediaSource>
  </VideoClipSource>
  <VideoClip ObjectID="vc-1">
    <Clip><Source ObjectRef="src-1"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </VideoClip>
  <MasterClip ObjectUID="mc-1">
    <Name>Interview Host Wide</Name>
    <Clips><Clip ObjectRef="vc-1"/></Clips>
  </MasterClip>

  <Media ObjectUID="media-2">
    <FilePath>/Media/Sound/T008.WAV</FilePath>
    <Title>T008.WAV</Title>
  </Media>
  <AudioClipSource ObjectID="src-2">
    <MediaSource><Media ObjectURef="media-2"/></MediaSource>
  </AudioClipSource>
  <AudioClip ObjectID="ac-1">
    <Clip><Source ObjectRef="src-2"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </AudioClip>
  <MasterClip ObjectUID="mc-2">
    <Name>Lav Mic Dialogue</Name>
    <Clips><Clip ObjectRef="ac-1"/></Clips>
  </MasterClip>

  <SubClip ObjectID="sub-1">
    <Name>Interview Host Wide</Name>
    <MasterClip ObjectURef="mc-1"/>
    <Clip ObjectRef="vc-1"/>
  </SubClip>
  <SubClip ObjectID="sub-2">
    <Name>Lav Mic Dialogue</Name>
    <MasterClip ObjectURef="mc-2"/>
    <Clip ObjectRef="ac-1"/>
  </SubClip>
  <VideoClipTrackItem ObjectID="vti-1">
    <TrackItem><Start>0</Start><End>254016000000</End></TrackItem>
    <SubClip ObjectRef="sub-1"/>
  </VideoClipTrackItem>
  <AudioClipTrackItem ObjectID="ati-1">
    <TrackItem><Start>0</Start><End>254016000000</End></TrackItem>
    <SubClip ObjectRef="sub-2"/>
  </AudioClipTrackItem>
  <VideoClipTrack ObjectID="vt-1">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="vti-1"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="at-1">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="ati-1"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <VideoTrackGroup ObjectID="vtg-1">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="vt-1"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="atg-1">
    <TrackGroup><Tracks><Track ObjectRef="at-1"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <Sequence ObjectID="seq-1" ObjectUID="seq-uid-1">
    <Name>Renamed Clips Edit</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="vtg-1"/></TrackGroup>
      <TrackGroup><Second ObjectRef="atg-1"/></TrackGroup>
    </TrackGroups>
  </Sequence>
</PremiereData>"#;

    let pr_proj = nle_premiere::parse_prproj_xml(pr_xml, "RenamedTest").expect("parse prproj");
    let drp_path = dir.join("renamed.drp");
    nle_resolve::write_drp_file(&pr_proj, &drp_path, &ConversionOptions::default())
        .expect("write drp");

    let drp_back = nle_resolve::read_drp_file(&drp_path).expect("read drp");
    let vid_asset = drp_back
        .media_assets
        .iter()
        .find(|a| a.path.ends_with("A001C004.MXF"))
        .expect("video asset in resolve");
    assert_eq!(vid_asset.name, "Interview Host Wide");
    assert_eq!(vid_asset.path, "/Media/Cards/A001C004.MXF");

    let aud_asset = drp_back
        .media_assets
        .iter()
        .find(|a| a.path.ends_with("T008.WAV"))
        .expect("audio asset in resolve");
    assert_eq!(aud_asset.name, "Lav Mic Dialogue");
    assert_eq!(aud_asset.path, "/Media/Sound/T008.WAV");

    let _ = std::fs::remove_dir_all(&dir);
}
