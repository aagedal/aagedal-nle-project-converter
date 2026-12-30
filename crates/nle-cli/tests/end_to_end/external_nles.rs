use nle_core::{ConversionOptions, NleFormat};
use nle_effects::{UserEffectDecisions, analyze_project_effects, apply_effect_decisions};

#[test]
fn kdenlive_to_resolve_premiere_fcpxml_and_roundtrip_pipeline() {
    use nle_core::{ClipSourceKind, Rational};

    let dir = std::env::temp_dir().join("aagedal_nle_e2e_kdenlive");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Create a realistic Kdenlive 26.x project + companion .ass subtitle sidecar
    let kdenlive_path = dir.join("Edit.kdenlive");
    let ass_path = dir.join("Edit.kdenlive.ass");
    std::fs::write(
        &ass_path,
        "[Script Info]\nPlayResX: 1920\nPlayResY: 1080\nScriptType: v4.00+\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,60.00,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100.00,100.00,0.00,0.00,1,1.00,0.00,2,40,40,40,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,00:00:02.00,00:00:06.00,Default,,0,0,0,,Subtitle One\n\
         Dialogue: 0,00:00:08.00,00:00:12.00,Default,,0,0,0,,Subtitle Two\n",
    )
    .unwrap();

    let kdenlive_xml = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="en_US.UTF-8" producer="main_bin" root="/tmp" version="7.43.0">
 <profile colorspace="709" description="HD 1080p 25 fps" display_aspect_den="9" display_aspect_num="16" frame_rate_den="1" frame_rate_num="25" height="1080" progressive="1" sample_aspect_den="1" sample_aspect_num="1" width="1920"/>
 <producer id="producer0" in="00:00:00.000" out="00:05:00.000">
  <property name="length">2147483647</property>
  <property name="resource">black</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
 </producer>
 <chain id="chain_a1" out="00:00:20.000">
  <property name="length">501</property>
  <property name="resource">/Media/Interview.mxf</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="audio_index">1</property>
  <property name="astream">0</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.nb_streams">2</property>
  <property name="meta.media.0.stream.type">video</property>
  <property name="meta.media.1.stream.type">audio</property>
  <property name="meta.media.1.codec.channels">1</property>
  <property name="meta.media.1.codec.sample_rate">48000</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
 </chain>
 <playlist id="pl_a1_0">
  <property name="kdenlive:audio_track">1</property>
  <entry in="00:00:01.000" out="00:00:08.960" producer="chain_a1">
   <property name="kdenlive:id">4</property>
   <filter id="f_fadein" in="00:00:01.000" out="00:00:01.960">
    <property name="mlt_service">volume</property>
    <property name="kdenlive_id">fadein</property>
   </filter>
   <filter id="f_vol">
    <property name="level">00:00:01.000=0;00:00:05.000=-6</property>
    <property name="mlt_service">volume</property>
    <property name="kdenlive_id">volume</property>
   </filter>
  </entry>
 </playlist>
 <playlist id="pl_a1_1"/>
 <tractor id="tr_a1" in="00:00:00.000" out="00:00:07.960">
  <property name="kdenlive:audio_track">1</property>
  <track hide="video" producer="pl_a1_0"/>
  <track hide="video" producer="pl_a1_1"/>
 </tractor>
 <chain id="chain_v1" out="00:00:20.000">
  <property name="length">501</property>
  <property name="resource">/Media/Interview.mxf</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.width">1920</property>
  <property name="meta.media.height">1080</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
 </chain>
 <chain id="chain_v2" out="00:00:12.000">
  <property name="length">301</property>
  <property name="resource">/Media/BRoll.mxf</property>
  <property name="mlt_service">avformat</property>
  <property name="kdenlive:id">5</property>
  <property name="meta.media.width">1920</property>
  <property name="meta.media.height">1080</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
  <link id="link0">
   <property name="mlt_service">timeremap</property>
   <property name="pitch">0</property>
   <property name="image_mode">nearest</property>
   <property name="time_map">00:00:00.000=0;00:00:02.000=4.0;00:00:06.000=6.0</property>
  </link>
 </chain>
 <playlist id="pl_v1_0">
  <entry in="00:00:01.000" out="00:00:08.960" producer="chain_v1">
   <property name="kdenlive:id">4</property>
   <filter id="f_blur">
    <property name="mlt_service">avfilter.gblur</property>
    <property name="kdenlive_id">avfilter.gblur</property>
    <property name="av.sigma">00:00:01.000=20</property>
   </filter>
  </entry>
  <entry in="00:00:00.000" out="00:00:05.960" producer="chain_v2">
   <property name="kdenlive:id">5</property>
  </entry>
 </playlist>
 <playlist id="pl_v1_1"/>
 <tractor id="tr_v1" in="00:00:00.000" out="00:00:13.960">
  <track hide="audio" producer="pl_v1_0"/>
  <track hide="audio" producer="pl_v1_1"/>
 </tractor>
 <producer id="title1" in="00:00:00.000" out="00:00:04.960">
  <property name="length">125</property>
  <property name="mlt_service">kdenlivetitle</property>
  <property name="kdenlive:clipname">Opening Title</property>
  <property name="xmldata">&lt;kdenlivetitle duration="125" height="1080" out="124" width="1920">&lt;item type="QGraphicsTextItem">&lt;position x="500" y="400"/>&lt;content alignment="4" font="Arial" font-color="255,255,255,255" font-pixel-size="72" font-weight="700">Opening Title&lt;/content>&lt;/item>&lt;background color="0,0,0,0"/>&lt;/kdenlivetitle></property>
 </producer>
 <playlist id="pl_v2_0">
  <blank length="00:00:01.000"/>
  <entry in="00:00:00.000" out="00:00:04.960" producer="title1"/>
 </playlist>
 <playlist id="pl_v2_1"/>
 <tractor id="tr_v2" in="00:00:00.000" out="00:00:05.960">
  <track hide="audio" producer="pl_v2_0"/>
  <track hide="audio" producer="pl_v2_1"/>
 </tractor>
 <tractor id="{seq-1}" in="00:00:00.000" out="00:00:13.960">
  <property name="kdenlive:uuid">{seq-1}</property>
  <property name="kdenlive:clipname">Main Timeline</property>
  <property name="kdenlive:producer_type">17</property>
  <property name="kdenlive:maxduration">350</property>
  <property name="kdenlive:sequenceproperties.groups">[{"children":[{"data":"1:0:-1","leaf":"clip","type":"Leaf"},{"data":"0:0:-1","leaf":"clip","type":"Leaf"}],"type":"AVSplit"}]</property>
  <property name="kdenlive:sequenceproperties.guides">[{"comment":"Cut Point","pos":200,"type":3}]</property>
  <property name="kdenlive:sequenceproperties.subtitlesList">[{"file":"/stale/path/old.ass","id":0,"name":"Subtitles"}]</property>
  <track producer="producer0"/>
  <track producer="tr_a1"/>
  <track producer="tr_v1"/>
  <track producer="tr_v2"/>
  <transition id="trans_dissolve" in="00:00:07.520" out="00:00:08.480">
   <property name="a_track">0</property>
   <property name="b_track">2</property>
   <property name="mlt_service">luma</property>
   <property name="kdenlive_id">dissolve</property>
  </transition>
  <filter id="f_sub">
   <property name="mlt_service">avfilter.subtitles</property>
   <property name="internal_added">237</property>
   <property name="av.filename">Edit.kdenlive.ass</property>
  </filter>
 </tractor>
 <playlist id="main_bin">
  <property name="kdenlive:docproperties.activetimeline">{seq-1}</property>
  <entry in="00:00:00.000" out="00:00:00.000" producer="{seq-1}"/>
 </playlist>
 <tractor id="project_tr" in="00:00:00.000" out="00:00:13.960">
  <property name="kdenlive:projectTractor">1</property>
  <track in="00:00:00.000" out="00:00:13.960" producer="{seq-1}"/>
 </tractor>
</mlt>"#;
    std::fs::write(&kdenlive_path, kdenlive_xml).unwrap();

    let src_proj = nle_interchange::read_kdenlive_file(&kdenlive_path).expect("read .kdenlive");
    assert_eq!(src_proj.source_format, NleFormat::Kdenlive);
    assert_eq!(src_proj.sequences.len(), 1);
    let seq = &src_proj.sequences[0];
    assert_eq!(seq.frame_rate, Rational::FPS_25);
    assert_eq!(seq.computed_duration_frames(), 350);
    assert_eq!(seq.subtitle_tracks.len(), 1);
    assert_eq!(seq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(seq.video_tracks[1].clips[0].source_kind, ClipSourceKind::Title);

    // 1. Kdenlive -> Resolve (.drp) with recommended effect mapping
    let mut for_drp = src_proj.clone();
    let drp_plan = analyze_project_effects(&for_drp, &[], NleFormat::DaVinciResolve);
    assert!(
        drp_plan
            .effects
            .iter()
            .any(|e| e.match_name == "avfilter.gblur"
                && !e.available_targets.is_empty()),
        "expected Kdenlive avfilter.gblur rule to suggest Resolve Gaussian Blur"
    );
    apply_effect_decisions(&mut for_drp, &drp_plan, &UserEffectDecisions::default(), true);
    let drp_path = dir.join("from_kdenlive.drp");
    nle_resolve::write_drp_file(&for_drp, &drp_path, &ConversionOptions::default())
        .expect("write .drp from kdenlive");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("re-read .drp");
    assert_eq!(from_drp.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_drp.sequences[0].video_tracks[1].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(from_drp.sequences[0].subtitle_tracks[0].cues.len(), 2);

    // 2. Kdenlive -> Premiere (.prproj)
    let mut for_pr = src_proj.clone();
    let pr_plan = analyze_project_effects(&for_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(&mut for_pr, &pr_plan, &UserEffectDecisions::default(), true);
    let pr_path = dir.join("from_kdenlive.prproj");
    nle_premiere::write_prproj_file(
        &for_pr,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from kdenlive");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("re-read .prproj");
    assert_eq!(from_pr.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_pr.sequences[0].video_tracks[1].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(from_pr.sequences[0].subtitle_tracks[0].cues.len(), 2);

    // 3. Premiere -> Kdenlive (.kdenlive) round-trip
    let kdenlive_out = dir.join("from_pr.kdenlive");
    nle_interchange::write_kdenlive_file(
        &from_pr,
        &kdenlive_out,
        &ConversionOptions {
            target_format: NleFormat::Kdenlive,
            ..Default::default()
        },
    )
    .expect("write .kdenlive from premiere");
    let reread_kd = nle_interchange::read_kdenlive_file(&kdenlive_out).expect("re-read .kdenlive");
    assert_eq!(reread_kd.source_format, NleFormat::Kdenlive);
    assert_eq!(reread_kd.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(
        reread_kd.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert_eq!(reread_kd.sequences[0].subtitle_tracks[0].cues.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn avid_media_composer_project_folder_converts_to_resolve_premiere_and_fcpxml() {
    use nle_core::{
        Clip, ClipSourceKind, ConversionOptions, EffectCategory, EffectInstance, EffectParameter,
        LumetriData, MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset, MediaKind,
        NleFormat, Project, ProjectBin, Rational, ScalarKeyframe, Sequence, SequenceKind,
        TextAlignment, TextStyle, TitleData, TitleKind, Track, TrackKind, Transition,
    };
    use nle_effects::{
        UserEffectDecisions, analyze_project_effects, apply_effect_decisions,
    };
    use std::collections::BTreeMap;

    // Verify Avid effect catalog mapping + full cross-NLE conversion pipeline for Avid projects
    // (Titles, tracked Blur Mask, Color Correction, individual mono audio track trims + volume
    // keyframes + pan, and video/audio transitions).
    let dir = std::env::temp_dir().join("aagedal_nle_avid_e2e_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let avid_proj = Project {
        name: "Interlaced50i_Test".into(),
        source_format: NleFormat::AvidMediaComposer,
        source_path: Some(dir.to_string_lossy().into_owned()),
        bins: vec![ProjectBin {
            id: "avid-bin-1".into(),
            name: "Main Bin".into(),
            parent_id: None,
            media_paths: vec!["/Media/732_1758.MXF".into()],
            sequence_ids: vec!["avid-seq-1".into()],
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        media_assets: vec![MediaAsset {
            id: "avid-mob-1".into(),
            name: "732_1758".into(),
            path: "/Media/732_1758.MXF".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 505,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: Some("DNxHD / AVHD".into()),
            audio_codec: Some("Linear PCM".into()),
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
            id: "avid-seq-1".into(),
            name: "Avid Cut".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 160,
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
                    clips: vec![
                        Clip {
                            id: "avid-v1".into(),
                            name: "732_1758".into(),
                            media_id: "avid-mob-1".into(),
                            media_path: "/Media/732_1758.MXF".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 80,
                            source_in_frame: 90,
                            source_out_frame: 170,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            lumetri_effects: vec![LumetriData {
                                order: 0,
                                display_name: "Avid Color Correction".into(),
                                exposure: Some(-0.21),
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        Clip {
                            id: "avid-v2".into(),
                            name: "732_1758".into(),
                            media_id: "avid-mob-1".into(),
                            media_path: "/Media/732_1758.MXF".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 80,
                            end_frame: 160,
                            source_in_frame: 240,
                            source_out_frame: 320,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            effects: vec![EffectInstance {
                                id: "avid-fx-1".into(),
                                match_name: "EFF_PAINT_BLUR".into(),
                                display_name: "Blur Effect".into(),
                                category: EffectCategory::Blur,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: true,
                                parameters: vec![EffectParameter {
                                    id: "blurriness".into(),
                                    name: "Blurriness".into(),
                                    value: "20.00".into(),
                                    is_animated: false,
                                }],
                                masks: vec![MaskLayer {
                                    name: "Avid Blur Mask (Point A)".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.0,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.55,
                                        center_y: 0.50,
                                        radius_x: 0.12,
                                        radius_y: 0.08,
                                        rotation_deg: 0.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.55,
                                            center_y: 0.50,
                                            radius_x: 0.12,
                                            radius_y: 0.08,
                                            rotation_deg: 0.0,
                                            feather: None,
                                            homography: Some([
                                                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
                                            ]),
                                        },
                                        MaskKeyframe {
                                            time_sec: 1.0,
                                            center_x: 0.65,
                                            center_y: 0.45,
                                            radius_x: 0.12,
                                            radius_y: 0.08,
                                            rotation_deg: 0.0,
                                            feather: None,
                                            homography: Some([
                                                1.0, 0.0, 0.10, 0.0, 1.0, -0.05, 0.0, 0.0, 1.0,
                                            ]),
                                        },
                                    ],
                                }],
                            }],
                            ..Default::default()
                        },
                    ],
                    transitions: vec![Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 70,
                        end_frame: 90,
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
                    clips: vec![Clip {
                        id: "avid-title-1".into(),
                        name: "Hello World æøå".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Title,
                        start_frame: 25,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 75,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        title_data: Some(TitleData {
                            text: "Hello World æøå".into(),
                            kind: TitleKind::Basic,
                            style: TextStyle {
                                font_family: Some("Open Sans".into()),
                                font_size: Some(90.0),
                                alignment: TextAlignment::Center,
                                shadow_enabled: true,
                                ..Default::default()
                            },
                        }),
                        ..Default::default()
                    }],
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
                    audio_channels: 1,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "avid-a1".into(),
                        name: "732_1758".into(),
                        media_id: "avid-mob-1".into(),
                        media_path: "/Media/732_1758.MXF".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 85,
                        source_in_frame: 90,
                        source_out_frame: 175,
                        source_fps: Rational::FPS_25,
                        audio_channel: 0,
                        volume_db: -3.68,
                        volume_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.4,
                                value: -11.6,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: -3.68,
                                interpolation: Default::default(),
                            },
                        ],
                        ..Default::default()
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
                    audio_channels: 1,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "avid-a2".into(),
                        name: "732_1758".into(),
                        media_id: "avid-mob-1".into(),
                        media_path: "/Media/732_1758.MXF".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 12,
                        end_frame: 80,
                        source_in_frame: 102,
                        source_out_frame: 170,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        pan: 11.5,
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                },
            ],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    // 1. Avid -> DaVinci Resolve (.drp)
    let mut for_drp = avid_proj.clone();
    let drp_plan = analyze_project_effects(&for_drp, &[], NleFormat::DaVinciResolve);
    assert!(
        drp_plan
            .effects
            .iter()
            .any(|e| e.match_name == "EFF_PAINT_BLUR" && !e.available_targets.is_empty()),
        "expected Avid EFF_PAINT_BLUR rule to suggest Resolve Gaussian Blur"
    );
    apply_effect_decisions(&mut for_drp, &drp_plan, &UserEffectDecisions::default(), true);
    let drp_path = dir.join("from_avid.drp");
    nle_resolve::write_drp_file(&for_drp, &drp_path, &ConversionOptions::default())
        .expect("write .drp from avid");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("re-read .drp");
    assert_eq!(from_drp.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_drp.sequences[0].video_tracks[0].transitions.len(), 1);
    assert_eq!(
        from_drp.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert_eq!(
        from_drp.sequences[0].video_tracks[1].clips[0]
            .title_data
            .as_ref()
            .unwrap()
            .text,
        "Hello World æøå"
    );
    assert!(
        !from_drp.sequences[0].video_tracks[0].clips[1].effects[0]
            .masks
            .is_empty(),
        "Resolve .drp should preserve Avid tracked blur Power Window"
    );
    assert!(
        !from_drp.sequences[0].video_tracks[0].clips[0]
            .lumetri_effects
            .is_empty(),
        "Resolve .drp should preserve Avid Color Correction grade"
    );

    // 2. Avid -> Premiere Pro (.prproj)
    let mut for_pr = avid_proj.clone();
    let pr_plan = analyze_project_effects(&for_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(&mut for_pr, &pr_plan, &UserEffectDecisions::default(), true);
    let pr_path = dir.join("from_avid.prproj");
    nle_premiere::write_prproj_file(
        &for_pr,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from avid");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("re-read .prproj");
    assert_eq!(from_pr.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(
        from_pr.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert!(
        !from_pr.sequences[0].video_tracks[0].clips[1].effects[0]
            .masks
            .is_empty(),
        "Premiere .prproj should preserve Avid tracked blur AE.ADBE AEMask2"
    );
    assert_eq!(
        from_pr.sequences[0].audio_tracks[0].clips[0]
            .volume_keyframes
            .len(),
        2
    );

    // 3. Avid -> FCPXML (.fcpxml)
    let mut for_fcp = avid_proj;
    let fcp_plan = analyze_project_effects(&for_fcp, &[], NleFormat::FinalCutPro);
    apply_effect_decisions(&mut for_fcp, &fcp_plan, &UserEffectDecisions::default(), true);
    let fcp_path = dir.join("from_avid.fcpxml");
    nle_interchange::write_fcpxml_file(
        &for_fcp,
        &fcp_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write .fcpxml from avid");
    let fcp_xml = std::fs::read_to_string(&fcp_path).unwrap();
    assert!(fcp_xml.contains("Hello World æøå"));
    assert!(fcp_xml.contains("<filter-video-mask>"));
    assert!(fcp_xml.contains("Cross Dissolve"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn capcut_project_folder_discovers_and_converts_to_resolve_premiere_and_fcpxml() {
    use nle_core::{ClipSourceKind, ConversionOptions, NleFormat, SequenceKind};
    use nle_effects::analyze_project_effects;

    let dir = std::env::temp_dir().join("aagedal_nle_capcut_e2e_test");
    let _ = std::fs::remove_dir_all(&dir);
    let draft_root = dir.join("com.lveditor.draft");
    let proj_dir = draft_root.join("CapCutSample");
    std::fs::create_dir_all(&proj_dir).unwrap();

    let draft_info = r##"{
      "canvas_config": { "width": 1920, "height": 1080, "ratio": "original" },
      "color_space": 0,
      "duration": 8000000,
      "fps": 30.0,
      "id": "CC-MAIN-SEQ",
      "name": "CapCut E2E",
      "new_version": "195.0.0",
      "platform": { "app_version": "9.9.0", "os": "mac" },
      "time_marks": {
        "id": "TM-1",
        "mark_items": [
          { "color": "#00c1cd", "id": "M1", "time_range": { "start": 1000000, "duration": 0 }, "title": "Intro Cue" }
        ]
      },
      "materials": {
        "videos": [
          {
            "id": "MV1",
            "material_name": "Interview.mov",
            "path": "/Media/Interview.mov",
            "type": "video",
            "width": 1920,
            "height": 1080,
            "duration": 15000000,
            "has_audio": true,
            "has_sound_separated": false
          },
          {
            "id": "MV2",
            "material_name": "Broll.mov",
            "path": "/Media/Broll.mov",
            "type": "video",
            "width": 3840,
            "height": 2160,
            "duration": 10000000,
            "has_audio": true,
            "has_sound_separated": false
          }
        ],
        "speeds": [
          { "id": "SP1", "mode": 0, "speed": 0.5, "curve_speed": null }
        ],
        "transitions": [
          { "id": "TR1", "name": "Mix", "duration": 1000000, "is_overlap": true }
        ],
        "audio_fades": [
          { "id": "AF1", "fade_in_duration": 500000, "fade_out_duration": 0 }
        ],
        "vocal_separations": [
          { "id": "VS1", "choice": 1 }
        ],
        "texts": [
          {
            "id": "TX-SUB",
            "type": "subtitle",
            "language": "en-US",
            "alignment": 1,
            "font_size": 6.0,
            "text_color": "#FFFFFF",
            "content": "{\"text\":\"Welcome to the show\",\"styles\":[{\"size\":6.0}]}"
          },
          {
            "id": "TX-TITLE",
            "type": "text",
            "alignment": 1,
            "font_size": 14.0,
            "text_color": "#FFFFFF",
            "content": "{\"text\":\"Episode 01\",\"styles\":[]}"
          }
        ]
      },
      "tracks": [
        {
          "type": "video",
          "flag": 0,
          "segments": [
            {
              "id": "S1",
              "material_id": "MV1",
              "target_timerange": { "start": 0, "duration": 4000000 },
              "source_timerange": { "start": 1000000, "duration": 4000000 },
              "visible": true,
              "volume": 1.0,
              "clip": { "alpha": 1.0, "rotation": -5.0, "scale": { "x": 1.1, "y": 1.1 }, "transform": { "x": 0.0, "y": 0.0 }, "flip": { "horizontal": false, "vertical": false } },
              "extra_material_refs": ["TR1", "AF1", "VS1"]
            },
            {
              "id": "S2",
              "material_id": "MV2",
              "target_timerange": { "start": 4000000, "duration": 4000000 },
              "source_timerange": { "start": 0, "duration": 2000000 },
              "speed": 0.5,
              "visible": true,
              "volume": 0.8,
              "extra_material_refs": ["SP1"]
            }
          ]
        },
        {
          "type": "text",
          "flag": 1,
          "segments": [
            {
              "id": "SUB1",
              "material_id": "TX-SUB",
              "target_timerange": { "start": 500000, "duration": 2500000 },
              "visible": true,
              "clip": { "transform": { "x": 0.0, "y": -0.78 } }
            }
          ]
        },
        {
          "type": "text",
          "flag": 0,
          "segments": [
            {
              "id": "TIT1",
              "material_id": "TX-TITLE",
              "target_timerange": { "start": 0, "duration": 2000000 },
              "visible": true,
              "clip": { "transform": { "x": 0.0, "y": 0.0 } }
            }
          ]
        }
      ]
    }"##;

    std::fs::write(proj_dir.join("draft_info.json"), draft_info).unwrap();
    std::fs::write(
        proj_dir.join("draft_meta_info.json"),
        r#"{"draft_name":"CapCut E2E","draft_id":"CC-META-1","tm_duration":8000000,"tm_draft_modified":1796388728000000,"draft_materials":[{"type":0,"value":[{"id":"L1","file_Path":"/Media/Interview.mov","extra_info":"Interview.mov","width":1920,"height":1080,"duration":15000000,"metetype":"video"},{"id":"L2","file_Path":"/Media/Unused.mov","extra_info":"Unused.mov","width":1920,"height":1080,"duration":5000000,"metetype":"video"}]}]}"#,
    )
    .unwrap();
    std::fs::write(
        proj_dir.join("draft_virtual_store.json"),
        r#"{"draft_virtual_store":[{"type":0,"value":[{"id":"BIN1","display_name":"Selects"}]},{"type":1,"value":[{"child_id":"L1","parent_id":"BIN1"}]}]}"#,
    )
    .unwrap();

    // 1. Discover local project inside draft root
    let discovered = nle_pipeline::discover_capcut_projects_in_root(&draft_root);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name, "CapCut E2E");
    assert!(!discovered[0].is_encrypted);

    // 2. Load via unified pipeline (both folder and draft_info.json file)
    let loaded = nle_pipeline::load_project(&proj_dir).expect("load CapCut project dir");
    assert_eq!(loaded.source_format, NleFormat::CapCut);
    assert_eq!(loaded.name, "CapCut E2E");
    assert_eq!(loaded.bins.len(), 1);
    assert_eq!(loaded.bins[0].name, "Selects");
    assert_eq!(loaded.media_assets.len(), 3); // Interview, Unused, Broll
    assert_eq!(loaded.sequences[0].kind, SequenceKind::Timeline);
    assert_eq!(loaded.sequences[0].subtitle_tracks.len(), 1);
    assert_eq!(loaded.sequences[0].markers.len(), 1);

    let loaded_via_file =
        nle_pipeline::load_project(&proj_dir.join("draft_info.json")).expect("load draft_info.json");
    assert_eq!(loaded_via_file.name, "CapCut E2E");

    // 3. Effect catalog recommends Resolve Voice Isolation for CapCut.VocalSeparation
    let plan = analyze_project_effects(&loaded, &[], NleFormat::DaVinciResolve);
    assert!(
        plan.effects.iter().any(|e| {
            e.match_name == "CapCut.VocalSeparation"
                && e.available_targets
                    .iter()
                    .any(|t| t.id == "resolve.fairlight.voice_isolation")
        }),
        "expected CapCut.VocalSeparation to suggest Resolve Voice Isolation"
    );

    // 4. Convert CapCut -> DaVinci Resolve (.drp) & verify read-back
    let drp_out = dir.join("capcut_to_resolve.drp");
    nle_resolve::write_drp_file(&loaded, &drp_out, &ConversionOptions::default())
        .expect("write .drp from CapCut");
    let drp_back = nle_resolve::read_drp_file(&drp_out).expect("read .drp back");
    assert_eq!(drp_back.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(drp_back.sequences[0].subtitle_tracks.len(), 1);
    assert_eq!(drp_back.sequences[0].subtitle_tracks[0].cues.len(), 1);

    // 5. Convert CapCut -> Premiere Pro (.prproj) & verify read-back
    let pr_out = dir.join("capcut_to_premiere.prproj");
    nle_premiere::write_prproj_file(
        &loaded,
        &pr_out,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from CapCut");
    let pr_back = nle_premiere::read_prproj_file(&pr_out).expect("read .prproj back");
    assert_eq!(pr_back.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(
        pr_back.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert_eq!(pr_back.sequences[0].subtitle_tracks[0].cues.len(), 1);

    // 6. Convert CapCut -> Final Cut Pro (.fcpxml)
    let fcp_out = dir.join("capcut_to_fcp.fcpxml");
    nle_interchange::write_fcpxml_file(
        &loaded,
        &fcp_out,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write .fcpxml from CapCut");
    assert!(fcp_out.is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn openshot_e2e_pipeline_to_resolve_and_premiere() {
    let dir = crate::common::fresh_temp_dir("aagedal_nle_openshot_e2e");

    // 1. Export demo Premiere project -> OpenShot .osp -> reload via pipeline
    let demo = nle_pipeline::load_demo_project().expect("load demo project");
    let osp_path = dir.join("studio_demo.osp");
    let osp_rep = nle_pipeline::write_project(
        &demo,
        NleFormat::OpenShot,
        &osp_path,
        &ConversionOptions {
            target_format: NleFormat::OpenShot,
            ..Default::default()
        },
    )
    .expect("write studio_demo.osp");
    assert_eq!(osp_rep.target_format, NleFormat::OpenShot);
    assert!(osp_rep.video_clips_converted > 0);

    let loaded_osp = nle_pipeline::load_project(&osp_path).expect("load studio_demo.osp");
    assert_eq!(loaded_osp.source_format, NleFormat::OpenShot);
    assert_eq!(loaded_osp.sequences.len(), 1);
    assert!(!loaded_osp.sequences[0].video_tracks.is_empty());

    // 2. Analyze OpenShot effects & convert OpenShot .osp -> Resolve .drp
    let mut for_resolve = loaded_osp.clone();
    let plan_drp = analyze_project_effects(&for_resolve, &[], NleFormat::DaVinciResolve);
    apply_effect_decisions(
        &mut for_resolve,
        &plan_drp,
        &UserEffectDecisions::default(),
        true,
    );
    let drp_path = dir.join("from_openshot.drp");
    let drp_rep = nle_pipeline::write_project(
        &for_resolve,
        NleFormat::DaVinciResolve,
        &drp_path,
        &ConversionOptions::default(),
    )
    .expect("convert .osp -> .drp");
    assert_eq!(drp_rep.sequences_converted, 1);
    assert!(drp_rep.video_clips_converted > 0);
    let reread_drp = nle_pipeline::load_project(&drp_path).expect("re-read .drp");
    assert!(!reread_drp.sequences[0].video_tracks.is_empty());

    // 3. Convert OpenShot .osp -> Premiere .prproj
    let mut for_pr = loaded_osp.clone();
    let plan_pr = analyze_project_effects(&for_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(
        &mut for_pr,
        &plan_pr,
        &UserEffectDecisions::default(),
        true,
    );
    let pr_path = dir.join("from_openshot.prproj");
    let pr_rep = nle_pipeline::write_project(
        &for_pr,
        NleFormat::PremierePro,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("convert .osp -> .prproj");
    assert_eq!(pr_rep.sequences_converted, 1);
    assert!(pr_rep.video_clips_converted > 0);
    let reread_pr = nle_pipeline::load_project(&pr_path).expect("re-read .prproj");
    assert!(!reread_pr.sequences[0].video_tracks.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shotcut_e2e_pipeline_roundtrip_and_to_resolve_kdenlive() {
    let dir = crate::common::fresh_temp_dir("aagedal_nle_shotcut_e2e");

    // 1. Export demo Premiere project -> Shotcut .mlt -> reload via pipeline
    let demo = nle_pipeline::load_demo_project().expect("load demo project");
    let mlt_path = dir.join("studio_demo.mlt");
    let mlt_rep = nle_pipeline::write_project(
        &demo,
        NleFormat::Shotcut,
        &mlt_path,
        &ConversionOptions {
            target_format: NleFormat::Shotcut,
            ..Default::default()
        },
    )
    .expect("write studio_demo.mlt");
    assert_eq!(mlt_rep.target_format, NleFormat::Shotcut);
    assert!(mlt_rep.video_clips_converted > 0);

    let loaded = nle_pipeline::load_project(&mlt_path).expect("load studio_demo.mlt");
    assert_eq!(loaded.source_format, NleFormat::Shotcut);
    assert_eq!(loaded.sequences.len(), 1);
    assert!(!loaded.sequences[0].video_tracks.is_empty());
    let clip_count = |p: &nle_core::Project| -> usize {
        p.sequences[0]
            .video_tracks
            .iter()
            .map(|t| t.clips.len())
            .sum()
    };
    assert_eq!(clip_count(&loaded), mlt_rep.video_clips_converted);

    // 2. Shotcut .mlt -> Resolve .drp
    let mut for_resolve = loaded.clone();
    let plan_drp = analyze_project_effects(&for_resolve, &[], NleFormat::DaVinciResolve);
    apply_effect_decisions(
        &mut for_resolve,
        &plan_drp,
        &UserEffectDecisions::default(),
        true,
    );
    let drp_path = dir.join("from_shotcut.drp");
    let drp_rep = nle_pipeline::write_project(
        &for_resolve,
        NleFormat::DaVinciResolve,
        &drp_path,
        &ConversionOptions::default(),
    )
    .expect("convert .mlt -> .drp");
    assert_eq!(drp_rep.sequences_converted, 1);
    assert!(drp_rep.video_clips_converted > 0);

    // 3. Shotcut .mlt -> Kdenlive, and make sure a Kdenlive document is not mistaken for Shotcut.
    let kden_path = dir.join("from_shotcut.kdenlive");
    nle_pipeline::write_project(
        &loaded,
        NleFormat::Kdenlive,
        &kden_path,
        &ConversionOptions {
            target_format: NleFormat::Kdenlive,
            ..Default::default()
        },
    )
    .expect("convert .mlt -> .kdenlive");
    let kden_as_mlt = dir.join("kdenlive_render.mlt");
    std::fs::copy(&kden_path, &kden_as_mlt).unwrap();
    let reread = nle_pipeline::load_project(&kden_as_mlt).expect("load kdenlive .mlt");
    assert_eq!(reread.source_format, NleFormat::Kdenlive);

    let _ = std::fs::remove_dir_all(&dir);
}
