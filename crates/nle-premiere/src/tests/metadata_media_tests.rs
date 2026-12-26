use crate::*;
use nle_core::Rational;

#[test]
fn roundtrips_clip_markers_and_colors_in_native_prproj() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let project = Project {
        name: "ClipMarkersPr".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "CamA.mov".into(),
            path: "/Media/CamA.mov".into(),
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
            pixel_aspect_ratio: Some(1.3333),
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
            name: "Seq1".into(),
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
                    name: "CamA.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/CamA.mov".into(),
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
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    lumetri_effects: vec![],
                    effects: vec![],
                    markers: vec![Marker {
                        frame: 15,
                        duration_frames: 10,
                        name: "Audio Pop".into(),
                        comment: "Fix in mix".into(),
                        color: "Red".into(),
                        scope: MarkerScope::Clip,
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![Marker {
                frame: 50,
                duration_frames: 1,
                name: "Chapter 1".into(),
                comment: "Start".into(),
                color: "Purple".into(),
                scope: MarkerScope::Sequence,
                ..Default::default()
            }],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = std::env::temp_dir().join("aagedal_nle_pr_clip_markers.prproj");
    let opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        ..Default::default()
    };
    let rep = write_prproj_file(&project, &out_path, &opts).expect("write prproj");
    assert_eq!(rep.markers_written, 2);

    let reread = read_prproj_file(&out_path).expect("read prproj");
    assert_eq!(reread.sequences[0].markers.len(), 1);
    assert_eq!(reread.sequences[0].markers[0].color, "Purple");
    let clip_markers = &reread.sequences[0].video_tracks[0].clips[0].markers;
    assert_eq!(clip_markers.len(), 1);
    assert_eq!(clip_markers[0].name, "Audio Pop");
    assert_eq!(clip_markers[0].comment, "Fix in mix");
    assert_eq!(clip_markers[0].color, "Red");
    assert_eq!(clip_markers[0].frame, 15);
    assert_eq!(clip_markers[0].duration_frames, 10);

    let _ = std::fs::remove_file(&out_path);
}

#[test]
fn roundtrips_premiere_logging_bool_columns_typed_custom_schema_bins_and_media_only() {
    use nle_core::{
        AlphaMode, ConversionOptions, CustomMetadataType, DataLevels, MediaAsset, MediaKind,
        NleFormat, Project, ProjectBin, Rational,
    };
    use std::collections::BTreeMap;

    // Verify Premiere tag escape / unescape & Adobe localized label unwrapping helpers directly
    assert_eq!(
        escape_premiere_prop_tag("Custom_Integer_Property"),
        "Custom_95_Integer_95_Property"
    );
    assert_eq!(
        unescape_premiere_prop_tag("Custom_95_Integer_95_Property"),
        "Custom_Integer_Property"
    );
    assert_eq!(escape_premiere_prop_tag("External.Item.Id"), "External.Item.Id");
    assert_eq!(
        unwrap_adobe_localized_label(
            "$$$/custom_xmp_schemas/Premiere20Project20Metadata/property_name/Custom20Text20Property=Custom Text Property"
        ),
        "Custom Text Property"
    );

    let proj = Project {
        name: "MediaOnlyMeta".into(),
        source_format: NleFormat::PremierePro,
        bins: vec![ProjectBin {
            id: "b1".into(),
            name: "Dailies".into(),
            parent_id: None,
            media_paths: vec!["/Media/Shot01.mov".into()],
            sequence_ids: Vec::new(),
            label_name: Some("BE.Prefs.LabelColors.4".into()),
            label_preset_index: Some(4),
            metadata: BTreeMap::from([("Hide".into(), "true".into())]),
            custom_metadata: BTreeMap::from([
                ("Custom_Text_Property".into(), "Testing".into()),
                ("Custom_Integer_Property".into(), "20".into()),
            ]),
        }],
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Shot01.mov".into(),
            path: "/Media/Shot01.mov".into(),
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
            label_name: Some("BE.Prefs.LabelColors.9".into()),
            label_preset_index: Some(9),
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::from([
                ("Description".into(), "Hero exterior".into()),
                ("Log Note".into(), "Slight wind noise".into()),
                ("Scene".into(), "16".into()),
                ("Shot".into(), "5".into()),
                ("Good Take".into(), "true".into()),
                ("Hide".into(), "true".into()),
                ("Language".into(), "nb-no".into()),
            ]),
            custom_metadata: BTreeMap::from([
                ("Custom_Text_Property".into(), "Custom text here".into()),
                ("Custom_Integer_Property".into(), "17".into()),
                ("Custom_Real_Property".into(), "0.34".into()),
                ("Custom_Boolean_Property".into(), "true".into()),
            ]),
        }],
        sequences: Vec::new(), // 0-sequence media-only logging project
        custom_metadata_schema: BTreeMap::from([
            ("Custom_Text_Property".into(), "Custom Text Property".into()),
            (
                "Custom_Integer_Property".into(),
                "Custom Integer Property".into(),
            ),
            ("Custom_Real_Property".into(), "Custom Real Property".into()),
            (
                "Custom_Boolean_Property".into(),
                "Custom Boolean Property".into(),
            ),
        ]),
        custom_metadata_types: BTreeMap::from([
            (
                "Custom_Integer_Property".into(),
                CustomMetadataType::Integer,
            ),
            ("Custom_Real_Property".into(), CustomMetadataType::Real),
            (
                "Custom_Boolean_Property".into(),
                CustomMetadataType::Boolean,
            ),
        ]),
        ..Project::default()
    };

    let opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        ..Default::default()
    };
    let (xml, rep) = build_prproj_xml(&proj, &opts).expect("build media-only prproj");
    assert_eq!(rep.sequences_converted, 0);
    assert!(xml.contains("<ShotTake>5</ShotTake>"));
    assert!(xml.contains("<Scene>16</Scene>"));
    assert!(xml.contains("<LogNote>Slight wind noise</LogNote>"));
    assert!(xml.contains("<Column.PropertyBool.Good>true</Column.PropertyBool.Good>"));
    assert!(xml.contains("<Column.PropertyBool.Hide>true</Column.PropertyBool.Hide>"));
    assert!(xml.contains("<Custom_95_Integer_95_Property>17</Custom_95_Integer_95_Property>"));
    assert!(xml.contains("type=&quot;integer&quot;"));
    assert!(xml.contains("type=&quot;real&quot;"));
    assert!(xml.contains("type=&quot;boolean&quot;"));

    let rt = parse_prproj_xml(&xml, "RT").expect("parse media-only prproj");
    assert_eq!(
        rt.custom_metadata_types.get("Custom_Integer_Property"),
        Some(&CustomMetadataType::Integer)
    );
    assert_eq!(
        rt.custom_metadata_types.get("Custom_Real_Property"),
        Some(&CustomMetadataType::Real)
    );
    assert_eq!(
        rt.custom_metadata_types.get("Custom_Boolean_Property"),
        Some(&CustomMetadataType::Boolean)
    );
    let rt_bin = rt.bins.iter().find(|b| b.name == "Dailies").expect("bin");
    assert_eq!(rt_bin.label_preset_index, Some(4));
    assert_eq!(rt_bin.metadata.get("Hide").map(String::as_str), Some("true"));
    assert_eq!(
        rt_bin
            .custom_metadata
            .get("Custom_Integer_Property")
            .map(String::as_str),
        Some("20")
    );
    let rt_asset = rt
        .media_assets
        .iter()
        .find(|a| a.path == "/Media/Shot01.mov")
        .expect("asset");
    assert_eq!(rt_asset.label_preset_index, Some(9));
    assert_eq!(
        rt_asset.metadata.get("Description").map(String::as_str),
        Some("Hero exterior")
    );
    assert_eq!(
        rt_asset.metadata.get("Log Note").map(String::as_str),
        Some("Slight wind noise")
    );
    assert_eq!(rt_asset.metadata.get("Scene").map(String::as_str), Some("16"));
    assert_eq!(rt_asset.metadata.get("Shot").map(String::as_str), Some("5"));
    assert_eq!(
        rt_asset.metadata.get("Good Take").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        rt_asset.metadata.get("Hide").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        rt_asset.metadata.get("Language").map(String::as_str),
        Some("nb-no")
    );
    assert_eq!(
        rt_asset
            .custom_metadata
            .get("Custom_Real_Property")
            .map(String::as_str),
        Some("0.34")
    );
}

#[test]
fn roundtrips_premiere_source_clip_markers_abgr_colors_types_and_mark_in_out() {
    use nle_core::{
        AlphaMode, ConversionOptions, DataLevels, Marker, MarkerScope, MarkerType, MediaAsset,
        MediaKind, NleFormat, Project, Rational,
    };
    use std::collections::BTreeMap;

    let proj = Project {
        name: "PremiereSourceMarkers".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m-sm-1".into(),
            name: "MasterShot.mov".into(),
            path: "/Media/MasterShot.mov".into(),
            proxy_path: None,
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 1500,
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
            mark_in: Some(93),
            mark_out: Some(320),
            markers: vec![
                Marker {
                    frame: 100,
                    duration_frames: 1,
                    name: "Chapter Point".into(),
                    comment: "Act 1".into(),
                    color: "Orange".into(),
                    scope: MarkerScope::Clip,
                    marker_type: MarkerType::Chapter,
                    ..Default::default()
                },
                Marker {
                    frame: 200,
                    duration_frames: 75,
                    name: "Default Green".into(),
                    comment: String::new(),
                    color: "Green".into(),
                    scope: MarkerScope::Clip,
                    ..Default::default()
                },
                Marker {
                    frame: 300,
                    duration_frames: 1,
                    name: "Web Link".into(),
                    comment: String::new(),
                    color: "Red".into(),
                    scope: MarkerScope::Clip,
                    marker_type: MarkerType::WebLink,
                    extra: BTreeMap::from([
                        ("location".into(), "https://example.com".into()),
                        ("target".into(), "_blank".into()),
                    ]),
                    ..Default::default()
                },
                Marker {
                    frame: 400,
                    duration_frames: 1,
                    name: "Cue Nav".into(),
                    comment: "Cue note".into(),
                    color: "Blue".into(),
                    scope: MarkerScope::Clip,
                    marker_type: MarkerType::CuePoint,
                    extra: BTreeMap::from([
                        ("cue_point_type".into(), "Navigation".into()),
                        ("cue:ParamA".into(), "ValueA".into()),
                    ]),
                    ..Default::default()
                },
            ],
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: Vec::new(),
        ..Default::default()
    };

    let opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        include_unused_media: true,
        include_markers: true,
        ..Default::default()
    };
    let (xml, _rep) = build_prproj_xml(&proj, &opts).expect("build prproj");
    // Verify real Premiere Pro 2026 ABGR integers (Red=4281740498, Blue=4294741314, Orange=4280578025)
    assert!(xml.contains("4281740498"), "Red ABGR missing");
    assert!(xml.contains("4294741314"), "Blue ABGR missing");
    assert!(xml.contains("4280578025"), "Orange ABGR missing");

    let rt = parse_prproj_xml(&xml, "RT").expect("parse prproj");
    let a = rt
        .media_assets
        .iter()
        .find(|a| a.path == "/Media/MasterShot.mov")
        .expect("asset");
    assert_eq!(a.mark_in, Some(93));
    assert_eq!(a.mark_out, Some(320));
    assert_eq!(a.markers.len(), 4);
    assert_eq!(a.markers[0].marker_type, MarkerType::Chapter);
    assert_eq!(a.markers[0].color, "Orange");
    assert_eq!(a.markers[1].color, "Green");
    assert_eq!(a.markers[1].duration_frames, 75);
    assert_eq!(a.markers[2].marker_type, MarkerType::WebLink);
    assert_eq!(a.markers[2].color, "Red");
    assert_eq!(
        a.markers[2].extra.get("location").map(String::as_str),
        Some("https://example.com")
    );
    assert_eq!(a.markers[3].marker_type, MarkerType::CuePoint);
    assert_eq!(a.markers[3].color, "Blue");
    assert_eq!(
        a.markers[3].extra.get("cue_point_type").map(String::as_str),
        Some("Navigation")
    );
    assert_eq!(
        a.markers[3].extra.get("cue:ParamA").map(String::as_str),
        Some("ValueA")
    );
}

#[test]
fn writes_overridden_par_for_sd_pal_widescreen_and_resolves_proxy_filename_cpi() {
    use nle_core::{ConversionOptions, MediaAsset, MediaKind, NleFormat, Project};
    use std::collections::BTreeMap;

    // 1. Writer emits exact Premiere PAL 16:9 (1024,702) with <IsPAROverridden>true</IsPAROverridden>
    // and <OverriddenPAR>1024,702</OverriddenPAR> so Premiere does not revert to the container's 4:3 PAR.
    let proj = Project {
        name: "SDPalPar".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: "sd-1".into(),
            name: "Archive Interview SD".into(),
            path: "/Media/archive_sd_pal.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 720,
            height: 576,
            frame_rate: Rational::FPS_25,
            duration_frames: 1467,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: nle_core::AlphaMode::Default,
            data_levels: nle_core::DataLevels::Auto,
            pixel_aspect_ratio: Some(1024.0 / 702.0),
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };
    let opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        include_unused_media: true,
        ..Default::default()
    };
    let (xml, _) = build_prproj_xml(&proj, &opts).expect("build prproj");
    assert!(xml.contains("<OriginalPAR>1024,702</OriginalPAR>"));
    assert!(xml.contains("<OverriddenPAR>1024,702</OverriddenPAR>"));
    assert!(xml.contains("<IsPAROverridden>true</IsPAROverridden>"));

    let rt = parse_prproj_xml(&xml, "SDPalParRT").expect("parse prproj");
    let rt_par = rt.media_assets[0]
        .pixel_aspect_ratio
        .expect("roundtripped PAR");
    assert!((rt_par - 1024.0 / 702.0).abs() < 1e-4);

    // 2. Reader links <Content><ProxyMedia ObjectURef="..."/> and ignores a ClipProjectItem name
    // that equals the attached proxy filename, preferring <MasterClip><Name>.
    let mam_proxy_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45"><Node Version="1"/></Project>
  <ClipProjectItem ObjectUID="cpi-1">
<ProjectItem><Name>clip-uuid-proxy-seg0,29.mp4</Name></ProjectItem>
<MasterClip ObjectURef="mc-1"/>
  </ClipProjectItem>
  <VideoStream ObjectID="vs-full">
<FrameRect>0,0,720,576</FrameRect>
<OriginalPAR>768,702</OriginalPAR>
<IsPAROverridden>true</IsPAROverridden>
<OverriddenPAR>1024,702</OverriddenPAR>
<FrameRate>10160640000</FrameRate>
  </VideoStream>
  <VideoStream ObjectID="vs-proxy">
<FrameRect>0,0,720,576</FrameRect>
<OriginalPAR>1024,702</OriginalPAR>
<FrameRate>10160640000</FrameRate>
  </VideoStream>
  <Media ObjectUID="media-full">
<FilePath>/Media/clip-uuid.mov</FilePath>
<Title>clip-uuid.mov</Title>
<VideoStream ObjectRef="vs-full"/>
  </Media>
  <Media ObjectUID="media-proxy">
<IsProxy>true</IsProxy>
<FilePath>/Media/clip-uuid-proxy-seg0,29.mp4</FilePath>
<Title>clip-uuid-proxy-seg0,29.mp4</Title>
<VideoStream ObjectRef="vs-proxy"/>
  </Media>
  <VideoMediaSource ObjectID="vms-1">
<MediaSource>
  <Content><ProxyMedia ObjectURef="media-proxy"/></Content>
  <Media ObjectURef="media-full"/>
</MediaSource>
  </VideoMediaSource>
  <VideoClip ObjectID="vc-1">
<Clip><Source ObjectRef="vms-1"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </VideoClip>
  <MasterClip ObjectUID="mc-1">
<Name>Archive Interview SD</Name>
<Clips><Clip ObjectRef="vc-1"/></Clips>
  </MasterClip>
</PremiereData>"#;
    let parsed = parse_prproj_xml(mam_proxy_xml, "MamProxy").expect("parse mam proxy xml");
    let asset = parsed
        .media_assets
        .iter()
        .find(|a| a.path.ends_with("clip-uuid.mov"))
        .expect("full-res asset");
    assert_eq!(asset.name, "Archive Interview SD");
    assert_eq!(
        asset.proxy_path.as_deref(),
        Some("/Media/clip-uuid-proxy-seg0,29.mp4")
    );
}

#[test]
fn writes_proxy_media_audio_proxies_and_offline_reason_when_full_res_missing() {
    use nle_core::{ConversionOptions, MediaAsset, MediaKind, NleFormat, Project};
    use std::collections::BTreeMap;

    // Create a real temp proxy file on disk while pointing full-res to a non-existent volume.
    let tmp_proxy = std::env::temp_dir().join("nle_test_local_proxy_clip.mp4");
    std::fs::write(&tmp_proxy, b"fake proxy").expect("write temp proxy");
    let tmp_proxy_str = tmp_proxy.to_string_lossy().to_string();

    let proj = Project {
        name: "ProxyAndOffline".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![
            MediaAsset {
                id: "m-offline".into(),
                name: "CamA_001.MP4".into(),
                path: "/Volumes/UnmountedShare/Media/cama_001_full.mp4".into(),
                proxy_path: Some(tmp_proxy_str.clone()),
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
            },
            MediaAsset {
                id: "m-both-missing".into(),
                name: "RemoteClip.mov".into(),
                path: "/Volumes/OtherMachine/RemoteClip.mov".into(),
                proxy_path: Some("/Volumes/OtherMachine/RemoteClip_proxy.mp4".into()),
                audio_stream_channels: Vec::new(),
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
            },
        ],
        ..Default::default()
    };

    let opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        include_unused_media: true,
        ..Default::default()
    };
    let (xml, _) = build_prproj_xml(&proj, &opts).expect("build prproj");
    let _ = std::fs::remove_file(&tmp_proxy);

    // Native proxy tags emitted for both assets
    assert_eq!(xml.matches("<IsProxy>true</IsProxy>").count(), 2);
    assert_eq!(xml.matches("<ProxyMedia ObjectURef=").count(), 6); // 2 video + 4 audio (2ch each)
    assert_eq!(xml.matches("<AudioProxies Version=\"1\">").count(), 2);
    assert_eq!(xml.matches("<AudioProxy ObjectID=").count(), 4);

    // Full-res missing + local proxy on disk => <OfflineReason>1</OfflineReason> and <FilePath> omitted
    assert_eq!(xml.matches("<OfflineReason>1</OfflineReason>").count(), 1);
    assert!(xml.contains("<ActualMediaFilePath>/Volumes/UnmountedShare/Media/cama_001_full.mp4</ActualMediaFilePath>"));
    assert!(!xml.contains("<FilePath>/Volumes/UnmountedShare/Media/cama_001_full.mp4</FilePath>"));
    assert!(xml.contains(&format!("<FilePath>{tmp_proxy_str}</FilePath>")));

    // Neither path exists on disk => keep <FilePath> (no false OfflineReason on cross-machine conversion)
    assert!(xml.contains("<FilePath>/Volumes/OtherMachine/RemoteClip.mov</FilePath>"));

    // Round-trip through reader preserves both full-res paths, proxy paths, and display names
    let rt = parse_prproj_xml(&xml, "ProxyAndOfflineRT").expect("parse prproj");
    assert_eq!(rt.media_assets.len(), 2, "proxy <Media> must not duplicate assets");
    let a1 = rt
        .media_assets
        .iter()
        .find(|a| a.path == "/Volumes/UnmountedShare/Media/cama_001_full.mp4")
        .expect("offline asset");
    assert_eq!(a1.name, "CamA_001.MP4");
    assert_eq!(a1.proxy_path.as_deref(), Some(tmp_proxy_str.as_str()));
    let a2 = rt
        .media_assets
        .iter()
        .find(|a| a.path == "/Volumes/OtherMachine/RemoteClip.mov")
        .expect("remote asset");
    assert_eq!(a2.name, "RemoteClip.mov");
    assert_eq!(
        a2.proxy_path.as_deref(),
        Some("/Volumes/OtherMachine/RemoteClip_proxy.mp4")
    );
}
