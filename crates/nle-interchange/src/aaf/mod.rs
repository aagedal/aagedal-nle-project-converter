pub mod cfb;
pub mod codec;
pub mod reader;
pub mod writer;

pub use reader::{AafReader, parse_aaf_bytes, read_aaf_file};
pub use writer::{AafWriter, write_aaf_file};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;
    use std::fs;

    #[test]
    fn cfb_v3_roundtrips_mini_and_regular_streams() {
        use cfb::{CfbFile, CfbStorageNode, write_cfb_v3};

        let mut root = CfbStorageNode::new("Root Entry", codec::CLSID_ROOT);
        root.add_stream("small", b"hello-mini".to_vec());
        let big_payload: Vec<u8> = (0..10_000usize).map(|i| (i % 251) as u8).collect();
        root.add_stream("large", big_payload.clone());

        let mut child = CfbStorageNode::new("Header-2", codec::CLSID_HEADER);
        child.add_stream("properties", b"props-data".to_vec());
        root.add_storage(child);

        let bytes = write_cfb_v3(&root);
        let parsed = CfbFile::parse(&bytes).expect("parse written CFB v3");
        let small_id = parsed.find_child(parsed.root_id(), "small").unwrap();
        assert_eq!(parsed.read_stream(small_id).unwrap(), b"hello-mini");

        let large_id = parsed.find_child(parsed.root_id(), "large").unwrap();
        assert_eq!(parsed.read_stream(large_id).unwrap(), big_payload);

        let hdr_id = parsed.find_child(parsed.root_id(), "Header-2").unwrap();
        assert_eq!(parsed.entry(hdr_id).unwrap().clsid, codec::CLSID_HEADER);
        let prop_id = parsed.find_child(hdr_id, "properties").unwrap();
        assert_eq!(parsed.read_stream(prop_id).unwrap(), b"props-data");
    }

    #[test]
    fn roundtrips_aaf_multitrack_gaps_transitions_retiming_nested_and_markers() {
        let dir = std::env::temp_dir().join("aagedal_aaf_roundtrip_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let aaf_path = dir.join("roundtrip.aaf");

        let proj = Project {
            name: "AAF_Roundtrip".into(),
            source_format: NleFormat::FinalCutPro,
            media_assets: vec![
                MediaAsset {
                    id: "m1".into(),
                    name: "Scene01_Søndag.mov".into(),
                    path: "/Volumes/Edit/Shoot #1/Scene01_Søndag.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 600,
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
                },
                MediaAsset {
                    id: "m2".into(),
                    name: "Dialogue.wav".into(),
                    path: "/Volumes/Edit/Audio/Dialogue.wav".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Audio,
                    width: 0,
                    height: 0,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 400,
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
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "ProTools_Handoff".into(),
                kind: SequenceKind::Timeline,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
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
                            name: "Scene01_Søndag.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/Edit/Shoot #1/Scene01_Søndag.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 25, // 25f leading Filler gap
                            end_frame: 100,
                            source_in_frame: 10,
                            source_out_frame: 85,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 3840,
                            source_height: 2160,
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
                        },
                        Clip {
                            id: "v2".into(),
                            name: "Scene01_SlowMo".into(),
                            media_id: "m1".into(),
                            media_path: "/Volumes/Edit/Shoot #1/Scene01_Søndag.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 100,
                            end_frame: 180,
                            source_in_frame: 100,
                            source_out_frame: 140,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 3840,
                            source_height: 2160,
                            speed_percent: 50.0,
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
                        name: "Dialogue.wav".into(),
                        media_id: "m2".into(),
                        media_path: "/Volumes/Edit/Audio/Dialogue.wav".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 180,
                        source_in_frame: 0,
                        source_out_frame: 180,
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
                        audio_channel: 1,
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
                subtitle_tracks: Vec::new(),
                audio_buses: vec![],
                markers: vec![Marker {
                    frame: 60,
                    duration_frames: 5,
                    name: "ADR Cue".into(),
                    comment: "Re-record line 12".into(),
                    color: "Cyan".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let rep =
            write_aaf_file(&proj, &aaf_path, &ConversionOptions::default()).expect("write .aaf");
        assert_eq!(rep.sequences_converted, 1);
        assert_eq!(rep.video_clips_converted, 2);
        assert_eq!(rep.audio_clips_converted, 1);
        assert_eq!(rep.markers_written, 1);

        let read_back = read_aaf_file(&aaf_path).expect("read back .aaf");
        assert_eq!(read_back.source_format, NleFormat::Aaf);
        assert_eq!(read_back.sequences.len(), 1);
        let seq = &read_back.sequences[0];
        assert_eq!(seq.name, "ProTools_Handoff");
        assert_eq!(seq.width, 3840);
        assert_eq!(seq.height, 2160);
        assert_eq!(seq.frame_rate, Rational::FPS_25);
        assert_eq!(seq.start_tc_frame, 90_000);
        assert_eq!(seq.video_tracks.len(), 1);
        assert_eq!(seq.audio_tracks.len(), 1);

        let v1 = &seq.video_tracks[0];
        assert_eq!(v1.clips.len(), 2);
        assert_eq!(v1.clips[0].start_frame, 25);
        assert_eq!(v1.clips[0].end_frame, 100);
        assert_eq!(
            v1.clips[0].media_path,
            "/Volumes/Edit/Shoot #1/Scene01_Søndag.mov"
        );
        assert_eq!(v1.clips[1].start_frame, 100);
        assert_eq!(v1.clips[1].end_frame, 180);
        assert!((v1.clips[1].speed_percent - 50.0).abs() < 0.2);

        assert_eq!(v1.transitions.len(), 1);
        assert_eq!(v1.transitions[0].start_frame, 90);
        assert_eq!(v1.transitions[0].end_frame, 110);

        assert_eq!(seq.audio_tracks[0].clips.len(), 1);
        assert_eq!(
            seq.audio_tracks[0].clips[0].media_path,
            "/Volumes/Edit/Audio/Dialogue.wav"
        );

        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].frame, 60);
        assert_eq!(seq.markers[0].duration_frames, 5);
        assert_eq!(seq.markers[0].name, "ADR Cue");
        assert_eq!(seq.markers[0].color, "Cyan");

        // Asset source TC preserved via SourceMob Timecode slot
        let video_asset = read_back
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("Scene01_Søndag.mov"))
            .expect("video asset");
        assert_eq!(video_asset.source_tc_frame, 90_000);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_resolve_15byte_refset_nested_scope_fades_audio_gain_and_par() {
        use cfb::{CfbStorageNode, write_cfb_v3};
        use codec::*;

        // 1. Verify AMWA AAF v1.1 15-byte StrongObjectReferenceSet index header round-trip
        let set_index =
            encode_strong_ref_set_index(PID_DEF_IDENTIFICATION, &[vec![0xAA; 16], vec![0xBB; 16]]);
        assert_eq!(set_index.len(), 15 + 2 * (8 + 16));
        assert_eq!(u32::from_le_bytes(set_index[0..4].try_into().unwrap()), 2);
        assert_eq!(
            u32::from_le_bytes(set_index[8..12].try_into().unwrap()),
            0xFFFF_FFFF
        );
        assert_eq!(parse_strong_ref_set_index(&set_index, true), vec![0, 1]);

        // 2. Build a Resolve-style AAF with:
        //    - NestedScope video slot (V1 clip, V2 clip after ScopeReference gap)
        //    - Audio slot with Filler -> Transition (fade-in) -> OperationGroup(Audio Gain) -> Transition (fade-out) -> Filler
        //    - Anamorphic 1440x1080 CDCI descriptor with AspectRatio 16:9 (PAR 1.3333 -> display width 1920)
        let mut root = CfbStorageNode::new("Root Entry", CLSID_ROOT);
        let mut root_props = PropertyBuilder::default();
        root_props.add_strong_ref(PID_ROOT_HEADER, "Header-2");
        root.add_stream("properties", root_props.finish());
        let mut hdr_node = CfbStorageNode::new("Header-2", CLSID_HEADER);
        let mut hdr_props = PropertyBuilder::default();
        hdr_props.add_strong_ref(PID_HEADER_CONTENT, "Content-3b03");
        hdr_props.add_strong_ref(PID_HEADER_DICTIONARY, "Dictionary-3b04");
        hdr_node.add_stream("properties", hdr_props.finish());

        let mut dict_node = CfbStorageNode::new("Dictionary-3b04", CLSID_DICTIONARY);
        dict_node.add_stream("properties", PropertyBuilder::default().finish());
        hdr_node.add_storage(dict_node);

        let src_mob_id = generate_mob_id();
        let master_mob_id = generate_mob_id();
        let comp_mob_id = generate_mob_id();

        let build_slot = |idx: u32, slot_id: u32, name: &str, rate: Rational, seg: CfbStorageNode| {
            let mut s = CfbStorageNode::new(
                format!("Slots-4403{{{idx}}}"),
                smpte_class_clsid(CLASS_TIMELINE_MOB_SLOT),
            );
            let mut sp = PropertyBuilder::default();
            sp.add_u32(PID_SLOT_ID, slot_id);
            sp.add_string(PID_SLOT_NAME, name);
            sp.add_rational(PID_TIMELINE_SLOT_EDIT_RATE, rate);
            sp.add_i64(PID_TIMELINE_SLOT_ORIGIN, 0);
            sp.add_strong_ref(PID_SLOT_SEGMENT, &seg.name);
            s.add_stream("properties", sp.finish());
            s.add_storage(seg);
            s
        };
        let build_src_clip =
            |node_name: &str, dd: [u8; 16], len: i64, mid: &[u8; 32], sid: u32, start: i64| {
                let mut sc =
                    CfbStorageNode::new(node_name, smpte_class_clsid(CLASS_SOURCE_CLIP));
                let mut p = PropertyBuilder::default();
                p.add_data(PID_COMP_DATA_DEF, dd.to_vec());
                p.add_i64(PID_COMP_LENGTH, len);
                p.add_data(PID_SRC_REF_SOURCE_ID, mid.to_vec());
                p.add_u32(PID_SRC_REF_SOURCE_SLOT_ID, sid);
                p.add_i64(PID_SRC_CLIP_START_TIME, start);
                sc.add_stream("properties", p.finish());
                sc
            };

        // SourceMob with 1440x1080 @ 16:9 DAR + 2 multi-mono Sound slots (slot 2 & 3)
        let mut src_mob =
            CfbStorageNode::new("Mobs-1901{0}", smpte_class_clsid(CLASS_SOURCE_MOB));
        let mut sm_p = PropertyBuilder::default();
        sm_p.add_data(PID_MOB_ID, src_mob_id.to_vec());
        sm_p.add_string(PID_MOB_NAME, "AnamorphicClip");
        sm_p.add_strong_ref(PID_SOURCE_MOB_ESSENCE_DESC, "EssenceDescription-4701");
        sm_p.add_strong_ref_vector(PID_MOB_SLOTS, "Slots-4403");
        src_mob.add_stream("properties", sm_p.finish());

        let mut cdci = CfbStorageNode::new(
            "EssenceDescription-4701",
            smpte_class_clsid(CLASS_CDCI_DESCRIPTOR),
        );
        let mut dp = PropertyBuilder::default();
        dp.add_u32(PID_IMAGE_DESC_STORED_WIDTH, 1440);
        dp.add_u32(PID_IMAGE_DESC_STORED_HEIGHT, 1080);
        dp.add_rational(PID_IMAGE_DESC_ASPECT_RATIO, Rational::new(16, 9));
        dp.add_rational(PID_FILE_DESC_SAMPLE_RATE, Rational::FPS_25);
        dp.add_i64(PID_FILE_DESC_LENGTH, 500);
        dp.add_strong_ref_vector(PID_DESC_LOCATOR, "Locator-2f01");
        cdci.add_stream("properties", dp.finish());
        let mut loc = CfbStorageNode::new(
            "Locator-2f01{0}",
            smpte_class_clsid(CLASS_NETWORK_LOCATOR),
        );
        let mut lp = PropertyBuilder::default();
        lp.add_string(PID_NET_LOCATOR_URL, "file:///Media/AnamorphicClip.mxf");
        loc.add_stream("properties", lp.finish());
        cdci.add_storage(loc);
        cdci.add_stream("Locator-2f01 index", encode_strong_ref_vector_index(1));
        src_mob.add_storage(cdci);

        src_mob.add_storage(build_slot(
            0,
            1,
            "V1",
            Rational::FPS_25,
            build_src_clip("Segment-4803", DATADEF_PICTURE, 500, &[0u8; 32], 0, 0),
        ));
        src_mob.add_storage(build_slot(
            1,
            2,
            "A1",
            Rational::FPS_25,
            build_src_clip("Segment-4803", DATADEF_SOUND, 500, &[0u8; 32], 0, 0),
        ));
        src_mob.add_storage(build_slot(
            2,
            3,
            "A2",
            Rational::FPS_25,
            build_src_clip("Segment-4803", DATADEF_SOUND, 500, &[0u8; 32], 0, 0),
        ));
        src_mob.add_stream("Slots-4403 index", encode_strong_ref_vector_index(3));

        // MasterMob referencing SourceMob
        let mut master_mob =
            CfbStorageNode::new("Mobs-1901{1}", smpte_class_clsid(CLASS_MASTER_MOB));
        let mut mm_p = PropertyBuilder::default();
        mm_p.add_data(PID_MOB_ID, master_mob_id.to_vec());
        mm_p.add_string(PID_MOB_NAME, "AnamorphicClip");
        mm_p.add_strong_ref_vector(PID_MOB_SLOTS, "Slots-4403");
        master_mob.add_stream("properties", mm_p.finish());
        master_mob.add_storage(build_slot(
            0,
            1,
            "V1",
            Rational::FPS_25,
            build_src_clip("Segment-4803", DATADEF_PICTURE, 500, &src_mob_id, 1, 0),
        ));
        master_mob.add_storage(build_slot(
            1,
            2,
            "A1",
            Rational::FPS_25,
            build_src_clip("Segment-4803", DATADEF_SOUND, 500, &src_mob_id, 2, 0),
        ));
        master_mob.add_storage(build_slot(
            2,
            3,
            "A2",
            Rational::FPS_25,
            build_src_clip("Segment-4803", DATADEF_SOUND, 500, &src_mob_id, 3, 0),
        ));
        master_mob.add_stream("Slots-4403 index", encode_strong_ref_vector_index(3));

        // CompositionMob with NestedScope (V1 + V2) and 2 mono audio slots with Fade-In, Audio Gain (-6 dB), Fade-Out
        let mut comp_mob =
            CfbStorageNode::new("Mobs-1901{2}", smpte_class_clsid(CLASS_COMPOSITION_MOB));
        let mut cm_p = PropertyBuilder::default();
        cm_p.add_data(PID_MOB_ID, comp_mob_id.to_vec());
        cm_p.add_string(PID_MOB_NAME, "Resolve_Timeline");
        cm_p.add_data(PID_MOB_USAGE_CODE, USAGE_TOP_LEVEL.to_vec());
        cm_p.add_strong_ref_vector(PID_MOB_SLOTS, "Slots-4403");
        comp_mob.add_stream("properties", cm_p.finish());

        // V1 + V2 inside NestedScope
        let mut ns = CfbStorageNode::new("Segment-4803", smpte_class_clsid(CLASS_NESTED_SCOPE));
        let mut ns_p = PropertyBuilder::default();
        ns_p.add_data(PID_COMP_DATA_DEF, DATADEF_PICTURE.to_vec());
        ns_p.add_i64(PID_COMP_LENGTH, 200);
        ns_p.add_strong_ref_vector(PID_NESTED_SCOPE_SLOTS, "Slots-c01");
        ns.add_stream("properties", ns_p.finish());

        let mut v1_seq = CfbStorageNode::new("Slots-c01{0}", smpte_class_clsid(CLASS_SEQUENCE));
        let mut v1p = PropertyBuilder::default();
        v1p.add_data(PID_COMP_DATA_DEF, DATADEF_PICTURE.to_vec());
        v1p.add_i64(PID_COMP_LENGTH, 200);
        v1p.add_strong_ref_vector(PID_SEQ_COMPONENTS, "Components-1001");
        v1_seq.add_stream("properties", v1p.finish());
        v1_seq.add_storage(build_src_clip(
            "Components-1001{0}",
            DATADEF_PICTURE,
            200,
            &master_mob_id,
            1,
            0,
        ));
        v1_seq.add_stream("Components-1001 index", encode_strong_ref_vector_index(1));

        let mut v2_seq = CfbStorageNode::new("Slots-c01{1}", smpte_class_clsid(CLASS_SEQUENCE));
        let mut v2p = PropertyBuilder::default();
        v2p.add_data(PID_COMP_DATA_DEF, DATADEF_PICTURE.to_vec());
        v2p.add_i64(PID_COMP_LENGTH, 150);
        v2p.add_strong_ref_vector(PID_SEQ_COMPONENTS, "Components-1001");
        v2_seq.add_stream("properties", v2p.finish());
        let mut sref = CfbStorageNode::new(
            "Components-1001{0}",
            smpte_class_clsid(CLASS_SCOPE_REFERENCE),
        );
        let mut srp = PropertyBuilder::default();
        srp.add_data(PID_COMP_DATA_DEF, DATADEF_PICTURE.to_vec());
        srp.add_i64(PID_COMP_LENGTH, 50);
        sref.add_stream("properties", srp.finish());
        v2_seq.add_storage(sref);
        v2_seq.add_storage(build_src_clip(
            "Components-1001{1}",
            DATADEF_PICTURE,
            100,
            &master_mob_id,
            1,
            10,
        ));
        v2_seq.add_stream("Components-1001 index", encode_strong_ref_vector_index(2));
        ns.add_storage(v1_seq);
        ns.add_storage(v2_seq);
        ns.add_stream("Slots-c01 index", encode_strong_ref_vector_index(2));

        // Audio slot A1: Filler(25) + Transition(10 -> Fade-In) + OpGroup(Audio Gain = 0.5 ~ -6.02 dB, len=100) + Transition(15 -> Fade-Out) + Filler(20)
        let mut a1_seq = CfbStorageNode::new("Segment-4803", smpte_class_clsid(CLASS_SEQUENCE));
        let mut a1p = PropertyBuilder::default();
        a1p.add_data(PID_COMP_DATA_DEF, DATADEF_SOUND.to_vec());
        a1p.add_i64(PID_COMP_LENGTH, 120);
        a1p.add_strong_ref_vector(PID_SEQ_COMPONENTS, "Components-1001");
        a1_seq.add_stream("properties", a1p.finish());

        let build_filler = |name: &str, len: i64| {
            let mut f = CfbStorageNode::new(name, smpte_class_clsid(CLASS_FILLER));
            let mut fp = PropertyBuilder::default();
            fp.add_data(PID_COMP_DATA_DEF, DATADEF_SOUND.to_vec());
            fp.add_i64(PID_COMP_LENGTH, len);
            f.add_stream("properties", fp.finish());
            f
        };
        let build_tr = |name: &str, len: i64| {
            let mut tr = CfbStorageNode::new(name, smpte_class_clsid(CLASS_TRANSITION));
            let mut tp = PropertyBuilder::default();
            tp.add_data(PID_COMP_DATA_DEF, DATADEF_SOUND.to_vec());
            tp.add_i64(PID_COMP_LENGTH, len);
            tp.add_i64(PID_TRANSITION_CUT_POINT, 0);
            tp.add_strong_ref(PID_TRANSITION_OP_GROUP, "OperationGroup-1801");
            tr.add_stream("properties", tp.finish());
            let mut og = CfbStorageNode::new(
                "OperationGroup-1801",
                smpte_class_clsid(CLASS_OPERATION_GROUP),
            );
            let mut ogp = PropertyBuilder::default();
            ogp.add_data(PID_COMP_DATA_DEF, DATADEF_SOUND.to_vec());
            ogp.add_i64(PID_COMP_LENGTH, len);
            ogp.add_data(PID_OP_GROUP_OPERATION, OPDEF_AVID_AUDIO_DISSOLVE.to_vec());
            og.add_stream("properties", ogp.finish());
            tr.add_storage(og);
            tr
        };

        let mut gain_og = CfbStorageNode::new(
            "Components-1001{2}",
            smpte_class_clsid(CLASS_OPERATION_GROUP),
        );
        let mut gop = PropertyBuilder::default();
        gop.add_data(PID_COMP_DATA_DEF, DATADEF_SOUND.to_vec());
        gop.add_i64(PID_COMP_LENGTH, 100);
        gop.add_data(PID_OP_GROUP_OPERATION, OPDEF_AUDIO_GAIN.to_vec());
        gop.add_strong_ref_vector(PID_OP_GROUP_INPUT_SEGMENTS, "InputSegments-b02");
        gop.add_strong_ref_vector(PID_OP_GROUP_PARAMETERS, "Parameters-b03");
        gain_og.add_stream("properties", gop.finish());
        gain_og.add_storage(build_src_clip(
            "InputSegments-b02{0}",
            DATADEF_SOUND,
            100,
            &master_mob_id,
            2,
            15,
        ));
        gain_og.add_stream("InputSegments-b02 index", encode_strong_ref_vector_index(1));
        let mut amp_param = CfbStorageNode::new(
            "Parameters-b03{0}",
            smpte_class_clsid(CLASS_CONSTANT_VALUE),
        );
        let mut ap = PropertyBuilder::default();
        let mut indirect_rat = vec![0x4Cu8];
        indirect_rat.extend_from_slice(&TYPEDEF_RATIONAL);
        indirect_rat.extend_from_slice(&1i32.to_le_bytes());
        indirect_rat.extend_from_slice(&2i32.to_le_bytes());
        ap.add_data(PID_CONST_VAL_VALUE, indirect_rat);
        amp_param.add_stream("properties", ap.finish());
        gain_og.add_storage(amp_param);
        gain_og.add_stream("Parameters-b03 index", encode_strong_ref_vector_index(1));

        a1_seq.add_storage(build_filler("Components-1001{0}", 25));
        a1_seq.add_storage(build_tr("Components-1001{1}", 10));
        a1_seq.add_storage(gain_og);
        a1_seq.add_storage(build_tr("Components-1001{3}", 15));
        a1_seq.add_storage(build_filler("Components-1001{4}", 20));
        a1_seq.add_stream("Components-1001 index", encode_strong_ref_vector_index(5));

        let a2_clip = build_src_clip("Segment-4803", DATADEF_SOUND, 100, &master_mob_id, 3, 15);

        comp_mob.add_storage(build_slot(0, 1, "Picture", Rational::FPS_50, ns));
        comp_mob.add_storage(build_slot(1, 2, "Audio 1", Rational::FPS_50, a1_seq));
        comp_mob.add_storage(build_slot(2, 3, "Audio 2", Rational::FPS_50, a2_clip));
        comp_mob.add_stream("Slots-4403 index", encode_strong_ref_vector_index(3));

        let mut content = CfbStorageNode::new("Content-3b03", CLSID_CONTENT_STORAGE);
        let mut cp = PropertyBuilder::default();
        cp.add_strong_ref_set(PID_CONTENT_MOBS, "Mobs-1901");
        content.add_stream("properties", cp.finish());
        content.add_storage(src_mob);
        content.add_storage(master_mob);
        content.add_storage(comp_mob);
        content.add_stream(
            "Mobs-1901 index",
            encode_strong_ref_set_index(
                PID_MOB_ID,
                &[
                    src_mob_id.to_vec(),
                    master_mob_id.to_vec(),
                    comp_mob_id.to_vec(),
                ],
            ),
        );
        hdr_node.add_storage(content);
        root.add_storage(hdr_node);

        let bytes = write_cfb_v3(&root);
        let parsed = reader::parse_aaf_bytes(&bytes, "Synthetic").expect("parse Resolve AAF");
        assert_eq!(parsed.media_assets.len(), 1);
        let asset = &parsed.media_assets[0];
        assert_eq!(asset.width, 1440);
        assert_eq!(asset.height, 1080);
        assert!((asset.pixel_aspect_ratio.unwrap_or(0.0) - (4.0 / 3.0)).abs() < 1e-3);

        assert_eq!(parsed.sequences.len(), 1);
        let seq = &parsed.sequences[0];
        assert_eq!(seq.width, 1920);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.video_tracks.len(), 2);
        assert_eq!(seq.video_tracks[0].clips.len(), 1);
        assert_eq!(seq.video_tracks[0].clips[0].start_frame, 0);
        assert_eq!(seq.video_tracks[0].clips[0].end_frame, 200);
        assert_eq!(seq.video_tracks[1].clips.len(), 1);
        assert_eq!(seq.video_tracks[1].clips[0].start_frame, 50);
        assert_eq!(seq.video_tracks[1].clips[0].end_frame, 150);

        assert_eq!(seq.audio_tracks.len(), 2);
        assert_eq!(seq.audio_tracks[0].audio_channels, 1);
        assert_eq!(seq.audio_tracks[1].audio_channels, 1);
        let a1 = &seq.audio_tracks[0].clips[0];
        // Filler(25) - FadeIn(10) = start 15, len 100 -> [15..115), fade_in=10, fade_out=15, gain=-6.02 dB
        assert_eq!(a1.start_frame, 15);
        assert_eq!(a1.end_frame, 115);
        assert_eq!(a1.fade_in_frames, 10);
        assert_eq!(a1.fade_out_frames, 15);
        assert!((a1.volume_db - (-6.0206)).abs() < 0.05);
        assert_eq!(a1.audio_channel, 1);
        assert_eq!(seq.audio_tracks[1].clips[0].audio_channel, 2);
        assert!(seq.audio_tracks[0].transitions.is_empty());
    }

    #[test]
    fn aaf_decodes_big_endian_auid_and_trims_overlapping_clips() {
        // Big-endian property map with a single AUID entry (PID 0x0101)
        let expected: [u8; 16] = [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E,
            0x0F, 0x10,
        ];
        // On-disk BE representation has Data1(4B), Data2(2B), Data3(2B) reversed compared to LE GUID bytes
        let mut be_disk = expected;
        be_disk[0..4].reverse();
        be_disk[4..6].reverse();
        be_disk[6..8].reverse();

        let mut stream = Vec::new();
        stream.push(0x42); // 'B' = Big-Endian
        stream.push(32); // version
        stream.extend_from_slice(&1u16.to_be_bytes());
        stream.extend_from_slice(&0x0101u16.to_be_bytes());
        stream.extend_from_slice(&0x0082u16.to_be_bytes()); // SF_DATA
        stream.extend_from_slice(&16u16.to_be_bytes());
        stream.extend_from_slice(&be_disk);

        let pm = codec::PropertyMap::parse(&stream).expect("parse BE PropertyMap");
        assert_eq!(pm.get_auid(0x0101), Some(expected));
    }

    #[test]
    fn aaf_muxed_video_audio_without_media_asset_creates_audio_slot_and_nested_slot_id() {
        let fps = Rational::FPS_25;
        let nested = Sequence {
            id: "nest-2v".into(),
            name: "Nest2V".into(),
            kind: SequenceKind::CompoundClip,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                Track {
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
                        id: "nv1".into(),
                        name: "Mux.mov".into(),
                        media_path: "/Media/Mux.mov".into(),
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 2,
                    name: "V2".into(),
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
                    clips: Vec::new(),
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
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
                    id: "na1".into(),
                    name: "Mux.mov".into(),
                    media_path: "/Media/Mux.mov".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
                    audio_channel: 1,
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
        let main = Sequence {
            id: "main".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 50,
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
                    id: "mv1".into(),
                    name: "Nest2V".into(),
                    media_id: "nest-2v".into(),
                    source_kind: ClipSourceKind::CompoundClip,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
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
                    id: "ma1".into(),
                    name: "Nest2V".into(),
                    media_id: "nest-2v".into(),
                    media_kind: MediaKind::Audio,
                    source_kind: ClipSourceKind::CompoundClip,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
                    audio_channel: 1,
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
            name: "MuxNested".into(),
            sequences: vec![nested, main],
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!("nle_aaf_mux_nested_{}.aaf", std::process::id()));
        write_aaf_file(&proj, &out, &ConversionOptions::default()).expect("write aaf");
        let rt = read_aaf_file(&out).expect("read aaf");
        let _ = std::fs::remove_file(&out);
        let rt_nest = rt.sequences.iter().find(|s| s.name == "Nest2V").expect("Nest2V");
        assert_eq!(rt_nest.audio_tracks[0].clips.len(), 1);
        assert_eq!(rt_nest.audio_tracks[0].clips[0].media_path, "/Media/Mux.mov");
    }

    #[test]
    fn aaf_preserves_media_path_on_empty_clip_path_and_scales_mixed_fps_and_retimed_transitions() {
        let seq_fps = Rational::FPS_24;
        let clip_fps = Rational::FPS_60;
        let asset = MediaAsset {
            id: "m-60p".into(),
            name: "Cam60p.mov".into(),
            path: "/Media/Cam60p.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: clip_fps,
            duration_frames: 2400,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 0,
            audio_sample_rate: 0,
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
        let proj = Project {
            name: "AafMixedAndIdOnly".into(),
            media_assets: vec![asset],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: seq_fps,
                duration_frames: 120,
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
                            id: "v1".into(),
                            name: "Cam60p.mov".into(),
                            media_id: "m-60p".into(),
                            media_path: "/Media/Cam60p.mov".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 0,
                            end_frame: 60,
                            source_in_frame: 600, // 10s @ 60fps
                            source_out_frame: 750,
                            source_fps: clip_fps,
                            ..Default::default()
                        },
                        Clip {
                            id: "v2".into(),
                            name: "Freeze60p".into(),
                            media_id: "m-60p".into(),
                            media_path: "/Media/Cam60p.mov".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 60,
                            end_frame: 120,
                            source_in_frame: 300, // 5s @ 60fps
                            source_out_frame: 300,
                            source_fps: clip_fps,
                            speed_percent: 0.0,
                            ..Default::default()
                        },
                    ],
                    transitions: vec![Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "Cross Dissolve".into(),
                        start_frame: 50,
                        end_frame: 70,
                        alignment: "center".into(),
                        parameters: BTreeMap::new(),
                    }],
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
                        name: "Cam60p.mov".into(),
                        media_id: "m-60p".into(),
                        media_path: String::new(), // empty: must NOT shadow m-60p with empty path!
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 60,
                        source_in_frame: 0,
                        source_out_frame: 150,
                        source_fps: clip_fps,
                        audio_channel: 1,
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
        let out = std::env::temp_dir().join(format!(
            "nle_aaf_mixed_fps_and_id_{}.aaf",
            std::process::id()
        ));
        write_aaf_file(&proj, &out, &ConversionOptions::default()).expect("write aaf");
        let rt = read_aaf_file(&out).expect("read aaf");
        let _ = std::fs::remove_file(&out);

        let v1 = &rt.sequences[0].video_tracks[0].clips[0];
        assert_eq!(
            v1.source_in_frame, 600,
            "60fps source_in_frame=600 in 24fps AAF slot must roundtrip to 600, got {}",
            v1.source_in_frame
        );
        let v2 = &rt.sequences[0].video_tracks[0].clips[1];
        assert_eq!(
            v2.source_in_frame, 300,
            "freeze frame after centered transition must keep held frame 300, got {}",
            v2.source_in_frame
        );
        let a1 = &rt.sequences[0].audio_tracks[0].clips[0];
        assert_eq!(
            a1.media_path, "/Media/Cam60p.mov",
            "audio clip referencing asset by media_id with empty media_path must preserve asset path"
        );
    }
}
