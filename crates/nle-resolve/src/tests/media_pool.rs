use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn native_codec_metadata_avoids_h264_aac_placeholder_leak() {
    let project = Project {
        name: "Codec Metadata Test".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            MediaAsset {
                id: "m-prores".into(),
                name: "Interview_ProRes422HQ.mov".into(),
                path: "/Media/Interview_ProRes422HQ.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_25,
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
            },
            MediaAsset {
                id: "m-mxf".into(),
                name: "A001C002.mxf".into(),
                path: "/Media/A001C002.mxf".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 4,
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
                id: "m-mp3".into(),
                name: "Music_Bed.mp3".into(),
                path: "/Media/Music_Bed.mp3".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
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
                id: "m-flac".into(),
                name: "Score_Master.flac".into(),
                path: "/Media/Score_Master.flac".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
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
        ],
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
                    name: "Interview_ProRes422HQ.mov".into(),
                    media_id: "m-prores".into(),
                    media_path: "/Media/Interview_ProRes422HQ.mov".into(),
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
                    source_width: 3840,
                    source_height: 2160,
                    speed_percent: 100.0,
                    reversed: false,
                    speed_keyframes: vec![
                        SpeedKeyframe::linear(0.0, 0.0),
                        SpeedKeyframe::linear(2.0, 1.0),
                        SpeedKeyframe::linear(4.0, 5.0),
                    ],
                    retime_interpolation: RetimeInterpolation::FrameBlending,
                    enabled: true,
                    audio_channel: 0,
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
                    id: "a-ch3".into(),
                    name: "Score_Master.flac".into(),
                    media_id: "m-flac".into(),
                    media_path: "/Media/Score_Master.flac".into(),
                    media_kind: MediaKind::Audio,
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
                    source_width: 0,
                    source_height: 0,
                    speed_percent: 100.0,
                    reversed: false,
                    speed_keyframes: vec![],
                    retime_interpolation: RetimeInterpolation::Default,
                    enabled: true,
                    audio_channel: 3,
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
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_codec_ramp_test.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

    let reread = read_drp_file(&out_path).expect("re-read .drp");
    let prores = reread
        .media_assets
        .iter()
        .find(|a| a.name.contains("ProRes"))
        .unwrap();
    assert_eq!(prores.video_codec.as_deref(), Some("apch"));
    assert_eq!(prores.audio_codec.as_deref(), Some("Linear PCM"));

    let mxf = reread
        .media_assets
        .iter()
        .find(|a| a.name.ends_with(".mxf"))
        .unwrap();
    assert_eq!(
        mxf.video_codec, None,
        "MXF must not inherit placeholder avc1"
    );
    assert_eq!(mxf.audio_codec.as_deref(), Some("Linear PCM"));
    assert_eq!(mxf.audio_channels, 4);

    let mp3 = reread
        .media_assets
        .iter()
        .find(|a| a.name.ends_with(".mp3"))
        .unwrap();
    assert_eq!(mp3.audio_codec.as_deref(), Some("MP3"));
    assert_eq!(mp3.audio_sample_rate, 44_100);

    let flac = reread
        .media_assets
        .iter()
        .find(|a| a.name.ends_with(".flac"))
        .unwrap();
    assert_eq!(flac.audio_codec.as_deref(), Some("FLAC"));
    assert_eq!(flac.audio_channels, 1);

    // Multi-point speed ramp + FrameBlending + VirtualAudioTrackBA channel 3 roundtrip
    let vclip = &reread.sequences[0].video_tracks[0].clips[0];
    assert_eq!(vclip.speed_keyframes.len(), 3);
    assert!((vclip.speed_keyframes[1].timeline_sec - 2.0).abs() < 1e-6);
    assert!((vclip.speed_keyframes[1].source_sec - 1.0).abs() < 1e-6);
    assert_eq!(
        vclip.retime_interpolation,
        RetimeInterpolation::FrameBlending
    );

    let aclip = &reread.sequences[0].audio_tracks[0].clips[0];
    assert_eq!(aclip.audio_channel, 3);

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn roundtrips_clip_attributes_data_levels_and_alpha_mode() {
    let mk_asset = |id: &str,
                    name: &str,
                    path: &str,
                    alpha: AlphaMode,
                    levels: DataLevels,
                    cs: Option<&str>| MediaAsset {
        id: id.into(),
        name: name.into(),
        path: path.into(),
        proxy_path: None,
        audio_stream_channels: Vec::new(),
        audio_track_mappings: Vec::new(),
        media_kind: MediaKind::Video,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        source_tc_frame: 0,
        source_tc_string: "00:00:00:00".into(),
        audio_channels: 2,
        audio_sample_rate: 48_000,
        color_space: cs.map(ToString::to_string),
        video_codec: Some("ap4h".into()),
        audio_codec: Some("Linear PCM".into()),
        alpha_mode: alpha,
        data_levels: levels,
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

    let project = Project {
        name: "ClipAttrsRoundtrip".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            mk_asset(
                "m1",
                "FullStraightPQ.mov",
                "/Media/FullStraightPQ.mov",
                AlphaMode::Straight,
                DataLevels::Full,
                Some("Rec. 2100 PQ"),
            ),
            mk_asset(
                "m2",
                "VideoPremul.mov",
                "/Media/VideoPremul.mov",
                AlphaMode::Premultiplied,
                DataLevels::Video,
                None,
            ),
            mk_asset(
                "m3",
                "AutoNone.mov",
                "/Media/AutoNone.mov",
                AlphaMode::None,
                DataLevels::Auto,
                None,
            ),
        ],
        sequences: vec![Sequence {
            id: "seq-1".into(),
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
                    name: "FullStraightPQ.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/FullStraightPQ.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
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
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_clip_attrs_roundtrip.drp");
    write_drp_file(&project, &out_path, &ConversionOptions::default()).expect("write .drp");

    let reread = read_drp_file(&out_path).expect("re-read .drp");
    let a1 = reread
        .media_assets
        .iter()
        .find(|a| a.name == "FullStraightPQ.mov")
        .expect("m1");
    assert_eq!(a1.alpha_mode, AlphaMode::Straight);
    assert_eq!(a1.data_levels, DataLevels::Full);

    let a2 = reread
        .media_assets
        .iter()
        .find(|a| a.name == "VideoPremul.mov")
        .expect("m2");
    assert_eq!(a2.alpha_mode, AlphaMode::Premultiplied);
    assert_eq!(a2.data_levels, DataLevels::Video);

    let a3 = reread
        .media_assets
        .iter()
        .find(|a| a.name == "AutoNone.mov")
        .expect("m3");
    assert_eq!(a3.alpha_mode, AlphaMode::Default);
    assert_eq!(a3.data_levels, DataLevels::Auto);

    let _ = std::fs::remove_file(&out_path);
}


#[test]
fn encodes_and_decodes_resolve21_proxy_fields_blob_with_qvariant_lists() {
    let orig_path = "/Users/test/Movies/TestVideo/IMG_0151.MOV".to_string();
    let proj = Project {
        name: "Resolve21ProxyTest".into(),
        source_format: NleFormat::PremierePro,
        source_path: None,
        color_config: ColorConfig::default(),
        scale_to_frame_size: true,
        bins: Vec::new(),
        media_assets: vec![MediaAsset {
            id: "a1".into(),
            name: "IMG_0151.MOV".into(),
            path: orig_path.clone(),
            proxy_path: Some(
                "/Users/test/Movies/ProxyMedia/Users/test/Movies/TestVideo/IMG_0151.mov".into(),
            ),
            media_kind: MediaKind::Video,
            width: 2160,
            height: 3840,
            frame_rate: Rational::new(60, 1),
            duration_frames: 600,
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
            name: "Seq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            start_tc_frame: 0,
            duration_frames: 250,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
                enabled: true,
                muted: false,
                solo: false,
                locked: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "IMG_0151.MOV".into(),
                    media_id: "a1".into(),
                    media_path: orig_path.clone(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 250,
                    source_in_frame: 0,
                    source_out_frame: 300,
                    source_fps: Rational::new(60, 1),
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
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_proxy_f2_{}.drp",
        uuid::Uuid::new_v4()
    ));
    write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");

    // Verify the emitted Sm2MpVideoClip/FieldsBlob.f2 contains full Resolve 21.2 VIDEO_INFO + AUDIO_TRACKS_EXTENTS + AUDIO_INFO_VEC
    let zip_file = std::fs::File::open(&out).expect("open drp");
    let mut archive = zip::ZipArchive::new(zip_file).expect("zip");
    let mut mp_xml = String::new();
    std::io::Read::read_to_string(
        &mut archive.by_name("MediaPool/Master/MpFolder.xml").unwrap(),
        &mut mp_xml,
    )
    .unwrap();
    let clip_pos = mp_xml.find("<Sm2MpVideoClip").expect("Sm2MpVideoClip");
    let fb_start = mp_xml[clip_pos..]
        .find("<FieldsBlob>")
        .expect("FieldsBlob start")
        + clip_pos
        + "<FieldsBlob>".len();
    let fb_end = mp_xml[fb_start..]
        .find("</FieldsBlob>")
        .expect("FieldsBlob end")
        + fb_start;
    let fb_hex = mp_xml[fb_start..fb_end].trim();
    let fb_raw = binary::decode_wrapper_hex(fb_hex).expect("decode wrapper");
    let fb_pb = binary::decode_protobuf(&fb_raw).expect("decode pb");
    let f2_bytes = fb_pb
        .iter()
        .find_map(|f| match (f.number, &f.value) {
            (2, binary::ProtoValue::Bytes(b)) => Some(b.as_slice()),
            _ => None,
        })
        .expect("FieldsBlob.f2");
    let outer_kd = binary::decode_keyed_fields(f2_bytes).expect("decode outer_kd with qtype=9");
    let keys: Vec<&str> = outer_kd.iter().map(|(k, _, _)| k.as_str()).collect();
    assert!(keys.contains(&"VIDEO_INFO"), "missing VIDEO_INFO: {keys:?}");
    assert!(
        keys.contains(&"AUDIO_TRACKS_EXTENTS"),
        "missing AUDIO_TRACKS_EXTENTS: {keys:?}"
    );
    assert!(
        keys.contains(&"AUDIO_INFO_VEC"),
        "missing AUDIO_INFO_VEC: {keys:?}"
    );
    let vi_bytes = &outer_kd
        .iter()
        .find(|(k, _, _)| k == "VIDEO_INFO")
        .unwrap()
        .2;
    let vi_kd = binary::decode_keyed_fields(vi_bytes).expect("decode VIDEO_INFO");
    let db_type = vi_kd
        .iter()
        .find(|(k, _, _)| k == "DbType")
        .map(|(_, _, v)| binary::decode_utf16be(v).unwrap());
    assert_eq!(db_type.as_deref(), Some("BtVideoInfo"));

    // Verify proxy VIDEO_INFO.Clip carries container demuxer (f18=16384 for MOV/MP4) and Time.StartFrame == 0
    let proxy_clip_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Clip").unwrap().2;
    let proxy_clip_raw = binary::decode_wrapper_bytes(proxy_clip_bytes).unwrap();
    let proxy_clip_pb = binary::decode_protobuf(&proxy_clip_raw).unwrap();
    let f18 = proxy_clip_pb.iter().find_map(|f| match (f.number, &f.value) {
        (18, binary::ProtoValue::Varint(v)) => Some(*v),
        _ => None,
    });
    assert_eq!(f18, Some(16384), "MOV/MP4 proxy must set demuxer f18=16384");
    let time_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Time").unwrap().2;
    let time_kd = binary::decode_keyed_fields(time_bytes).unwrap();
    let start_frame_bytes = &time_kd.iter().find(|(k, _, _)| k == "StartFrame").unwrap().2;
    assert_eq!(
        i32::from_be_bytes(start_frame_bytes.as_slice().try_into().unwrap()),
        0,
        "proxy BtVideoTime.StartFrame must be 0"
    );

    // Verify reader roundtrips proxy_path even with qtype=9 QVariantList entries present
    let back = read_drp_file(&out).expect("read back drp");
    let _ = std::fs::remove_file(&out);
    let a_back = back
        .media_assets
        .iter()
        .find(|a| a.path == orig_path)
        .expect("roundtripped asset");
    assert_eq!(
        a_back.proxy_path.as_deref(),
        Some("/Users/test/Movies/ProxyMedia/Users/test/Movies/TestVideo/IMG_0151.mov")
    );
}


#[test]
fn resolves_mp4_and_ts_proxy_demuxers_and_anamorphic_sd_scale_roundtrip() {
    let orig_path = "/Volumes/Offline/Media/clip.mxf".to_string();
    let ts_proxy = "/Users/test/Movies/Proxy Media/clip-proxy.ts".to_string();
    let sd_path = "/Users/test/Movies/Proxy Media/sd_pal_wide.mov".to_string();
    let par_16_9: f64 = 1024.0 / 702.0; // PAL 16:9 widescreen PAR
    let fit_sd = (1920.0_f64 / (720.0 * par_16_9)).min(1080.0 / 576.0);

    let proj = Project {
        name: "ProxyAndAnamorphicSD".into(),
        source_format: NleFormat::PremierePro,
        source_path: None,
        color_config: ColorConfig::default(),
        scale_to_frame_size: false,
        bins: Vec::new(),
        media_assets: vec![
            MediaAsset {
                id: "a-ts".into(),
                name: "B005.MXF".into(),
                path: orig_path.clone(),
                proxy_path: Some(ts_proxy.clone()),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
                source_tc_frame: 90_000, // 01:00:00:00 — StartFrame must still be 0!
                source_tc_string: "01:00:00:00".into(),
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
            },
            MediaAsset {
                id: "a-sd".into(),
                name: "sd_pal_wide.mov".into(),
                path: sd_path.clone(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 720,
                height: 576,
                frame_rate: Rational::FPS_25,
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
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: Some(par_16_9),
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
                        id: "c-ts".into(),
                        name: "B005.MXF".into(),
                        media_id: "a-ts".into(),
                        media_path: orig_path.clone(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        ..Default::default()
                    },
                    Clip {
                        id: "c-sd".into(),
                        name: "sd_pal_wide.mov".into(),
                        media_id: "a-sd".into(),
                        media_path: sd_path.clone(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 720,
                        source_height: 576,
                        motion: MotionTransform {
                            // Equivalent to Premiere ScaleToFramePolicy=1 + Motion Scale 104%
                            scale: 104.0 * fit_sd,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                ],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_proxy_ts_sd_{}.drp",
        uuid::Uuid::new_v4()
    ));
    write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");

    // Inspect TS proxy FieldsBlob.f2 for f5="HDMV", f18=16398, StartFrame=0, Timecode="01:00:00:00"
    let zip_file = std::fs::File::open(&out).expect("open drp");
    let mut archive = zip::ZipArchive::new(zip_file).expect("zip");
    let mut mp_xml = String::new();
    std::io::Read::read_to_string(
        &mut archive.by_name("MediaPool/Master/MpFolder.xml").unwrap(),
        &mut mp_xml,
    )
    .unwrap();
    let mut checked_ts = false;
    let mut search_from = 0usize;
    while let Some(rel) = mp_xml[search_from..].find("<Sm2MpVideoClip") {
        let start = search_from + rel;
        let end = mp_xml[start..].find("</Sm2MpVideoClip>").unwrap() + start;
        let chunk = &mp_xml[start..end];
        if chunk.contains("clip.mxf") {
            let fb_s = chunk.find("<FieldsBlob>").unwrap() + "<FieldsBlob>".len();
            let fb_e = chunk[fb_s..].find("</FieldsBlob>").unwrap() + fb_s;
            let fb_raw = binary::decode_wrapper_hex(chunk[fb_s..fb_e].trim()).unwrap();
            let fb_pb = binary::decode_protobuf(&fb_raw).unwrap();
            let f2 = fb_pb
                .iter()
                .find_map(|f| match (f.number, &f.value) {
                    (2, binary::ProtoValue::Bytes(b)) => Some(b.as_slice()),
                    _ => None,
                })
                .unwrap();
            let outer_kd = binary::decode_keyed_fields(f2).unwrap();
            let vi_bytes = &outer_kd.iter().find(|(k, _, _)| k == "VIDEO_INFO").unwrap().2;
            let vi_kd = binary::decode_keyed_fields(vi_bytes).unwrap();
            let clip_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Clip").unwrap().2;
            let clip_pb =
                binary::decode_protobuf(&binary::decode_wrapper_bytes(clip_bytes).unwrap())
                    .unwrap();
            let f5 = clip_pb.iter().find_map(|f| match (f.number, &f.value) {
                (5, binary::ProtoValue::Bytes(b)) => Some(String::from_utf8_lossy(b).into_owned()),
                _ => None,
            });
            let f18 = clip_pb.iter().find_map(|f| match (f.number, &f.value) {
                (18, binary::ProtoValue::Varint(v)) => Some(*v),
                _ => None,
            });
            assert_eq!(f5.as_deref(), Some("HDMV"));
            assert_eq!(f18, Some(16398));

            let time_bytes = &vi_kd.iter().find(|(k, _, _)| k == "Time").unwrap().2;
            let time_kd = binary::decode_keyed_fields(time_bytes).unwrap();
            let sf = &time_kd.iter().find(|(k, _, _)| k == "StartFrame").unwrap().2;
            assert_eq!(i32::from_be_bytes(sf.as_slice().try_into().unwrap()), 0);
            let tc = time_kd
                .iter()
                .find(|(k, _, _)| k == "Timecode")
                .map(|(_, _, v)| binary::decode_utf16be(v).unwrap());
            assert_eq!(tc.as_deref(), Some("01:00:00:00"));
            checked_ts = true;
        }
        search_from = end;
    }
    assert!(checked_ts, "expected to verify TS proxy clip");

    // Verify SD PAL 16:9 clip roundtrips PAR and fitted scale accurately (not shrunk to 0.55x!)
    let back = read_drp_file(&out).expect("read back drp");
    let _ = std::fs::remove_file(&out);
    let sd_asset = back
        .media_assets
        .iter()
        .find(|a| a.path == sd_path)
        .expect("sd asset");
    assert!(
        (sd_asset.pixel_aspect_ratio.unwrap() - par_16_9).abs() < 1e-3,
        "expected PAR ~1.4587, got {:?}",
        sd_asset.pixel_aspect_ratio
    );
    let sd_clip = &back.sequences[0].video_tracks[0].clips[1];
    assert!(
        (sd_clip.motion.scale - 104.0 * fit_sd).abs() < 0.2,
        "expected canonical scale ~{}, got {}",
        104.0 * fit_sd,
        sd_clip.motion.scale
    );
}


#[test]
fn writer_skips_solid_color_and_falls_back_to_matched_asset_path() {
    let fps = Rational::FPS_25;
    let asset = MediaAsset {
        id: "asset-1".into(),
        name: "ShotA.mov".into(),
        path: "/Volumes/Media/ShotA.mov".into(),
        proxy_path: None,
        media_kind: MediaKind::Video,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 200,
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
    };
    let seq = Sequence {
        id: "seq-solid-path".into(),
        name: "SolidAndPath".into(),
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
            clips: vec![
                Clip {
                    id: "c-solid".into(),
                    name: "Red Matte".into(),
                    source_kind: ClipSourceKind::SolidColor,
                    solid_color: Some(nle_core::SolidColorData {
                        color_rgb: [0xAD, 0x1A, 0x1A],
                        alpha: 1.0,
                    }),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
                    ..Default::default()
                },
                Clip {
                    id: "c-media-by-id".into(),
                    name: "ShotA.mov".into(),
                    media_id: "asset-1".into(),
                    media_path: String::new(), // empty: must fall back to matched_asset.path
                    source_kind: ClipSourceKind::Media,
                    media_kind: MediaKind::Video,
                    start_frame: 50,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
                    ..Default::default()
                },
            ],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    let proj = Project {
        name: "SolidAndPathFallback".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![asset],
        sequences: vec![seq],
        ..Project::default()
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_solid_and_path_{}.drp",
        std::process::id()
    ));
    let rep = write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");
    assert!(
        !rep.messages
            .iter()
            .any(|m| m.code == "SOLID_COLOR_UNSUPPORTED"),
        "SolidColor should now synthesize a native Resolve Solid Color generator"
    );
    let rt = read_drp_file(&out).expect("read drp");
    let _ = std::fs::remove_file(&out);

    assert!(
        !rt.media_assets.iter().any(|a| a.path.contains("Red Matte")),
        "SolidColor must not create bogus MediaPool asset"
    );
    assert_eq!(rt.sequences[0].video_tracks[0].clips.len(), 2);
    let rt_solid = &rt.sequences[0].video_tracks[0].clips[0];
    assert_eq!(rt_solid.source_kind, ClipSourceKind::SolidColor);
    assert_eq!(
        rt_solid.solid_color.map(|c| c.color_rgb),
        Some([0xAD, 0x1A, 0x1A])
    );
    assert_eq!(
        rt.sequences[0].video_tracks[0].clips[1].media_path,
        "/Volumes/Media/ShotA.mov"
    );
}

