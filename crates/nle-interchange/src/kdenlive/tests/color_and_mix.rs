use super::super::*;
use nle_core::*;
use std::collections::BTreeMap;

#[test]
fn parses_mlt7_eased_keyframes_alphaspot_mask_bezier_curves_lut_and_native_disabled_clips() {
    let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="C" producer="main_bin" version="7.43.0">
 <profile frame_rate_den="1" frame_rate_num="25" height="1080" progressive="1" width="1920"/>
 <producer id="producer0" in="00:00:00.000" out="00:00:10.000">
  <property name="resource">black</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
 </producer>
 <chain id="chain_v_disabled" out="00:00:10.000">
  <property name="length">250</property>
  <property name="resource">/Media/clip.mp4</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
  <property name="set.test_image">1</property>
  <property name="set.test_audio">1</property>
 </chain>
 <chain id="chain_v_fx" out="00:00:10.000">
  <property name="length">250</property>
  <property name="resource">/Media/clip.mp4</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
  <property name="set.test_image">0</property>
  <property name="set.test_audio">1</property>
 </chain>
 <playlist id="playlist0">
  <entry in="00:00:00.000" out="00:00:03.960" producer="chain_v_fx">
   <filter id="f0">
    <property name="mlt_service">qtblend</property>
    <property name="kdenlive_id">qtblend</property>
    <property name="rect">00:00:00.000$=0 0 1920 1080 1;00:00:02.000h=192 108 1536 864 0.5;00:00:03.000C=0 0 1920 1080 1</property>
   </filter>
   <filter id="f1">
    <property name="mlt_service">mask_start</property>
    <property name="kdenlive_id">mask_start-frei0r.alphaspot</property>
    <property name="filter">frei0r.alphaspot</property>
    <property name="filter.Shape">0.38</property>
    <property name="filter.Position X">00:00:00.000=0.4;00:00:02.000h=0.6</property>
    <property name="filter.Position Y">0.5</property>
    <property name="filter.Size X">0.2</property>
    <property name="filter.Size Y">0.15</property>
    <property name="filter.Min">1</property>
    <property name="filter.Max">0</property>
   </filter>
   <filter id="f2">
    <property name="mlt_service">frei0r.pixeliz0r</property>
    <property name="kdenlive_id">frei0r.pixeliz0r</property>
   </filter>
   <filter id="f3">
    <property name="mlt_service">mask_apply</property>
    <property name="kdenlive_id">mask_apply</property>
   </filter>
   <filter id="f4">
    <property name="mlt_service">frei0r.curves</property>
    <property name="kdenlive_id">frei0r.bezier_curves</property>
    <property name="0">0.5</property>
    <property name="5">-1;-1#0;0#0.1;0.1|0.4;0.5#0.5;0.65#0.6;0.8|0.9;0.9#1;1#2;2</property>
   </filter>
   <filter id="f5">
    <property name="mlt_service">avfilter.lut3d</property>
    <property name="kdenlive_id">avfilter.lut3d</property>
    <property name="av.file">/LUTs/Film2383.cube</property>
   </filter>
  </entry>
  <entry in="00:00:00.000" out="00:00:01.960" producer="chain_v_disabled"/>
 </playlist>
 <playlist id="playlist1"/>
 <tractor id="tractor0" in="00:00:00.000" out="00:00:05.960">
  <track hide="audio" producer="playlist0"/>
  <track hide="audio" producer="playlist1"/>
 </tractor>
 <tractor id="{seq-eased}" in="00:00:00.000" out="00:00:05.960">
  <property name="kdenlive:uuid">{seq-eased}</property>
  <property name="kdenlive:clipname">EasedSeq</property>
  <property name="kdenlive:producer_type">17</property>
  <track producer="producer0"/>
  <track producer="tractor0"/>
 </tractor>
 <playlist id="main_bin">
  <property name="kdenlive:docproperties.version">1.1</property>
  <property name="kdenlive:docproperties.patchversion">1</property>
  <entry in="00:00:00.000" out="00:00:00.000" producer="{seq-eased}"/>
 </playlist>
 <tractor id="tractor_proj">
  <property name="kdenlive:projectTractor">1</property>
  <track producer="{seq-eased}"/>
 </tractor>
</mlt>"#;

    let proj = parse_kdenlive_str(xml, "EasedTest").expect("parse");
    let v1 = &proj.sequences[0].video_tracks[0];
    assert_eq!(v1.clips.len(), 2);

    // MLT 7 eased keyframes (`$=`, `h=`, `C=`) parsed accurately
    let c0 = &v1.clips[0];
    assert!(c0.enabled);
    assert_eq!(c0.opacity_keyframes.len(), 3);
    assert!((c0.opacity_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((c0.opacity_keyframes[1].value - 50.0).abs() < 0.5);
    assert!((c0.opacity_keyframes[2].time_sec - 3.0).abs() < 1e-3);

    // Alphaspot ellipse mask with keyframed X + inverted Min > Max attached to pixeliz0r
    assert_eq!(c0.effects.len(), 1);
    assert_eq!(c0.effects[0].match_name, "frei0r.pixeliz0r");
    assert_eq!(c0.effects[0].masks.len(), 1);
    let am = &c0.effects[0].masks[0];
    assert!(am.inverted);
    assert!(matches!(am.geometry, MaskGeometry::Ellipse { .. }));
    assert_eq!(am.keyframes.len(), 2);
    assert!((am.keyframes[1].center_x - 0.6).abs() < 1e-3);

    // Bezier curves + 3D LUT parsed into LumetriData
    assert_eq!(c0.lumetri_effects.len(), 1);
    let g = &c0.lumetri_effects[0];
    let curves = g.curves.as_ref().expect("bezier curves");
    assert_eq!(curves.luma.len(), 3);
    assert!((curves.luma[1].y - 0.65).abs() < 1e-3);
    assert!(g.unmapped_controls.iter().any(|s| s.contains("Film2383.cube")));

    // Native Kdenlive disabled clip (`set.test_image=1`) without `kdenlive:disabled`
    assert!(!v1.clips[1].enabled);
}

#[test]
fn utf8_color_resource_does_not_panic() {
    let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="C" producer="main_bin" version="7.28.0">
 <profile frame_rate_den="1" frame_rate_num="25" height="1080" progressive="1" width="1920"/>
 <producer id="producer0" in="00:00:00.000" out="00:00:05.000">
  <property name="resource">black</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
 </producer>
 <producer id="c1" in="00:00:00.000" out="00:00:01.000">
  <property name="resource">0x€€aa</property>
  <property name="mlt_service">color</property>
 </producer>
 <producer id="c2" in="00:00:00.000" out="00:00:01.000">
  <property name="resource">0x€€</property>
  <property name="mlt_service">color</property>
 </producer>
 <producer id="c3" in="00:00:00.000" out="00:00:01.000">
  <property name="resource">#€€aa</property>
  <property name="mlt_service">color</property>
 </producer>
 <producer id="c4" in="00:00:00.000" out="00:00:01.000">
  <property name="resource">#€€</property>
  <property name="mlt_service">color</property>
 </producer>
 <producer id="c5" in="00:00:00.000" out="00:00:01.000">
  <property name="resource">0x112233ff</property>
  <property name="mlt_service">color</property>
 </producer>
 <playlist id="pl0">
  <entry in="00:00:00.000" out="00:00:00.960" producer="c1"/>
  <entry in="00:00:00.000" out="00:00:00.960" producer="c2"/>
  <entry in="00:00:00.000" out="00:00:00.960" producer="c3"/>
  <entry in="00:00:00.000" out="00:00:00.960" producer="c4"/>
  <entry in="00:00:00.000" out="00:00:00.960" producer="c5"/>
 </playlist>
 <tractor id="t0"><track hide="audio" producer="pl0"/></tractor>
 <tractor id="{seq-utf8}">
  <property name="kdenlive:uuid">{seq-utf8}</property>
  <property name="kdenlive:producer_type">17</property>
  <track producer="producer0"/>
  <track producer="t0"/>
 </tractor>
 <playlist id="main_bin">
  <entry in="00:00:00.000" out="00:00:00.000" producer="{seq-utf8}"/>
 </playlist>
</mlt>"#;

    let proj = parse_kdenlive_str(xml, "Utf8Colors").expect("must not panic on utf-8 hex");
    let clips = &proj.sequences[0].video_tracks[0].clips;
    assert_eq!(clips.len(), 5);
    for c in &clips[0..4] {
        assert_eq!(c.solid_color.as_ref().unwrap().color_rgb, [0, 0, 0]);
    }
    assert_eq!(clips[4].solid_color.as_ref().unwrap().color_rgb, [0x11, 0x22, 0x33]);
}

#[test]
fn colortemperature_sign_and_invalid_option_removed() {
    let dir = std::env::temp_dir().join("aagedal_nle_kdenlive_colortemp_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let make_clip = |id: &str, start: i64, end: i64, temp: f64| Clip {
        id: id.into(),
        name: format!("{id}.mov"),
        media_id: "m1".into(),
        media_path: "/Media/temp.mov".into(),
        media_kind: MediaKind::Video,
        start_frame: start,
        end_frame: end,
        source_in_frame: 0,
        source_out_frame: end - start,
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        lumetri_effects: vec![LumetriData {
            order: 0,
            display_name: "Temp".into(),
            temperature: Some(temp),
            ..Default::default()
        }],
        ..Default::default()
    };

    let proj = Project {
        name: "TempSign".into(),
        source_format: NleFormat::PremierePro,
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
                clips: vec![
                    make_clip("warm", 0, 50, 40.0),
                    make_clip("cool", 50, 100, -40.0),
                ],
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

    let out_path = dir.join("temp.kdenlive");
    write_kdenlive_file(&proj, &out_path, &ConversionOptions::default()).expect("write");
    let xml = std::fs::read_to_string(&out_path).unwrap();
    // Positive canonical temperature = warm (< 6500K: 5100.0); negative = cool (> 6500K: 7900.0)
    assert!(xml.contains("<property name=\"av.temperature\">5100.0</property>"));
    assert!(xml.contains("<property name=\"av.temperature\">7900.0</property>"));
    assert!(!xml.contains("<property name=\"av.saturation\">0.5</property>"));

    let reread = read_kdenlive_file(&out_path).expect("reread");
    let clips = &reread.sequences[0].video_tracks[0].clips;
    assert!((clips[0].lumetri_effects[0].temperature.unwrap() - 40.0).abs() < 0.2);
    assert!((clips[1].lumetri_effects[0].temperature.unwrap() - (-40.0)).abs() < 0.2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn masked_color_grade_preserved_with_co_located_effect_and_disabled_color_filter() {
    let spline = r#"{"0000":[[[0.2,0.2],[0.2,0.2],[0.2,0.2]],[[0.8,0.2],[0.8,0.2],[0.8,0.2]],[[0.5,0.8],[0.5,0.8],[0.5,0.8]]]}"#;
    let xml = format!(
        r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="C" producer="main_bin" version="7.28.0">
 <profile frame_rate_den="1" frame_rate_num="25" height="1080" progressive="1" width="1920"/>
 <producer id="producer0" in="00:00:00.000" out="00:00:05.000">
  <property name="resource">black</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
 </producer>
 <chain id="chain0" out="00:00:05.000">
  <property name="length">125</property>
  <property name="resource">/Media/clip.mp4</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
 </chain>
 <playlist id="pl0">
  <entry in="00:00:00.000" out="00:00:01.960" producer="chain0">
   <filter id="f0">
    <property name="mlt_service">mask_start</property>
    <property name="kdenlive_id">mask_start-rotoscoping</property>
    <property name="filter">rotoscoping</property>
    <property name="filter.spline">{spline}</property>
   </filter>
   <filter id="f1">
    <property name="mlt_service">avfilter.gblur</property>
    <property name="kdenlive_id">avfilter.gblur</property>
    <property name="av.sigma">12</property>
   </filter>
   <filter id="f2">
    <property name="mlt_service">avfilter.exposure</property>
    <property name="kdenlive_id">avfilter.exposure</property>
    <property name="av.exposure">0.8</property>
   </filter>
   <filter id="f3">
    <property name="mlt_service">mask_apply</property>
    <property name="kdenlive_id">mask_apply</property>
   </filter>
   <filter id="f4">
    <property name="mlt_service">mask_start</property>
    <property name="kdenlive_id">mask_start-rotoscoping</property>
    <property name="filter">rotoscoping</property>
    <property name="filter.spline">{spline}</property>
   </filter>
   <filter id="f5">
    <property name="mlt_service">avfilter.eq</property>
    <property name="kdenlive_id">avfilter.eq</property>
    <property name="av.contrast">1.5</property>
    <property name="disable">1</property>
   </filter>
   <filter id="f6">
    <property name="mlt_service">avfilter.vibrance</property>
    <property name="kdenlive_id">avfilter.vibrance</property>
    <property name="av.intensity">0.6</property>
   </filter>
   <filter id="f7">
    <property name="mlt_service">mask_apply</property>
    <property name="kdenlive_id">mask_apply</property>
   </filter>
  </entry>
 </playlist>
 <tractor id="t0"><track hide="audio" producer="pl0"/></tractor>
 <tractor id="{{seq-masked}}">
  <property name="kdenlive:uuid">{{seq-masked}}</property>
  <property name="kdenlive:producer_type">17</property>
  <track producer="producer0"/>
  <track producer="t0"/>
 </tractor>
 <playlist id="main_bin">
  <entry in="00:00:00.000" out="00:00:00.000" producer="{{seq-masked}}"/>
 </playlist>
</mlt>"#
    );

    let proj = parse_kdenlive_str(&xml, "MaskedCoLocated").expect("parse");
    let clip = &proj.sequences[0].video_tracks[0].clips[0];

    // First mask block: BOTH gblur AND masked exposure grade received the mask
    assert_eq!(clip.effects.len(), 1);
    assert_eq!(clip.effects[0].match_name, "avfilter.gblur");
    assert_eq!(clip.effects[0].masks.len(), 1);

    // Second mask block: disabled avfilter.eq did NOT leak into clip.effects, and vibrance grade got the mask
    assert_eq!(clip.lumetri_effects.len(), 2);
    assert!((clip.lumetri_effects[0].exposure.unwrap() - 0.8).abs() < 1e-4);
    assert_eq!(clip.lumetri_effects[0].masks.len(), 1);
    assert!((clip.lumetri_effects[1].vibrance.unwrap() - 30.0).abs() < 1e-3);
    assert_eq!(clip.lumetri_effects[1].masks.len(), 1);
}

#[test]
fn alternating_video_same_track_mixes_use_a0_b1_and_inclusive_out() {
    let dir = std::env::temp_dir().join("aagedal_nle_kdenlive_alt_mix_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let make_clip = |id: &str, start: i64, end: i64| Clip {
        id: id.into(),
        name: format!("{id}.mov"),
        media_id: "m1".into(),
        media_path: "/Media/mix.mov".into(),
        media_kind: MediaKind::Video,
        start_frame: start,
        end_frame: end,
        source_in_frame: 50,
        source_out_frame: 50 + (end - start),
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        ..Default::default()
    };

    let proj = Project {
        name: "AltMix".into(),
        source_format: NleFormat::PremierePro,
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                clips: vec![
                    make_clip("c1", 0, 100),
                    make_clip("c2", 100, 200),
                    make_clip("c3", 200, 300),
                    make_clip("c4", 300, 400),
                    make_clip("c5", 400, 500),
                ],
                transitions: vec![
                    Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 90,
                        end_frame: 110,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 190,
                        end_frame: 210,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Wipe".into(),
                        effect_id: "Wipe".into(),
                        start_frame: 290,
                        end_frame: 310,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Wipe".into(),
                        effect_id: "Wipe".into(),
                        start_frame: 390,
                        end_frame: 410,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                ],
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

    let out_path = dir.join("alt_mixes.kdenlive");
    write_kdenlive_file(&proj, &out_path, &ConversionOptions::default()).expect("write");
    let xml = std::fs::read_to_string(&out_path).unwrap();

    // Never emit a_track=1 > b_track=0
    assert!(!xml.contains("<property name=\"a_track\">1</property>"));
    // Cut 2 (reversed luma) emits reverse=1
    assert!(xml.contains("<property name=\"reverse\">1</property>"));
    // Cut 3 (forward composite) & Cut 4 (reversed composite) emit forward & inverted geometry
    assert!(xml.contains("0=0% 0% 100% 100% 0%;-1=0% 0% 100% 100% 100%"));
    assert!(xml.contains("0=0% 0% 100% 100% 100%;-1=0% 0% 100% 100% 0%"));
    // Inclusive out for [90, 110) is frame 109 (00:00:04.360), not exclusive 110 (00:00:04.400)
    assert!(xml.contains("in=\"00:00:03.600\" out=\"00:00:04.360\""));

    let reread = read_kdenlive_file(&out_path).expect("reread");
    let rv = &reread.sequences[0].video_tracks[0];
    assert_eq!(rv.clips.len(), 5);
    assert_eq!(rv.transitions.len(), 4);
    assert_eq!((rv.transitions[0].start_frame, rv.transitions[0].end_frame), (90, 110));
    assert_eq!((rv.transitions[1].start_frame, rv.transitions[1].end_frame), (190, 210));
    assert_eq!((rv.transitions[2].start_frame, rv.transitions[2].end_frame), (290, 310));
    assert_eq!((rv.transitions[3].start_frame, rv.transitions[3].end_frame), (390, 410));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mix_left_extension_preserves_keyframe_origin_retimed_exclusion_and_av_link_groups() {
    let dir = std::env::temp_dir().join("aagedal_nle_kdenlive_mix_kf_grp_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let proj = Project {
        name: "MixKfGrp".into(),
        source_format: NleFormat::PremierePro,
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 300,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                clips: vec![
                    Clip {
                        id: "v1".into(),
                        name: "A.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/A.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 50,
                        source_out_frame: 150,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        link_group_id: Some("grp-1".into()),
                        ..Default::default()
                    },
                    Clip {
                        id: "v2".into(),
                        name: "A.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/A.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 50,
                        source_out_frame: 150,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        link_group_id: Some("grp-2".into()),
                        fade_in_frames: 12,
                        motion: MotionTransform {
                            position_x: 0.0,
                            position_y: 0.0,
                            position_keyframes: vec![
                                PointKeyframe {
                                    time_sec: 0.0,
                                    x: 0.0,
                                    y: 0.0,
                                    interpolation: Default::default(),
                                },
                                PointKeyframe {
                                    time_sec: 2.0,
                                    x: 0.2,
                                    y: -0.1,
                                    interpolation: Default::default(),
                                },
                            ],
                            has_keyframes: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    Clip {
                        id: "v3_retime".into(),
                        name: "A.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/A.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 200,
                        end_frame: 300,
                        source_in_frame: 50,
                        source_out_frame: 250,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 200.0,
                        ..Default::default()
                    },
                ],
                transitions: vec![
                    Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 90,
                        end_frame: 110,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 190,
                        end_frame: 210,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "A1".into(),
                audio_channels: 2,
                clips: vec![
                    Clip {
                        id: "a1".into(),
                        name: "A.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/A.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 50,
                        source_out_frame: 150,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        link_group_id: Some("grp-1".into()),
                        ..Default::default()
                    },
                    Clip {
                        id: "a2".into(),
                        name: "A.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/A.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 50,
                        source_out_frame: 150,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        link_group_id: Some("grp-2".into()),
                        volume_db: -3.0,
                        volume_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: -3.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: -12.0,
                                interpolation: Default::default(),
                            },
                        ],
                        ..Default::default()
                    },
                ],
                transitions: Vec::new(),
                ..Default::default()
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let out_path = dir.join("mix_kf_grp.kdenlive");
    write_kdenlive_file(&proj, &out_path, &ConversionOptions::default()).expect("write");

    let reread = read_kdenlive_file(&out_path).expect("reread");
    let rv = &reread.sequences[0].video_tracks[0];
    let ra = &reread.sequences[0].audio_tracks[0];

    // V2 was left-extended for the mix (playlist entry start 90 -> trimmed back to 100),
    // while A2 stayed at 100. Their A/V link group MUST survive round-trip!
    assert_eq!((rv.clips[1].start_frame, rv.clips[1].end_frame), (100, 200));
    assert!(rv.clips[1].link_group_id.is_some());
    assert_eq!(rv.clips[1].link_group_id, ra.clips[1].link_group_id);

    // V2 keyframes & fade-in must remain anchored at logical clip start (0.0s & 2.0s)
    assert_eq!(rv.clips[1].fade_in_frames, 12);
    assert_eq!(rv.clips[1].motion.position_keyframes.len(), 2);
    assert!((rv.clips[1].motion.position_keyframes[0].time_sec - 0.0).abs() < 1e-3);
    assert!((rv.clips[1].motion.position_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((rv.clips[1].motion.position_keyframes[1].x - 0.2).abs() < 0.01);

    // V3 (200% constant retime) was excluded from dual-playlist left-extension so source_in stays synced
    assert_eq!(rv.clips[2].start_frame, 200);
    assert_eq!(rv.clips[2].end_frame, 300);
    assert!((rv.clips[2].speed_percent - 200.0).abs() < 0.1);
    assert_eq!(rv.clips[2].source_in_frame, 50);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parses_huesaturation_av_saturation_default_colors_bezier_alpha_exclusion_and_aliases() {
    let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="C" producer="main_bin" version="7.28.0">
 <profile frame_rate_den="1" frame_rate_num="25" height="1080" progressive="1" width="1920"/>
 <producer id="producer0" in="00:00:00.000" out="00:00:05.000">
  <property name="resource">black</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
 </producer>
 <chain id="chain0" out="00:00:05.000">
  <property name="length">125</property>
  <property name="resource">/Media/clip.mp4</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
 </chain>
 <playlist id="pl0">
  <entry in="00:00:00.000" out="00:00:01.960" producer="chain0">
   <filter id="f_hs_default">
    <property name="mlt_service">avfilter.huesaturation</property>
    <property name="kdenlive_id">avfilter.huesaturation</property>
    <property name="av.saturation">0.25</property>
   </filter>
   <filter id="f_hs_flags">
    <property name="mlt_service">avfilter.huesaturation</property>
    <property name="kdenlive_id">avfilter.huesaturation</property>
    <property name="av.colors">r+y+g+c+b+m+a</property>
    <property name="av.hue">20</property>
   </filter>
   <filter id="f_hs_red_only">
    <property name="mlt_service">avfilter.huesaturation</property>
    <property name="kdenlive_id">avfilter.huesaturation</property>
    <property name="av.colors">r</property>
    <property name="av.hue">-30</property>
   </filter>
   <filter id="f_bez_alpha">
    <property name="mlt_service">frei0r.curves</property>
    <property name="kdenlive_id">frei0r.bezier_curves</property>
    <property name="0">0.3</property>
    <property name="5">-1;-1#0;0#0.1;0.1|0.4;0.8#0.5;0.9#0.6;0.95|0.9;0.9#1;1#2;2</property>
   </filter>
   <filter id="f_curves_aliases">
    <property name="mlt_service">avfilter.curves</property>
    <property name="kdenlive_id">avfilter.curves</property>
    <property name="av.m">0/0 0.5/0.55 1/1</property>
    <property name="av.red">0/0 1/0.9</property>
    <property name="av.green">0/0.1 1/1</property>
    <property name="av.blue">0/0 0.5/0.4 1/1</property>
   </filter>
   <filter id="f_unsharp_alias">
    <property name="mlt_service">avfilter.unsharp</property>
    <property name="kdenlive_id">avfilter.unsharp</property>
    <property name="av.luma_amount">0.75</property>
   </filter>
   <filter id="f_anchor_pct">
    <property name="mlt_service">qtblend</property>
    <property name="kdenlive_id">qtblend</property>
    <property name="rotate_anchor">00:00:00.000=25% 75%</property>
   </filter>
  </entry>
 </playlist>
 <tractor id="t0"><track hide="audio" producer="pl0"/></tractor>
 <tractor id="{seq-aliases}">
  <property name="kdenlive:uuid">{seq-aliases}</property>
  <property name="kdenlive:producer_type">17</property>
  <track producer="producer0"/>
  <track producer="t0"/>
 </tractor>
 <playlist id="main_bin">
  <entry in="00:00:00.000" out="00:00:00.000" producer="{seq-aliases}"/>
 </playlist>
</mlt>"#;

    let proj = parse_kdenlive_str(xml, "Aliases").expect("parse");
    let clip = &proj.sequences[0].video_tracks[0].clips[0];

    // Global huesaturation (omitted av.colors + r+y+g+c+b+m+a), curve aliases, and av.luma_amount
    assert_eq!(clip.lumetri_effects.len(), 1);
    let g = &clip.lumetri_effects[0];
    assert!((g.saturation.unwrap() - 125.0).abs() < 0.1);
    assert!((g.hue.unwrap() - 20.0).abs() < 0.1);
    assert!((g.sharpen.unwrap() - 50.0).abs() < 0.1);
    let curves = g.curves.as_ref().expect("curves");
    // Bezier alpha channel 0.3 did NOT overwrite curves.luma (which is 0.55 from av.m)
    assert_eq!(curves.luma.len(), 3);
    assert!((curves.luma[1].y - 0.55).abs() < 1e-3);
    assert_eq!(curves.red.len(), 2);
    assert_eq!(curves.green.len(), 2);
    assert_eq!(curves.blue.len(), 3);

    // Both selective huesaturation (`av.colors=r`) AND alpha bezier curve (`0=0.3`) stay as raw EffectInstances
    assert_eq!(clip.effects.len(), 2);
    assert!(clip.effects.iter().any(|e| e.match_name == "avfilter.huesaturation"));
    assert!(clip.effects.iter().any(|e| e.match_name == "frei0r.bezier_curves"));

    // Percentage rotate_anchor parsed accurately: (25%, 75%) -> (-0.25, +0.25) in canonical +Y-down anchor coords
    assert!((clip.motion.anchor_x - (-0.25)).abs() < 1e-4);
    assert!((clip.motion.anchor_y - 0.25).abs() < 1e-4);
}

#[test]
fn handles_roto_pre_in_keyframes_pad_width_nan_guards_standalone_masks_labels_and_active_uuid() {
    // 1. Pre-in rotoscoping keyframes do not collide with post-in keyframes & pick base at entry_in
    let mut props = BTreeMap::new();
    props.insert(
        "spline".into(),
        r#"{"25":[[[0.1,0.1],[0.1,0.1],[0.1,0.1]],[[0.2,0.1],[0.2,0.1],[0.2,0.1]],[[0.15,0.2],[0.15,0.2],[0.15,0.2]]],"50":[[[0.4,0.4],[0.4,0.4],[0.4,0.4]],[[0.6,0.4],[0.6,0.4],[0.6,0.4]],[[0.5,0.6],[0.5,0.6],[0.5,0.6]]],"75":[[[0.7,0.7],[0.7,0.7],[0.7,0.7]],[[0.9,0.7],[0.9,0.7],[0.9,0.7]],[[0.8,0.9],[0.8,0.9],[0.8,0.9]]]}"#.into(),
    );
    props.insert("feather".into(), "NaN".into());
    let parsed = color_masks::parse_rotoscoping_mask(
        &props,
        "",
        50,
        Rational::FPS_25,
        1920.0,
        1080.0,
        false,
        "Roto",
    )
    .expect("parsed roto");
    assert_eq!(parsed.feather, 0.0);
    // Base geometry picked frame 50 (center ~0.5), not pre-in frame 25 (center ~0.15)
    let (bcx, _, _, _, _) = parsed.geometry.bounding_center_and_radii_in_frame(1920.0, 1080.0);
    assert!((bcx - 0.5).abs() < 0.05, "expected ~0.5, got {bcx}");
    // Keyframes sorted [0.0s (frame 50), 1.0s (frame 75)] without pre-in collision at 1.0s
    assert_eq!(parsed.keyframes.len(), 2);
    assert!((parsed.keyframes[0].time_sec - 0.0).abs() < 1e-4);
    assert!((parsed.keyframes[0].center_x - 0.5).abs() < 0.05);
    assert!((parsed.keyframes[1].time_sec - 1.0).abs() < 1e-4);
    assert!((parsed.keyframes[1].center_x - 0.8).abs() < 0.05);

    // 2. pad_width covers keyframe frames past entry_out_f so JSON keys sort consistently
    let long_kf_mask = MaskLayer {
        name: "Wide".into(),
        blend_mode: MaskBlendMode::Add,
        inverted: false,
        enabled: true,
        opacity: 100.0,
        feather: f64::NAN,
        expansion: 0.0,
        geometry: MaskGeometry::Ellipse {
            center_x: 0.5,
            center_y: 0.5,
            radius_x: 0.1,
            radius_y: 0.1,
            rotation_deg: 0.0,
        },
        keyframes: vec![
            MaskKeyframe {
                time_sec: 0.0,
                center_x: 0.4,
                center_y: 0.5,
                radius_x: 0.1,
                radius_y: 0.1,
                rotation_deg: 0.0,
                feather: None,
                homography: None,
            },
            MaskKeyframe {
                time_sec: 6.0, // frame 150 > entry_out_f 50
                center_x: 0.6,
                center_y: 0.5,
                radius_x: 0.1,
                radius_y: 0.1,
                rotation_deg: 0.0,
                feather: None,
                homography: None,
            },
        ],
    };
    let spline_json = color_masks::build_rotoscoping_spline_json(
        &long_kf_mask,
        0,
        50,
        1920.0,
        1080.0,
        Rational::FPS_25,
    )
    .expect("spline json");
    assert!(spline_json.contains("\"000\""));
    assert!(spline_json.contains("\"150\""));

    // 3. Standalone disabled frei0r.alphaspot, single anchor keyframe, Red/Pink labels, NaN guards,
    //    and active_uuid wired to opensequences + projectTractor
    let dir = std::env::temp_dir().join("aagedal_nle_kdenlive_misc_fixes_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let seq1_id = "{aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa}";
    let seq2_id = "{bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb}";
    let mut proj = Project {
        name: "MiscFixes".into(),
        source_format: NleFormat::PremierePro,
        sequences: vec![
            Sequence {
                id: seq1_id.into(),
                name: "Seq1".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 50,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Video,
                    name: "V1".into(),
                    clips: vec![
                        Clip {
                            id: "red_clip".into(),
                            name: "Red.mov".into(),
                            media_id: "m_red".into(),
                            media_path: "/Media/Red.mov".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 0,
                            end_frame: 25,
                            source_in_frame: 0,
                            source_out_frame: 25,
                            source_fps: Rational::FPS_25,
                            label_name: Some("Red".into()),
                            motion: MotionTransform {
                                anchor_keyframes: vec![PointKeyframe {
                                    time_sec: 0.4,
                                    x: 0.1,
                                    y: -0.2,
                                    interpolation: Default::default(),
                                }],
                                ..Default::default()
                            },
                            lumetri_effects: vec![LumetriData {
                                order: 0,
                                display_name: "NaNGrade".into(),
                                exposure: Some(f64::NAN),
                                temperature: Some(f64::INFINITY),
                                ..Default::default()
                            }],
                            effects: vec![
                                EffectInstance {
                                    id: "alpha_standalone".into(),
                                    match_name: "frei0r.alphaspot".into(),
                                    display_name: "Alpha Shapes".into(),
                                    category: EffectCategory::Keying,
                                    media_kind: TrackKind::Video,
                                    enabled: false,
                                    is_intrinsic: false,
                                    is_animated: false,
                                    parameters: Vec::new(),
                                    masks: vec![
                                        MaskLayer {
                                            name: "M1".into(),
                                            blend_mode: MaskBlendMode::Add,
                                            inverted: false,
                                            enabled: true,
                                            opacity: 100.0,
                                            feather: 0.0,
                                            expansion: 0.0,
                                            geometry: MaskGeometry::Quad {
                                                corners: [
                                                    (0.2, 0.2),
                                                    (0.8, 0.2),
                                                    (0.8, 0.8),
                                                    (0.2, 0.8),
                                                ],
                                            },
                                            keyframes: Vec::new(),
                                        },
                                        MaskLayer {
                                            name: "M2".into(),
                                            blend_mode: MaskBlendMode::Subtract,
                                            inverted: false,
                                            enabled: true,
                                            opacity: 100.0,
                                            feather: 0.0,
                                            expansion: 0.0,
                                            geometry: MaskGeometry::Quad {
                                                corners: [
                                                    (0.4, 0.4),
                                                    (0.6, 0.4),
                                                    (0.6, 0.6),
                                                    (0.4, 0.6),
                                                ],
                                            },
                                            keyframes: Vec::new(),
                                        },
                                    ],
                                },
                                EffectInstance {
                                    id: "nan_blur".into(),
                                    match_name: "AE.Blur".into(),
                                    display_name: "Gaussian Blur".into(),
                                    category: EffectCategory::Blur,
                                    media_kind: TrackKind::Video,
                                    enabled: true,
                                    is_intrinsic: false,
                                    is_animated: false,
                                    parameters: vec![EffectParameter {
                                        id: "blur".into(),
                                        name: "Blurriness".into(),
                                        value: "NaN".into(),
                                        is_animated: false,
                                    }],
                                    masks: Vec::new(),
                                },
                            ],
                            ..Default::default()
                        },
                        Clip {
                            id: "pink_clip".into(),
                            name: "Pink.mov".into(),
                            media_id: "m_pink".into(),
                            media_path: "/Media/Pink.mov".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 25,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 25,
                            source_fps: Rational::FPS_25,
                            label_name: Some("Pink".into()),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            },
            Sequence {
                id: seq2_id.into(),
                name: "Seq2".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 75,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: Vec::new(),
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            },
        ],
        ..Default::default()
    };
    // Set Seq2 as active, while open_sequence_ids only lists Seq1
    proj.set_active_sequence_id(Some(seq2_id));
    proj.set_open_sequence_ids(&[seq1_id.into()]);

    let out_path = dir.join("misc_fixes.kdenlive");
    write_kdenlive_file(&proj, &out_path, &ConversionOptions::default()).expect("write");
    let xml = std::fs::read_to_string(&out_path).unwrap();

    assert!(!xml.contains("NaN"));
    assert!(!xml.contains(">inf<"));
    assert!(!xml.contains(">-inf<"));
    assert!(!xml.contains("Infinity"));
    assert!(xml.contains("#da4453"));
    assert!(xml.contains("#f477b4"));
    assert!(xml.contains("<property name=\"disable\">1</property>"));
    assert!(xml.contains("<property name=\"alpha_operation\">sub</property>"));
    assert!(xml.contains("<property name=\"rotate_anchor\">00:00:00.400=0.6000 0.3000</property>"));
    assert!(xml.contains(&format!(
        "<property name=\"kdenlive:docproperties.opensequences\">{seq1_id};{seq2_id}</property>"
    )));
    assert!(xml.contains(&format!(
        "<property name=\"kdenlive:projectTractor\">1</property>\n  <track in=\"00:00:00.000\" out=\"00:00:02.960\" producer=\"{seq2_id}\"/>"
    )));

    let reread = read_kdenlive_file(&out_path).expect("reread");
    assert_eq!(reread.active_sequence_id(), Some(seq2_id));
    assert!(reread.open_sequence_ids().contains(&seq2_id.to_string()));
    let seq1_reread = reread
        .sequences
        .iter()
        .find(|s| s.id == seq1_id)
        .expect("seq1");
    assert_eq!(seq1_reread.video_tracks[0].clips[0].label_name.as_deref(), Some("Red"));
    assert_eq!(seq1_reread.video_tracks[0].clips[1].label_name.as_deref(), Some("Pink"));

    // 4. Alphaspot Quad rotation on 16:9 frame preserves isotropic pixel dimensions
    let mut alpha_props = BTreeMap::new();
    alpha_props.insert("Shape".into(), "0".into()); // Rectangle (Quad)
    alpha_props.insert("Position X".into(), "0.5".into());
    alpha_props.insert("Position Y".into(), "0.5".into());
    alpha_props.insert("Size X".into(), "0.1".into()); // 192 px half-width
    alpha_props.insert("Size Y".into(), "0.2".into()); // 216 px half-height
    alpha_props.insert("Tilt".into(), "0.75".into()); // +90 deg
    let quad_mask = color_masks::parse_alphaspot_mask(
        &alpha_props,
        "",
        0.0,
        Rational::FPS_25,
        1920.0,
        1080.0,
        false,
        "RotatedQuad",
        |raw, _, _| {
            raw.trim()
                .parse::<f64>()
                .ok()
                .map(|value| ScalarKeyframe {
                    time_sec: 0.0,
                    value,
                    interpolation: Default::default(),
                })
                .into_iter()
                .collect()
        },
    )
    .expect("quad mask");
    if let MaskGeometry::Quad { corners } = quad_mask.geometry {
        let min_x = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        let max_x = corners.iter().map(|c| c.0).fold(f64::NEG_INFINITY, f64::max);
        let min_y = corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        let max_y = corners.iter().map(|c| c.1).fold(f64::NEG_INFINITY, f64::max);
        // After 90 deg rotation in pixel space: width = 2*216 = 432px, height = 2*192 = 384px
        assert!(((max_x - min_x) * 1920.0 - 432.0).abs() < 1e-3);
        assert!(((max_y - min_y) * 1080.0 - 384.0).abs() < 1e-3);
    } else {
        panic!("expected Quad geometry");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kdenlive_fixes_trimmed_pre_in_kfs_mixed_fps_reverse_and_audio_stream_mapping() {
    // 1. Pre-in keyframe on trimmed clip (in=4.0s) must not teleport into the middle of the clip
    let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<mlt LC_NUMERIC="C" producer="main_bin" version="7.28.0">
 <profile frame_rate_num="25" frame_rate_den="1" width="1920" height="1080"/>
 <chain id="c0" out="00:00:10.000">
  <property name="resource">/media/clip.mov</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">2</property>
 </chain>
 <playlist id="pl0">
  <entry producer="c0" in="00:00:04.000" out="00:00:08.000">
   <filter id="f_rot">
    <property name="mlt_service">qtblend</property>
    <property name="kdenlive_id">qtblend</property>
    <property name="rotation">00:00:02.000=10;00:00:04.000=20;00:00:06.000=40</property>
   </filter>
   <filter id="f_grade_primary">
    <property name="mlt_service">lift_gamma_gain</property>
    <property name="kdenlive_id">lift_gamma_gain</property>
    <property name="gain_r">1.2</property>
    <property name="gain_g">1.2</property>
    <property name="gain_b">1.2</property>
   </filter>
   <filter id="f_ms">
    <property name="mlt_service">mask_start</property>
    <property name="kdenlive_id">mask_start-rotoscoping</property>
    <property name="filter">rotoscoping</property>
    <property name="filter.spline">{"0":[[[0.2,0.2],[0.2,0.2],[0.2,0.2]],[[0.8,0.2],[0.8,0.2],[0.8,0.2]],[[0.5,0.8],[0.5,0.8],[0.5,0.8]]]}</property>
   </filter>
   <filter id="f_grade_sec">
    <property name="mlt_service">frei0r.saturat0r</property>
    <property name="kdenlive_id">frei0r.saturat0r</property>
    <property name="Saturation">0.25</property>
   </filter>
   <filter id="f_ma">
    <property name="mlt_service">mask_apply</property>
    <property name="kdenlive_id">mask_apply</property>
   </filter>
  </entry>
 </playlist>
 <tractor id="t0"><track hide="audio" producer="pl0"/></tractor>
 <tractor id="{seq-trim}">
  <property name="kdenlive:uuid">{seq-trim}</property>
  <property name="kdenlive:clipname">TrimTest</property>
  <track producer="t0"/>
 </tractor>
 <playlist id="main_bin"><entry producer="{seq-trim}"/></playlist>
</mlt>"#;
    let proj = parse_kdenlive_str(xml, "TrimTest").expect("parse trimmed kfs");
    let clip = &proj.sequences[0].video_tracks[0].clips[0];
    assert_eq!(clip.motion.rotation_keyframes.len(), 2);
    assert!(clip.motion.rotation_keyframes[0].time_sec.abs() < 1e-3);
    assert!((clip.motion.rotation_keyframes[0].value - 20.0).abs() < 1e-3);
    assert!((clip.motion.rotation_keyframes[1].time_sec - 2.0).abs() < 1e-3);
    assert!((clip.motion.rotation_keyframes[1].value - 40.0).abs() < 1e-3);
    // Primary unmasked grade stays BEFORE masked secondary grade
    assert_eq!(clip.lumetri_effects.len(), 2);
    assert!(clip.lumetri_effects[0].masks.is_empty());
    assert!(!clip.lumetri_effects[1].masks.is_empty());

    // 2. Mixed-FPS reversed clip (60fps 10s asset on 30fps timeline) + stereo-stream ch2 audio
    let asset = MediaAsset {
        id: "a60".into(),
        name: "cam60.mov".into(),
        path: "/media/cam60.mov".into(),
        proxy_path: None,
        audio_stream_channels: vec![2],
        audio_track_mappings: Vec::new(),
        media_kind: MediaKind::Video,
        width: 1920,
        height: 1080,
        frame_rate: Rational::new(60, 1),
        duration_frames: 600, // 10s at 60fps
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
    let p2 = Project {
        name: "MixedFpsRev".into(),
        source_format: NleFormat::Kdenlive,
        media_assets: vec![asset],
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "S1".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_30,
            duration_frames: 150,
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
                    id: "c_rev".into(),
                    name: "cam60.mov".into(),
                    media_id: "a60".into(),
                    media_path: "/media/cam60.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 150, // 5s at 30fps
                    source_in_frame: 0,
                    source_out_frame: 300, // 5s at 60fps
                    source_fps: Rational::new(60, 1),
                    speed_percent: 100.0,
                    reversed: true,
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
                audio_channels: 1,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "c_aud2".into(),
                    name: "cam60.mov".into(),
                    media_id: "a60".into(),
                    media_path: "/media/cam60.mov".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 150,
                    source_in_frame: 0,
                    source_out_frame: 300,
                    source_fps: Rational::new(60, 1),
                    audio_channel: 2, // ch2 inside single stereo stream [2] -> astream=0, audio_index=1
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
        }],
        ..Default::default()
    };
    let out_path = std::env::temp_dir().join(format!(
        "nle_kdenlive_mixed_rev_{}.kdenlive",
        std::process::id()
    ));
    write_kdenlive_file(&p2, &out_path, &ConversionOptions::default()).expect("write kdenlive");
    let out_xml = std::fs::read_to_string(&out_path).unwrap();
    let _ = std::fs::remove_file(&out_path);
    // 10s asset at 30fps = 300f; out_seq_f = 150f -> warped_in = 150f (00:00:05.000), NOT 450f (00:00:15.000)
    assert!(
        out_xml.contains("in=\"00:00:05.000\" out=\"00:00:09.967\""),
        "reversed 60fps->30fps clip should start at 00:00:05.000, xml:\n{out_xml}"
    );
    // Channel 2 of single stereo stream [2] must map to astream=0 / audio_index=1, NOT nonexistent audio_index=2
    assert!(out_xml.contains("<property name=\"astream\">0</property>"));
    assert!(!out_xml.contains("<property name=\"audio_index\">2</property>"));
}

#[test]
fn kdenlive_qtblend_percent_opacity_mixed_fps_duration_and_ass_bom() {
    // 1. qtblend rect with "50%" opacity parses as 50.0 (not 0.5) and mixed-fps asset duration converts to asset fps
    let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="C" producer="main_bin" version="7.28.0">
 <profile width="1920" height="1080" frame_rate_num="25" frame_rate_den="1"/>
 <chain id="chain0" out="00:00:09.960">
  <property name="length">250</property>
  <property name="resource">/Media/Fast50.mov</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.width">1920</property>
  <property name="meta.media.height">1080</property>
  <property name="meta.media.frame_rate_num">50</property>
  <property name="meta.media.frame_rate_den">1</property>
 </chain>
 <playlist id="playlist0">
  <entry in="00:00:00.000" out="00:00:03.960" producer="chain0">
   <filter id="f0">
    <property name="mlt_service">qtblend</property>
    <property name="rect">00:00:00.000=0 0 1920 1080 50%</property>
   </filter>
  </entry>
 </playlist>
 <tractor id="tractor0">
  <property name="kdenlive:track_name">V1</property>
  <track producer="playlist0"/>
 </tractor>
 <tractor id="seq0">
  <property name="kdenlive:sequenceproperties.hasVideo">1</property>
  <track producer="tractor0"/>
 </tractor>
 <playlist id="main_bin">
  <property name="kdenlive:docproperties.uuid">seq0</property>
  <entry in="00:00:00.000" out="00:00:09.960" producer="chain0"/>
 </playlist>
</mlt>"#;
    let proj = parse_kdenlive_str(xml, "OpacityAndMixedFps").expect("parse kdenlive");
    let clip = &proj.sequences[0].video_tracks[0].clips[0];
    assert!(
        (clip.opacity - 50.0).abs() < 0.05,
        "qtblend rect 50% opacity should parse as 50.0, got {}",
        clip.opacity
    );
    let asset = &proj.media_assets[0];
    assert_eq!(asset.frame_rate, Rational::FPS_50);
    assert_eq!(
        asset.duration_frames, 500,
        "10s (250f @ 25fps profile) 50fps asset should have duration_frames = 500"
    );

    // 2. UTF-8 BOM in .ass subtitle sidecar must still parse [Script Info] PlayResY
    let ass_bom = "\u{feff}[Script Info]\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,36\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello BOM\n";
    let (style, cues) =
        reader::parse_ass_subtitles(ass_bom, Rational::FPS_25).expect("parse BOM ASS");
    assert_eq!(cues.len(), 1);
    assert!(
        (style.font_size.unwrap_or(0.0) - 54.0).abs() < 0.5,
        "36pt at PlayResY=720 should scale to 54pt at 1080p, got {:?}",
        style.font_size
    );
}

#[test]
fn kdenlive_animated_non_uniform_scale_distort_and_mix_keyframe_trim() {
    // 1. Animated non-uniform scale starting uniform (100% x 100%) and stretching only X -> 150% x 100%
    let fps = Rational::FPS_25;
    let mut clip = Clip {
        id: "c-stretch".into(),
        name: "Stretch".into(),
        media_path: "/Media/Stretch.mov".into(),
        start_frame: 0,
        end_frame: 50,
        source_in_frame: 0,
        source_out_frame: 50,
        source_fps: fps,
        source_width: 1920,
        source_height: 1080,
        ..Default::default()
    };
    clip.motion.scale = 100.0;
    clip.motion.scale_y = None;
    clip.motion.scale_keyframes = vec![
        ScalarKeyframe {
            time_sec: 0.0,
            value: 100.0,
            interpolation: Default::default(),
        },
        ScalarKeyframe {
            time_sec: 2.0,
            value: 150.0,
            interpolation: Default::default(),
        },
    ];
    clip.motion.scale_y_keyframes = vec![
        ScalarKeyframe {
            time_sec: 0.0,
            value: 100.0,
            interpolation: Default::default(),
        },
        ScalarKeyframe {
            time_sec: 2.0,
            value: 100.0,
            interpolation: Default::default(),
        },
    ];
    let proj = Project {
        name: "NonUniformAnim".into(),
        sequences: vec![Sequence {
            id: "s1".into(),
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
                clips: vec![clip],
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
        "nle_kdenlive_non_uniform_anim_{}.kdenlive",
        std::process::id()
    ));
    write_kdenlive_file(&proj, &out, &ConversionOptions::default()).expect("write kdenlive");
    let xml = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    assert!(
        xml.contains("<property name=\"distort\">1</property>"),
        "animated scale_y_keyframes must emit distort=1 even when scale_y is None:\n{xml}"
    );
    let rt = parse_kdenlive_str(&xml, "RT").expect("parse kdenlive");
    let rt_c = &rt.sequences[0].video_tracks[0].clips[0];
    assert!(rt_c.motion.scale_y.is_some());
    assert_eq!(rt_c.motion.scale_y_keyframes.len(), 2);
    assert!((rt_c.motion.scale_y_keyframes[1].value - 100.0).abs() < 0.5);
    assert!((rt_c.motion.scale_keyframes[1].value - 150.0).abs() < 0.5);
}
