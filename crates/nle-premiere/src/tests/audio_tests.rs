use crate::*;
use nle_core::Rational;

#[test]
fn round_trips_51_surround_track_bus_good_take_and_lumetri_hdr_blur() {
    use nle_core::*;
    use std::collections::BTreeMap;
    let mut meta = BTreeMap::new();
    meta.insert("Good Take".into(), "true".into());
    meta.insert("Comments".into(), "Important comment".into());
    let asset = MediaAsset {
        id: "m51".into(),
        name: "SurroundClip.mkv".into(),
        path: "/Media/SurroundClip.mkv".into(),
        proxy_path: None,
        audio_stream_channels: Vec::new(),
        audio_track_mappings: Vec::new(),
        media_kind: MediaKind::Video,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_50,
        duration_frames: 200,
        source_tc_frame: 0,
        source_tc_string: "00:00:00:00".into(),
        audio_channels: 6,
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
        metadata: meta,
        custom_metadata: BTreeMap::new(),
    };
    let lum = LumetriData {
        display_name: "Resolve Node".into(),
        order: 0,
        blur_radius_rgb: Some([-0.02, -0.02, -0.02]),
        curves: Some(nle_core::ColorCurves {
            red: vec![
                nle_core::ColorCurvePoint { x: 0.0, y: 0.0 },
                nle_core::ColorCurvePoint { x: 1.0, y: 0.9 },
            ],
            ..Default::default()
        }),
        hdr_grade: Some(nle_core::HdrGradeData {
            zones: vec![nle_core::HdrZoneData {
                name: "Global".into(),
                exposure: 0.75,
                temp: Some(0.1),
                tint: None,
                saturation: None,
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let seq = Sequence {
        id: "s51".into(),
        name: "SurroundPr".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_50,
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
            clips: vec![Clip {
                id: "v1".into(),
                name: "SurroundClip.mkv".into(),
                media_id: "m51".into(),
                media_path: "/Media/SurroundClip.mkv".into(),
                media_kind: MediaKind::Video,
                start_frame: 0,
                end_frame: 200,
                source_in_frame: 0,
                source_out_frame: 200,
                source_fps: Rational::FPS_50,
                source_width: 1920,
                source_height: 1080,
                lumetri_effects: vec![lum],
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        audio_tracks: vec![Track {
            index: 1,
            kind: TrackKind::Audio,
            name: "5.1 Bed".into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: 6,
            output_bus_id: Some("bus-51".into()),
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips: vec![Clip {
                id: "a1".into(),
                name: "SurroundClip.mkv".into(),
                media_id: "m51".into(),
                media_path: "/Media/SurroundClip.mkv".into(),
                media_kind: MediaKind::Audio,
                start_frame: 0,
                end_frame: 200,
                source_in_frame: 0,
                source_out_frame: 200,
                source_fps: Rational::FPS_50,
                audio_channel: 1,
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        subtitle_tracks: Vec::new(),
        audio_buses: vec![
            nle_core::AudioBus {
                id: "bus-main".into(),
                name: "MAIN".into(),
                channels: 2,
                is_main: true,
                parent_bus_id: None,
            },
            nle_core::AudioBus {
                id: "bus-51".into(),
                name: "Surround".into(),
                channels: 6,
                is_main: false,
                parent_bus_id: Some("bus-main".into()),
            },
        ],
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    let proj = Project {
        name: "Pr51Test".into(),
        source_format: NleFormat::DaVinciResolve,
        source_path: None,
        color_config: Default::default(),
        scale_to_frame_size: false,
        bins: Vec::new(),
        media_assets: vec![asset],
        sequences: vec![seq],
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    let (xml, _report) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
    let parsed = parse_prproj_xml(&xml, "Pr51Test").expect("parse");
    let a_back = parsed
        .media_assets
        .iter()
        .find(|a| a.path.contains("SurroundClip"))
        .expect("asset");
    assert_eq!(
        a_back.metadata.get("Good Take").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        a_back.metadata.get("Comments").map(String::as_str),
        Some("Important comment")
    );

    let s_back = &parsed.sequences[0];
    assert_eq!(s_back.audio_tracks[0].audio_channels, 6);
    let surr_bus = s_back
        .audio_buses
        .iter()
        .find(|b| b.name == "Surround")
        .expect("Surround submix bus");
    assert_eq!(surr_bus.channels, 6);

    let l_back = &s_back.video_tracks[0].clips[0].lumetri_effects[0];
    assert!((l_back.exposure.expect("hdr global exposure") - 0.75).abs() < 0.05);
    assert!((l_back.sharpen.expect("blur sharpen approximation") - 20.0).abs() < 0.5);
    let c_back = l_back.curves.as_ref().expect("RGB curves round-tripped natively");
    assert_eq!(c_back.red.len(), 2);
    assert!((c_back.red[1].y - 0.9).abs() < 1e-6);
}

#[test]
fn roundtrips_video_orientation_and_mono_track_default_panner() {
    use nle_core::*;
    use std::collections::BTreeMap;
    let mut proj = Project {
        name: "OrientationAndMono".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![
            MediaAsset {
                id: "rot180".into(),
                name: "FaceTrack_Sample.MOV".into(),
                path: "/Media/FaceTrack_Sample.MOV".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_60,
                duration_frames: 300,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 6,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::None,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: Some(180),
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            MediaAsset {
                id: "rot90".into(),
                name: "IMG_0151.MOV".into(),
                path: "/Media/IMG_0151.MOV".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 2160,
                height: 3840,
                frame_rate: Rational::FPS_60,
                duration_frames: 150,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::None,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: Some(90),
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "OrientSeq".into(),
            kind: SequenceKind::Timeline,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_60,
            duration_frames: 200,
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
                clips: vec![
                    Clip {
                        id: "v1".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "rot180".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_60,
                        source_width: 3840,
                        source_height: 2160,
                        ..Default::default()
                    },
                    Clip {
                        id: "v2".into(),
                        name: "IMG_0151.MOV".into(),
                        media_id: "rot90".into(),
                        media_path: "/Media/IMG_0151.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_60,
                        source_width: 2160,
                        source_height: 3840,
                        ..Default::default()
                    },
                ],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: vec![Track {
                index: 0,
                kind: TrackKind::Audio,
                name: "A1".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 1, // Mono track!
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "a1".into(),
                    name: "FaceTrack_Sample.MOV".into(),
                    media_id: "rot180".into(),
                    media_path: "/Media/FaceTrack_Sample.MOV".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_60,
                    audio_channel: 5,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };
    proj.sequences[0].video_tracks[0].clips[1].motion.scale = 56.25;

    let out_path = std::env::temp_dir().join("nle_test_premiere_orient_mono.prproj");
    write_prproj_file(&proj, &out_path, &ConversionOptions::default()).expect("write prproj");

    // Verify raw XML: EXIF orientation 3 (180°) & 6 (90° CW) with coded FrameRect 3840x2160,
    // and NO StereoToStereoPanProcessor with ChannelType 0!
    let gz = std::fs::File::open(&out_path).expect("open");
    let mut dec = flate2::read::GzDecoder::new(gz);
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut dec, &mut xml).expect("gunzip");
    assert!(xml.contains("<OriginalImageOrientationType>3</OriginalImageOrientationType>"));
    assert!(xml.contains("<OriginalImageOrientationType>6</OriginalImageOrientationType>"));
    assert!(
        !xml.contains("StereoToStereoPanProcessor"),
        "Mono track must use MonoToStereoPanProcessor, never StereoToStereoPanProcessor"
    );
    assert!(xml.contains("MonoToStereoPanProcessor"));
    assert!(xml.contains("<ChannelType>0</ChannelType>"));

    let back = read_prproj_file(&out_path).expect("read back prproj");
    let _ = std::fs::remove_file(&out_path);

    let a180 = back
        .media_assets
        .iter()
        .find(|a| a.name == "FaceTrack_Sample.MOV")
        .expect("rot180 asset");
    assert_eq!(a180.rotation_deg, Some(180));
    assert_eq!((a180.width, a180.height), (3840, 2160));

    let a90 = back
        .media_assets
        .iter()
        .find(|a| a.name == "IMG_0151.MOV")
        .expect("rot90 asset");
    assert_eq!(a90.rotation_deg, Some(90));
    assert_eq!((a90.width, a90.height), (2160, 3840));
    let v2_back = &back.sequences[0].video_tracks[0].clips[1];
    assert_eq!((v2_back.source_width, v2_back.source_height), (2160, 3840));
}

#[test]
fn premiere_track_mixer_volume_and_pan_round_trip() {
    use nle_core::{
        AlphaMode, Clip, ConversionOptions, DataLevels, MediaAsset, MediaKind, NleFormat,
        Project, Sequence, SequenceKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;
    let proj = Project {
        name: "TrackMixerTest".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "a1".into(),
            name: "voice.wav".into(),
            path: "/tmp/voice.wav".into(),
            proxy_path: None,
            media_kind: MediaKind::Audio,
            width: 0,
            height: 0,
            frame_rate: Rational::FPS_25,
            duration_frames: 250,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48000,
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
            duration_frames: 100,
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
                audio_channels: 2,
                volume_db: -6.0,
                pan: 40.0,
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "voice.wav".into(),
                    media_id: "a1".into(),
                    media_path: "/tmp/voice.wav".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    ..Default::default()
                }],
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
        "nle_pr_track_mixer_{}.prproj",
        std::process::id()
    ));
    write_prproj_file(&proj, &out, &ConversionOptions::default()).expect("write prproj");
    {
        let gz = std::fs::File::open(&out).expect("open");
        let mut dec = flate2::read::GzDecoder::new(gz);
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut dec, &mut xml).expect("gunzip");
        assert!(
            xml.contains("<CurrentValue>0.300000</CurrentValue>"),
            "pan=+40% R with IsInverted=true must encode 0.300000"
        );
        assert!(xml.contains("<IsInverted>true</IsInverted>"));
    }
    let reread = read_prproj_file(&out).expect("read prproj");
    let _ = std::fs::remove_file(&out);
    let trk = &reread.sequences[0].audio_tracks[0];
    assert!((trk.volume_db - (-6.0)).abs() < 0.05, "got {}", trk.volume_db);
    assert!((trk.pan - 40.0).abs() < 0.5, "got {}", trk.pan);
}

#[test]
fn premiere_mono_track_with_pan_uses_default_pan_processor() {
    use nle_core::{
        AlphaMode, Clip, ConversionOptions, DataLevels, MediaAsset, MediaKind, NleFormat,
        Project, Sequence, SequenceKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;

    let proj = Project {
        name: "MonoPanTest".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "mono.wav".into(),
            path: "/tmp/mono.wav".into(),
            proxy_path: None,
            media_kind: MediaKind::Audio,
            width: 0,
            height: 0,
            frame_rate: Rational::FPS_25,
            duration_frames: 250,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 1,
            audio_sample_rate: 48000,
            audio_stream_channels: vec![1],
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
            duration_frames: 100,
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
                audio_channels: 1,
                volume_db: 0.0,
                pan: -50.0,
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "mono.wav".into(),
                    media_id: "m1".into(),
                    media_path: "/tmp/mono.wav".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    ..Default::default()
                }],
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
        "nle_pr_mono_pan_{}.prproj",
        std::process::id()
    ));
    write_prproj_file(&proj, &out, &ConversionOptions::default()).expect("write prproj");
    let gz = std::fs::File::open(&out).expect("open");
    let mut dec = flate2::read::GzDecoder::new(gz);
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut dec, &mut xml).expect("gunzip");
    let back = read_prproj_file(&out).expect("read back prproj");
    let _ = std::fs::remove_file(&out);

    assert!(
        !xml.contains("StereoToStereoPanProcessor"),
        "Mono track with pan=-50 must never emit StereoToStereoPanProcessor"
    );
    assert!(xml.contains("MonoToStereoPanProcessor"));
    assert!(
        (back.sequences[0].audio_tracks[0].pan - (-50.0)).abs() < 0.1,
        "Mono track pan=-50 should round-trip via MonoToStereoPanProcessor, got {}",
        back.sequences[0].audio_tracks[0].pan
    );
}

#[test]
fn premiere_track_mixer_pan_inverted_signed_percent_and_keyframes() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1" Version="45"><RootProjectItem ObjectURef="root"/></Project>
  <RootProjectItem ObjectUID="root"><ProjectItem><Name>MixerPanModes</Name></ProjectItem></RootProjectItem>
  <Sequence ObjectUID="seq-1" ObjectID="2">
<Name>Main</Name>
<TrackGroups>
  <TrackGroup Index="0"><Second ObjectRef="10"/></TrackGroup>
</TrackGroups>
  </Sequence>
  <AudioTrackGroup ObjectID="10">
<TrackGroup>
  <FrameRate>10160640000</FrameRate>
  <Tracks>
    <Track Index="0" ObjectRef="100"/>
    <Track Index="1" ObjectRef="200"/>
    <Track Index="2" ObjectRef="300"/>
    <Track Index="3" ObjectRef="400"/>
    <Track Index="4" ObjectRef="500"/>
  </Tracks>
</TrackGroup>
  </AudioTrackGroup>

  <!-- Track 1: StereoToStereoPanProcessor IsInverted=true, 0.25 -> +50% R, Volume via Keyframes -->
  <AudioClipTrack ObjectID="100">
<AudioTrack>
  <ComponentOwner><Components ObjectRef="110"/></ComponentOwner>
  <Panner ObjectRef="120"/>
</AudioTrack>
<ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <AudioComponentChain ObjectID="110"><ComponentChain><Components><Component ObjectRef="111"/></Components></ComponentChain></AudioComponentChain>
  <AudioFader ObjectID="111"><AudioComponent><Component><Params><Param ObjectRef="112"/></Params></Component></AudioComponent></AudioFader>
  <AudioComponentParam ObjectID="112">
<Name>Volume</Name>
<StartKeyframe>-91445760000000000,1.0,0,0,0,0,0,0</StartKeyframe>
<Keyframes>0,0.5,0,0,0,0,0,0;254016000000,0.25,0,0,0,0,0,0;</Keyframes>
  </AudioComponentParam>
  <StereoToStereoPanProcessor ObjectID="120"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="121"/></Params></Component></AudioComponent></PanProcessor></StereoToStereoPanProcessor>
  <AudioComponentParam ObjectID="121">
<Name>Balance</Name>
<IsInverted>true</IsInverted>
<StartKeyframe>-91445760000000000,0.25,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 2: StereoToStereoPanProcessor IsInverted=true, 0.75 -> -50% L -->
  <AudioClipTrack ObjectID="200">
<AudioTrack><Panner ObjectRef="220"/></AudioTrack>
<ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <StereoToStereoPanProcessor ObjectID="220"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="221"/></Params></Component></AudioComponent></PanProcessor></StereoToStereoPanProcessor>
  <AudioComponentParam ObjectID="221">
<Name>Balance</Name>
<IsInverted>true</IsInverted>
<StartKeyframe>-91445760000000000,0.75,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 3: Signed [-1, 1] centered track pan (0.0 -> 0.0, NOT -100.0) -->
  <AudioClipTrack ObjectID="300">
<AudioTrack><Panner ObjectRef="320"/></AudioTrack>
<ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <DefaultPanProcessor ObjectID="320"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="321"/></Params></Component></AudioComponent></PanProcessor></DefaultPanProcessor>
  <AudioComponentParam ObjectID="321">
<Name>Pan</Name>
<LowerBound>-1</LowerBound>
<UpperBound>1</UpperBound>
<StartKeyframe>-91445760000000000,0.0,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 4: Percentage [-100, 100] track pan (40.0 -> 40.0, NOT 100.0) -->
  <AudioClipTrack ObjectID="400">
<AudioTrack><Panner ObjectRef="420"/></AudioTrack>
<ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <DefaultPanProcessor ObjectID="420"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="421"/></Params></Component></AudioComponent></PanProcessor></DefaultPanProcessor>
  <AudioComponentParam ObjectID="421">
<Name>Pan</Name>
<UnitsString>%</UnitsString>
<LowerBound>-100</LowerBound>
<UpperBound>100</UpperBound>
<StartKeyframe>-91445760000000000,40.0,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 5: StereoToStereoPanProcessor IsInverted=true via Keyframes (0.0 -> +100% R) -->
  <AudioClipTrack ObjectID="500">
<AudioTrack><Panner ObjectRef="520"/></AudioTrack>
<ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <StereoToStereoPanProcessor ObjectID="520"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="521"/></Params></Component></AudioComponent></PanProcessor></StereoToStereoPanProcessor>
  <AudioComponentParam ObjectID="521">
<Name>Balance</Name>
<IsInverted>true</IsInverted>
<StartKeyframe>-91445760000000000,0.5,0,0,0,0,0,0</StartKeyframe>
<Keyframes>0,0.0,0,0,0,0,0,0;254016000000,1.0,0,0,0,0,0,0;</Keyframes>
  </AudioComponentParam>
</PremiereData>"#;

    let path = std::env::temp_dir().join(format!(
        "nle_pr_track_pan_modes_{}.prproj",
        std::process::id()
    ));
    std::fs::write(&path, xml).unwrap();
    let proj = read_prproj_file(&path).expect("read prproj");
    let _ = std::fs::remove_file(&path);

    let tracks = &proj.sequences[0].audio_tracks;
    assert_eq!(tracks.len(), 5);
    // Track 1: 0.25 inverted -> +50% R; Keyframes Volume 0.5 -> ~ -6.02 dB
    assert!((tracks[0].pan - 50.0).abs() < 1e-3, "got {}", tracks[0].pan);
    assert!(
        (tracks[0].volume_db - (-6.0206)).abs() < 0.05,
        "got {}",
        tracks[0].volume_db
    );
    // Track 2: 0.75 inverted -> -50% L
    assert!((tracks[1].pan - (-50.0)).abs() < 1e-3, "got {}", tracks[1].pan);
    // Track 3: signed [-1, 1] 0.0 -> 0.0 center (not -100)
    assert!(tracks[2].pan.abs() < 1e-3, "got {}", tracks[2].pan);
    // Track 4: percent 40.0 -> 40.0 (not 100)
    assert!((tracks[3].pan - 40.0).abs() < 1e-3, "got {}", tracks[3].pan);
    // Track 5: Keyframes 0.0 inverted -> +100% R
    assert!((tracks[4].pan - 100.0).abs() < 1e-3, "got {}", tracks[4].pan);
}
