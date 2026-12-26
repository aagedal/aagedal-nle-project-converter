use crate::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn round_trips_51_surround_flexbus_proxies_good_take_and_advanced_grade() {
    let mut meta = BTreeMap::new();
    meta.insert("Good Take".into(), "true".into());
    meta.insert("Comments".into(), "Important comment".into());
    let mut custom = BTreeMap::new();
    custom.insert("External.Item.Id".into(), "item-123".into());

    let asset = MediaAsset {
        id: "a1".into(),
        name: "Custom Display Clip".into(),
        path: "/Media/Interstellar_2014_copy.mkv".into(),
        proxy_path: Some("/Media/Proxies/Interstellar_proxy.ts".into()),
        audio_stream_channels: Vec::new(),
        audio_track_mappings: vec![
            nle_core::AudioTrackMapping {
                channels: 6,
                source_channels: vec![(6, 1), (6, 2), (6, 3), (6, 4), (6, 5), (6, 6)],
                enabled: true,
            },
            nle_core::AudioTrackMapping {
                channels: 1,
                source_channels: vec![(2, 1)],
                enabled: false,
            },
        ],
        media_kind: MediaKind::Video,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_50,
        duration_frames: 500,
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
        custom_metadata: custom,
    };

    let adv_grade = LumetriData {
        display_name: "Advanced Grade".into(),
        order: 0,
        hue: Some(18.0),
        blur_radius_rgb: Some([-0.02, -0.02, -0.02]),
        curves: Some(nle_core::ColorCurves {
            red: vec![
                nle_core::ColorCurvePoint { x: 0.0, y: 0.0 },
                nle_core::ColorCurvePoint { x: 0.5, y: 0.62 },
                nle_core::ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            green: vec![],
            blue: vec![],
            luma: vec![
                nle_core::ColorCurvePoint { x: 0.0, y: 0.05 },
                nle_core::ColorCurvePoint { x: 1.0, y: 0.95 },
            ],
        }),
        hdr_grade: Some(nle_core::HdrGradeData {
            contrast: Some(1.05),
            pivot: Some(2.5),
            saturation: Some(0.3),
            zones: vec![nle_core::HdrZoneData {
                name: "Global".into(),
                exposure: 0.4,
                temp: Some(0.15),
                tint: Some(-0.05),
                saturation: Some(1.1),
            }],
        }),
        color_slice: Some(nle_core::ColorSliceData {
            globals: [-0.12, 0.82, 0.68, 1.0, 0.54, -0.12],
            slices: vec![nle_core::ColorSliceEntry {
                density: 0.2,
                saturation: 0.35,
                hue: -0.1,
            }],
            tail_bytes: vec![1, 2, 3, 4],
        }),
        ..Default::default()
    };

    let seq = Sequence {
        id: "s1".into(),
        name: "SurroundSeq".into(),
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
                name: "Custom Display Clip".into(),
                media_id: "a1".into(),
                media_path: "/Media/Interstellar_2014_copy.mkv".into(),
                media_kind: MediaKind::Video,
                start_frame: 0,
                end_frame: 200,
                source_in_frame: 0,
                source_out_frame: 200,
                source_fps: Rational::FPS_50,
                source_width: 1920,
                source_height: 1080,
                lumetri_effects: vec![adv_grade],
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        audio_tracks: vec![
            Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "SurroundTrack".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 6,
                output_bus_id: Some("b-main".into()),
                extra_output_bus_ids: vec!["b-51".into()],
                send_bus_ids: vec!["b-51".into()],
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "ac1".into(),
                    name: "Custom Display Clip".into(),
                    media_id: "a1".into(),
                    media_path: "/Media/Interstellar_2014_copy.mkv".into(),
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
            },
        ],
        subtitle_tracks: Vec::new(),
        audio_buses: vec![
            nle_core::AudioBus {
                id: "b-main".into(),
                name: "MAIN".into(),
                channels: 2,
                is_main: true,
                parent_bus_id: None,
            },
            nle_core::AudioBus {
                id: "b-51".into(),
                name: "Surround".into(),
                channels: 6,
                is_main: true,
                parent_bus_id: None,
            },
        ],
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let proj = Project {
        name: "SurroundRoundTrip".into(),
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

    let tmp = std::env::temp_dir().join(format!(
        "nle_resolve_51_grade_rt_{}.drp",
        uuid::Uuid::new_v4()
    ));
    write_drp_file(&proj, &tmp, &ConversionOptions::default()).expect("write drp");
    let back = read_drp_file(&tmp).expect("read drp");
    let _ = std::fs::remove_file(&tmp);

    let a_back = back
        .media_assets
        .iter()
        .find(|a| a.path.contains("Interstellar"))
        .expect("asset");
    assert_eq!(a_back.name, "Custom Display Clip");
    assert_eq!(
        a_back.proxy_path.as_deref(),
        Some("/Media/Proxies/Interstellar_proxy.ts")
    );
    assert_eq!(a_back.audio_channels, 6);
    assert_eq!(a_back.audio_track_mappings.len(), 2);
    assert!(a_back.audio_track_mappings[0].enabled);
    assert_eq!(a_back.audio_track_mappings[0].channels, 6);
    assert!(!a_back.audio_track_mappings[1].enabled);
    assert_eq!(
        a_back.metadata.get("Good Take").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        a_back.metadata.get("Comments").map(String::as_str),
        Some("Important comment")
    );
    assert_eq!(
        a_back.custom_metadata.get("External.Item.Id").map(String::as_str),
        Some("item-123")
    );

    let s_back = &back.sequences[0];
    assert_eq!(s_back.audio_buses.len(), 2);
    let surr_bus = s_back
        .audio_buses
        .iter()
        .find(|b| b.name == "Surround")
        .expect("Surround bus");
    assert_eq!(surr_bus.channels, 6);
    let a_tr = &s_back.audio_tracks[0];
    assert_eq!(a_tr.audio_channels, 6);
    assert_eq!(a_tr.extra_output_bus_ids, vec![surr_bus.id.clone()]);
    assert_eq!(a_tr.send_bus_ids, vec![surr_bus.id.clone()]);

    let g_back = &s_back.video_tracks[0].clips[0].lumetri_effects[0];
    assert!((g_back.hue.expect("hue") - 18.0).abs() < 0.05);
    let blur = g_back.blur_radius_rgb.expect("blur");
    assert!((blur[0] - (-0.02)).abs() < 1e-4);
    let curves = g_back.curves.as_ref().expect("curves");
    assert_eq!(curves.red.len(), 3);
    assert!((curves.red[1].y - 0.62).abs() < 0.005);
    let hdr = g_back.hdr_grade.as_ref().expect("hdr");
    assert_eq!(hdr.zones.len(), 1);
    assert_eq!(hdr.zones[0].name, "Global");
    assert!((hdr.zones[0].exposure - 0.4).abs() < 1e-4);
    let cs = g_back.color_slice.as_ref().expect("color_slice");
    assert_eq!(cs.slices.len(), 1);
    assert!((cs.slices[0].saturation - 0.35).abs() < 1e-4);
    assert_eq!(cs.tail_bytes, vec![1, 2, 3, 4]);
}


#[test]
fn sets_playback_frame_rate_stereo_channel_layout_and_valid_fairlight_buses() {
    let project = Project {
        name: "Broadcast_50p_Audio_Test".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m-stereo".into(),
            name: "Interview Stereo".into(),
            path: "/Media/Interview.mp4".into(),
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
            id: "seq-50p".into(),
            name: "Broadcast_50p".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            start_tc_frame: 0,
            duration_frames: 200,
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
                    id: "cv1".into(),
                    name: "Interview Stereo".into(),
                    media_id: "m-stereo".into(),
                    media_path: "/Media/Interview.mp4".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: vec![Track {
                index: 1,
                name: "Intervju".into(),
                kind: TrackKind::Audio,
                enabled: true,
                muted: false,
                solo: false,
                locked: false,
                audio_channels: 2,
                output_bus_id: Some("bus-1".into()),
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "ca1".into(),
                    name: "Interview Stereo".into(),
                    media_id: "m-stereo".into(),
                    media_path: "/Media/Interview.mp4".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    audio_channel: 1,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            // Simulate Premiere 8-channel adaptive broadcast Master + Submix buses
            audio_buses: vec![
                AudioBus {
                    id: "bus-0".into(),
                    name: "Master".into(),
                    channels: 8,
                    is_main: true,
                    parent_bus_id: None,
                },
                AudioBus {
                    id: "bus-1".into(),
                    name: "s_Intervju".into(),
                    channels: 8,
                    is_main: false,
                    parent_bus_id: Some("bus-0".into()),
                },
            ],
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out = std::env::temp_dir().join(format!(
        "aagedal_nle_resolve_50p_playback_audio_{}.drp",
        uuid::Uuid::new_v4()
    ));
    write_drp_file(&project, &out, &ConversionOptions::default()).expect("write drp");

    // 1. Verify SetupBA sets both f15 (Timeline frame rate = 50) and f248 (Playback frame rate = 50.0 f32le)
    let file = std::fs::File::open(&out).expect("open drp");
    let mut zip = zip::ZipArchive::new(file).expect("zip");
    let mut project_xml = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_name("project.xml").expect("project.xml"),
        &mut project_xml,
    )
    .expect("read project.xml");
    let cfg_pos = project_xml.find("<SM_Config").expect("SM_Config");
    let fb_start = project_xml[cfg_pos..]
        .find("<FieldsBlob>")
        .expect("FieldsBlob start")
        + cfg_pos
        + "<FieldsBlob>".len();
    let fb_end = project_xml[fb_start..]
        .find("</FieldsBlob>")
        .expect("FieldsBlob end")
        + fb_start;
    let sm_fields = binary::decode_keyed_fields(
        &binary::hex_decode(&project_xml[fb_start..fb_end]).expect("hex"),
    )
    .expect("keyed fields");
    let setup_wrapped = sm_fields
        .iter()
        .find(|(k, _, _)| k == "SetupBA")
        .map(|(_, _, v)| v.as_slice())
        .expect("SetupBA");
    let setup_proto = binary::decode_wrapper_bytes(setup_wrapped).expect("unwrap SetupBA");
    let parsed = binary::decode_protobuf(&setup_proto).expect("decode SetupBA proto");
    let f15 = parsed
        .iter()
        .find(|f| f.number == 15)
        .and_then(|f| match f.value {
            binary::ProtoValue::Varint(v) => Some(v),
            _ => None,
        });
    let f248 = parsed
        .iter()
        .find(|f| f.number == 248)
        .and_then(|f| match f.value {
            binary::ProtoValue::Fixed32(b) => Some(f32::from_le_bytes(b)),
            _ => None,
        });
    assert_eq!(f15, Some(100)); // zigzag 50
    assert_eq!(f248, Some(50.0));

    // 2. Verify BtAudioInfo/TracksBA updated ChannelLayout to 2 (Stereo) on the video clip
    let mut mp_xml = String::new();
    std::io::Read::read_to_string(
        &mut zip
            .by_name("MediaPool/Master/MpFolder.xml")
            .expect("MpFolder.xml"),
        &mut mp_xml,
    )
    .expect("read MpFolder.xml");
    let mp_pos = mp_xml.find("Interview.mp4").expect("video clip in pool");
    let tba_start = mp_xml[mp_pos..]
        .find("<TracksBA>")
        .expect("TracksBA start")
        + mp_pos
        + "<TracksBA>".len();
    let tba_end = mp_xml[tba_start..]
        .find("</TracksBA>")
        .expect("TracksBA end")
        + tba_start;
    let phys = binary::decode_keyed_fields(
        &binary::hex_decode(&mp_xml[tba_start..tba_end]).expect("TracksBA hex"),
    )
    .expect("TracksBA keyed");
    let track0 = binary::decode_keyed_fields(&phys[0].2).expect("track 0 keyed");
    let num_ch = track0
        .iter()
        .find(|(k, _, _)| k == "NumChannels")
        .map(|(_, _, v)| u32::from_be_bytes(v[..4].try_into().unwrap()));
    let ch_layout = track0
        .iter()
        .find(|(k, _, _)| k == "ChannelLayout")
        .map(|(_, _, v)| u32::from_be_bytes(v[..4].try_into().unwrap()));
    assert_eq!(num_ch, Some(2));
    assert_eq!(ch_layout, Some(2));

    // 2b. Verify Sm2MpVideoClip FieldsBlob f1.f1.f5 points MediaRef at actual BtAudioInfo DbId,
    // updates MediaExtents to full 20.0s (not 2.0s template), sets Type=0 (Stereo), and lists 2 channels.
    let clip_start = mp_xml[..mp_pos]
        .rfind("<Sm2MpVideoClip ")
        .expect("Sm2MpVideoClip start");
    let clip_end = mp_xml[mp_pos..]
        .find("</Sm2MpVideoClip>")
        .expect("Sm2MpVideoClip end")
        + mp_pos;
    let clip_block = &mp_xml[clip_start..clip_end];
    let bai_pos = clip_block.find("<BtAudioInfo DbId=\"").expect("BtAudioInfo");
    let bai_id_start = bai_pos + "<BtAudioInfo DbId=\"".len();
    let bai_id_end = clip_block[bai_id_start..].find('"').unwrap() + bai_id_start;
    let actual_bai_id = &clip_block[bai_id_start..bai_id_end];

    let clip_fb_start = clip_block.find("<FieldsBlob>").unwrap() + "<FieldsBlob>".len();
    let clip_fb_end = clip_block[clip_fb_start..].find("</FieldsBlob>").unwrap() + clip_fb_start;
    let clip_fb_raw = binary::decode_wrapper_hex(&clip_block[clip_fb_start..clip_fb_end])
        .expect("unwrap MP FieldsBlob");
    let top = binary::decode_protobuf(&clip_fb_raw).expect("decode MP proto");
    let f1_bytes = match &top.iter().find(|f| f.number == 1).unwrap().value {
        binary::ProtoValue::Bytes(b) => b.as_slice(),
        _ => panic!("expected f1 bytes"),
    };
    let f1_fields = binary::decode_protobuf(f1_bytes).expect("decode f1");
    let f11_bytes = match &f1_fields.iter().find(|f| f.number == 1).unwrap().value {
        binary::ProtoValue::Bytes(b) => b.as_slice(),
        _ => panic!("expected f1.f1 bytes"),
    };
    let f11_fields = binary::decode_protobuf(f11_bytes).expect("decode f1.f1");
    let f5_bytes = match &f11_fields.iter().find(|f| f.number == 5).unwrap().value {
        binary::ProtoValue::Bytes(b) => b.as_slice(),
        _ => panic!("expected f1.f1.f5 bytes"),
    };
    let f5_outer = binary::decode_keyed_fields(f5_bytes).expect("f5 outer");
    let f5_inner = binary::decode_keyed_fields(&f5_outer[0].2).expect("f5 inner");
    let f5_type = f5_inner
        .iter()
        .find(|(k, _, _)| k == "Type")
        .map(|(_, _, v)| u32::from_be_bytes(v[..4].try_into().unwrap()));
    assert_eq!(f5_type, Some(0)); // Stereo
    let f5_extents = f5_inner
        .iter()
        .find(|(k, _, _)| k == "MediaExtents")
        .map(|(_, _, v)| {
            (
                f64::from_le_bytes(v[0..8].try_into().unwrap()),
                f64::from_le_bytes(v[8..16].try_into().unwrap()),
            )
        })
        .expect("MediaExtents");
    assert!((f5_extents.0 - 0.0).abs() < 1e-6);
    assert!((f5_extents.1 - 20.0).abs() < 1e-6); // 500 frames @ 25fps = 20.0s
    let chan_vec_bytes = &f5_inner
        .iter()
        .find(|(k, _, _)| k == "ChannelVecBA")
        .expect("ChannelVecBA")
        .2;
    let chan_vec = binary::decode_keyed_fields(chan_vec_bytes).expect("ChannelVecBA keyed");
    assert_eq!(chan_vec.len(), 2);
    let ch0 = binary::decode_keyed_fields(&chan_vec[0].2).expect("ch0");
    let ch0_ref = binary::decode_utf16be(
        &ch0.iter().find(|(k, _, _)| k == "MediaRef").expect("ch0 MediaRef").2,
    )
    .expect("utf16be");
    assert_eq!(ch0_ref, actual_bai_id);
    let ch1 = binary::decode_keyed_fields(&chan_vec[1].2).expect("ch1");
    let ch1_ref = binary::decode_utf16be(
        &ch1.iter().find(|(k, _, _)| k == "MediaRef").expect("ch1 MediaRef").2,
    )
    .expect("utf16be");
    let ch1_idx = ch1
        .iter()
        .find(|(k, _, _)| k == "ChannelIdx")
        .map(|(_, _, v)| i32::from_be_bytes(v[..4].try_into().unwrap()));
    assert_eq!(ch1_ref, actual_bai_id);
    assert_eq!(ch1_idx, Some(1));

    // 3. Verify Fairlight buses fall back from unverified 8ch (19) to valid Stereo (2)
    let back = read_drp_file(&out).expect("read back drp");
    let _ = std::fs::remove_file(&out);
    assert_eq!(back.sequences[0].audio_buses.len(), 2);
    assert_eq!(back.sequences[0].audio_buses[0].name, "Master");
    assert_eq!(back.sequences[0].audio_buses[0].channels, 2);
    assert_eq!(back.sequences[0].audio_buses[1].name, "s_Intervju");
    assert_eq!(back.sequences[0].audio_buses[1].channels, 2);
}


#[test]
fn preserves_wav_mp3_demuxers_4ch_multimono_tracks_and_mono_on_stereo_track() {
    use std::io::Read;
    let mov_path = "/Media/Archive4Ch.mov".to_string();
    let mp4_path = "/Media/Interview.mp4".to_string();
    let wav_path = "/Media/Speak.wav".to_string();
    let mp3_path = "/Media/Sfx.mp3".to_string();

    let proj = Project {
        name: "AudioRoutingResolve".into(),
        source_format: NleFormat::PremierePro,
        source_path: None,
        color_config: ColorConfig::default(),
        scale_to_frame_size: false,
        bins: Vec::new(),
        media_assets: vec![
            MediaAsset {
                id: "a-4ch".into(),
                name: "Archive4Ch.mov".into(),
                path: mov_path.clone(),
                proxy_path: None,
                audio_stream_channels: vec![1, 1, 1, 1],
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 720,
                height: 576,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 4,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: Some("Linear PCM".into()),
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
                id: "a-mp4".into(),
                name: "Interview.mp4".into(),
                path: mp4_path.clone(),
                proxy_path: None,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: Some("avc1".into()),
                audio_codec: Some("AAC".into()),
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
                id: "a-wav".into(),
                name: "Speak.wav".into(),
                path: wav_path.clone(),
                proxy_path: None,
                audio_stream_channels: vec![1],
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
                audio_codec: Some("Linear PCM".into()),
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
                id: "a-mp3".into(),
                name: "Sfx.mp3".into(),
                path: mp3_path.clone(),
                proxy_path: None,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: Some("MP3".into()),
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
            duration_frames: 400,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
            audio_tracks: vec![
                Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "StereoMix".into(),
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
                            id: "c-4ch".into(),
                            name: "Archive4Ch.mov".into(),
                            media_id: "a-4ch".into(),
                            media_path: mov_path.clone(),
                            media_kind: MediaKind::Audio,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: Rational::FPS_25,
                            audio_channel: 3,
                            audio_source_channels: vec![(3, 1), (4, 1)],
                            ..Clip::default()
                        },
                        Clip {
                            id: "c-mono".into(),
                            name: "Interview.mp4".into(),
                            media_id: "a-mp4".into(),
                            media_path: mp4_path.clone(),
                            media_kind: MediaKind::Audio,
                            start_frame: 100,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: Rational::FPS_25,
                            audio_channel: 2,
                            audio_source_channels: vec![(1, 2)],
                            ..Clip::default()
                        },
                        Clip {
                            id: "c-mp3".into(),
                            name: "Sfx.mp3".into(),
                            media_id: "a-mp3".into(),
                            media_path: mp3_path.clone(),
                            media_kind: MediaKind::Audio,
                            start_frame: 200,
                            end_frame: 250,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            audio_channel: 1,
                            audio_source_channels: vec![(1, 1), (1, 2)],
                            ..Clip::default()
                        },
                    ],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 2,
                    kind: TrackKind::Audio,
                    name: "Speak".into(),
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
                        id: "c-wav".into(),
                        name: "Speak.wav".into(),
                        media_id: "a-wav".into(),
                        media_path: wav_path.clone(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        audio_source_channels: vec![(1, 1)],
                        ..Clip::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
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
        "nle_resolve_audio_routing_{}.drp",
        std::process::id()
    ));
    write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write drp");

    // Verify raw container demuxer IDs (`f18`: WAV=32768, MP3=32776) and 4-track `TracksBA`
    let file = std::fs::File::open(&out).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let mut mp_xml = String::new();
    archive
        .by_name("MediaPool/Master/MpFolder.xml")
        .unwrap()
        .read_to_string(&mut mp_xml)
        .unwrap();
    let mut saw_wav_f18 = false;
    let mut saw_mp3_f18 = false;
    for tag in ["Sm2MpAudioClip", "Sm2MpVideoClip"] {
        let open = format!("<{tag}");
        let close = format!("</{tag}>");
        let mut pos = 0;
        while let Some(rel) = mp_xml[pos..].find(&open) {
            let s = pos + rel;
            let e = mp_xml[s..].find(&close).unwrap() + s + close.len();
            let block = &mp_xml[s..e];
            if block.contains("<Name>Speak.wav</Name>") || block.contains("<Name>Sfx.mp3</Name>")
            {
                let cs = block.find("<Clip>").unwrap() + 6;
                let ce = block[cs..].find("</Clip>").unwrap() + cs;
                let pb = binary::decode_protobuf(
                    &binary::decode_wrapper_hex(&block[cs..ce]).unwrap(),
                )
                .unwrap();
                let f18 = pb.iter().find_map(|f| match (f.number, &f.value) {
                    (18, binary::ProtoValue::Varint(v)) => Some(*v),
                    _ => None,
                });
                if block.contains("<Name>Speak.wav</Name>") {
                    assert_eq!(f18, Some(32768), "WAV must preserve demuxer ID 32768");
                    saw_wav_f18 = true;
                } else {
                    assert_eq!(f18, Some(32776), "MP3 must preserve demuxer ID 32776");
                    saw_mp3_f18 = true;
                }
            }
            pos = e;
        }
    }
    assert!(saw_wav_f18 && saw_mp3_f18);

    // Verify roundtrip preserves 4x mono streams and exact VirtualAudioTrackBA routing
    let back = read_drp_file(&out).expect("read back drp");
    let _ = std::fs::remove_file(&out);
    let a4 = back
        .media_assets
        .iter()
        .find(|a| a.path == mov_path)
        .expect("4ch asset");
    assert_eq!(a4.audio_stream_channels, vec![1, 1, 1, 1]);
    assert_eq!(a4.audio_channels, 4);
    let aw = back
        .media_assets
        .iter()
        .find(|a| a.path == wav_path)
        .expect("wav asset");
    assert_eq!(aw.audio_stream_channels, vec![1]);
    assert_eq!(aw.audio_channels, 1);

    let st_clips = &back.sequences[0].audio_tracks[0].clips;
    assert_eq!(st_clips[0].audio_source_channels, vec![(3, 1), (4, 1)]);
    assert_eq!(st_clips[1].audio_source_channels, vec![(1, 2)]);
    assert_eq!(st_clips[2].audio_source_channels, vec![(1, 1), (1, 2)]);
}


#[test]
fn roundtrips_resolve_pitch_varint_cents_and_project_color_config() {
    let mut proj = Project {
        name: "PitchAndColorConfig".into(),
        source_format: NleFormat::DaVinciResolve,
        color_config: ColorConfig {
            working_space: Some("ACEScct".into()),
            output_space: Some("Rec. 709".into()),
        },
        media_assets: vec![MediaAsset {
            id: "a1".into(),
            name: "Voice.wav".into(),
            path: "/Volumes/Media/Voice.wav".into(),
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
            audio_codec: Some("Linear PCM".into()),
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
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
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
                    id: "c1".into(),
                    name: "Voice.wav".into(),
                    media_id: "a1".into(),
                    media_path: "/Volumes/Media/Voice.wav".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    audio_channel: 1,
                    pitch_semitones: 3.26,
                    ..Clip::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Project::default()
    };

    let out = std::env::temp_dir().join(format!(
        "nle_resolve_pitch_color_{}.drp",
        std::process::id()
    ));
    write_drp_file(&proj, &out, &ConversionOptions::default()).expect("write acescct drp");
    let reread = read_drp_file(&out).expect("read acescct drp");
    let _ = std::fs::remove_file(&out);
    assert_eq!(reread.color_config.working_space.as_deref(), Some("ACEScct"));
    assert!((reread.sequences[0].audio_tracks[0].clips[0].pitch_semitones - 3.26).abs() < 1e-3);

    // Also verify HLG preset round-trips cleanly
    proj.color_config = ColorConfig {
        working_space: Some("BT.2100 HLG".into()),
        output_space: Some("BT.2100 HLG".into()),
    };
    let out_hlg = std::env::temp_dir().join(format!(
        "nle_resolve_hlg_color_{}.drp",
        std::process::id()
    ));
    write_drp_file(&proj, &out_hlg, &ConversionOptions::default()).expect("write hlg drp");
    let reread_hlg = read_drp_file(&out_hlg).expect("read hlg drp");
    let _ = std::fs::remove_file(&out_hlg);
    assert_eq!(
        reread_hlg.color_config.working_space.as_deref(),
        Some("BT.2100 HLG")
    );
}

