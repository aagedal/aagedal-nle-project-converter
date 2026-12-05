pub mod reader;
pub mod writer;

pub use reader::{KdenliveReader, parse_kdenlive_str, read_kdenlive_file};
pub use writer::{KdenliveWriter, write_kdenlive_file};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;

    #[test]
    fn parses_kdenlive_modern_project_with_multitrack_audio_timewarp_timeremap_title_fades_transitions_and_groups() {
        let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="en_US.UTF-8" producer="main_bin" root="/Projects" version="7.43.0">
 <profile colorspace="709" description="HDV 1440x1080i 25 fps" display_aspect_den="9" display_aspect_num="16" frame_rate_den="1" frame_rate_num="25" height="1080" progressive="0" sample_aspect_den="3" sample_aspect_num="4" width="1440"/>
 <producer id="producer0" in="00:00:00.000" out="00:06:02.640">
  <property name="length">2147483647</property>
  <property name="resource">black</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
 </producer>
 <chain id="chain0" out="00:01:19.720">
  <property name="length">1994</property>
  <property name="resource">/Media/interview.mxf</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="audio_index">4</property>
  <property name="astream">3</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.nb_streams">5</property>
  <property name="meta.media.0.stream.type">video</property>
  <property name="meta.media.1.stream.type">audio</property>
  <property name="meta.media.1.codec.channels">1</property>
  <property name="meta.media.2.stream.type">audio</property>
  <property name="meta.media.2.codec.channels">1</property>
  <property name="meta.media.3.stream.type">audio</property>
  <property name="meta.media.3.codec.channels">1</property>
  <property name="meta.media.4.stream.type">audio</property>
  <property name="meta.media.4.codec.channels">1</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
  <property name="meta.media.width">1440</property>
  <property name="meta.media.height">1080</property>
 </chain>
 <playlist id="playlist0">
  <entry in="00:00:06.200" out="00:00:34.320" producer="chain0">
   <property name="kdenlive:id">4</property>
  </entry>
 </playlist>
 <playlist id="playlist1"/>
 <tractor id="tractor0" in="00:00:00.000" out="00:00:28.120">
  <property name="kdenlive:audio_track">1</property>
  <track hide="video" producer="playlist0"/>
  <track hide="video" producer="playlist1"/>
 </tractor>
 <producer id="producer1" in="00:00:00.000" out="00:01:02.400">
  <property name="length">1561</property>
  <property name="resource">1.27767695099819:/Media/interview.mxf</property>
  <property name="warp_speed">1.27768</property>
  <property name="warp_resource">/Media/interview.mxf</property>
  <property name="warp_pitch">0</property>
  <property name="mlt_service">timewarp</property>
  <property name="audio_index">3</property>
  <property name="astream">2</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.nb_streams">5</property>
  <property name="meta.media.0.stream.type">video</property>
  <property name="meta.media.1.stream.type">audio</property>
  <property name="meta.media.1.codec.channels">1</property>
  <property name="meta.media.2.stream.type">audio</property>
  <property name="meta.media.2.codec.channels">1</property>
  <property name="meta.media.3.stream.type">audio</property>
  <property name="meta.media.3.codec.channels">1</property>
  <property name="meta.media.4.stream.type">audio</property>
  <property name="meta.media.4.codec.channels">1</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
 </producer>
 <playlist id="playlist2">
  <entry in="00:00:04.840" out="00:00:26.840" producer="producer1">
   <property name="kdenlive:id">4</property>
  </entry>
 </playlist>
 <playlist id="playlist3"/>
 <tractor id="tractor1" in="00:00:00.000" out="00:00:22.000">
  <property name="kdenlive:audio_track">1</property>
  <track hide="video" producer="playlist2"/>
  <track hide="video" producer="playlist3"/>
 </tractor>
 <chain id="chain2" out="00:01:19.720">
  <property name="length">1994</property>
  <property name="resource">/Media/interview.mxf</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="audio_index">1</property>
  <property name="astream">0</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.nb_streams">5</property>
  <property name="meta.media.0.stream.type">video</property>
  <property name="meta.media.1.stream.type">audio</property>
  <property name="meta.media.1.codec.channels">1</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
 </chain>
 <playlist id="playlist6">
  <property name="kdenlive:audio_track">1</property>
  <entry in="00:00:06.200" out="00:00:34.320" producer="chain2">
   <property name="kdenlive:id">4</property>
   <filter id="filter12" in="00:00:30.480" out="00:00:34.320">
    <property name="mlt_service">volume</property>
    <property name="kdenlive_id">fadeout</property>
   </filter>
   <filter id="filter13" in="00:00:06.200" out="00:00:10.080">
    <property name="mlt_service">volume</property>
    <property name="kdenlive_id">fadein</property>
   </filter>
   <filter id="filter14">
    <property name="level">00:00:06.200=0;00:00:09.640=-7;00:00:13.160=-7;00:00:17.560=2</property>
    <property name="mlt_service">volume</property>
    <property name="kdenlive_id">volume</property>
   </filter>
  </entry>
 </playlist>
 <playlist id="playlist7"/>
 <tractor id="tractor3" in="00:00:00.000" out="00:00:28.120">
  <property name="kdenlive:audio_track">1</property>
  <track hide="video" producer="playlist6"/>
  <track hide="video" producer="playlist7"/>
 </tractor>
 <chain id="chain4" out="00:01:19.720">
  <property name="length">1994</property>
  <property name="resource">/Media/interview.mxf</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
  <property name="meta.media.width">1440</property>
  <property name="meta.media.height">1080</property>
 </chain>
 <chain id="chain6" out="00:00:13.840">
  <property name="length">347</property>
  <property name="resource">/Media/broll.mxf</property>
  <property name="mlt_service">avformat</property>
  <property name="kdenlive:id">5</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
  <property name="meta.media.width">1440</property>
  <property name="meta.media.height">1080</property>
  <link id="link0">
   <property name="mlt_service">timeremap</property>
   <property name="pitch">0</property>
   <property name="image_mode">nearest</property>
   <property name="time_map">00:00:00.000=0;00:00:02.680=2.68;00:00:04.800=5.64;00:00:10.400=9.16;00:00:13.600=11.2</property>
  </link>
 </chain>
 <playlist id="playlist8">
  <entry in="00:00:06.200" out="00:00:34.320" producer="chain4">
   <property name="kdenlive:id">4</property>
   <filter id="filter18">
    <property name="mlt_service">avfilter.gblur</property>
    <property name="kdenlive_id">avfilter.gblur</property>
    <property name="av.sigma">00:00:06.200=25;00:00:14.080=14</property>
   </filter>
  </entry>
  <blank length="00:00:03.280"/>
  <entry in="00:00:02.680" out="00:00:13.560" producer="chain6">
   <property name="kdenlive:id">5</property>
   <filter id="filter20" in="00:00:02.680" out="00:00:04.240">
    <property name="mlt_service">brightness</property>
    <property name="kdenlive_id">fade_from_black</property>
   </filter>
  </entry>
 </playlist>
 <playlist id="playlist9"/>
 <tractor id="tractor4" in="00:00:00.000" out="00:00:42.320">
  <track hide="audio" producer="playlist8"/>
  <track hide="audio" producer="playlist9"/>
 </tractor>
 <producer id="producer3" in="00:00:00.000" out="00:00:09.680">
  <property name="length">243</property>
  <property name="mlt_service">kdenlivetitle</property>
  <property name="kdenlive:clipname">Title Clip</property>
  <property name="xmldata">&lt;kdenlivetitle LC_NUMERIC="C" duration="125" height="1080" out="124" width="1920">&lt;item type="QGraphicsTextItem" z-index="0">&lt;position x="469" y="351">&lt;/position>&lt;content alignment="4" box-height="64" box-width="202.297" font="Arial" font-color="255,200,0,255" font-italic="0" font-pixel-size="54" font-weight="700" shadow="1;#64000000;3;3;3">Title Clip&lt;/content>&lt;/item>&lt;background color="0,0,0,0"/>&lt;/kdenlivetitle></property>
 </producer>
 <playlist id="playlist10">
  <blank length="00:00:05.800"/>
  <entry in="00:00:00.000" out="00:00:09.680" producer="producer3"/>
 </playlist>
 <playlist id="playlist11"/>
 <tractor id="tractor5" in="00:00:00.000" out="00:00:15.480">
  <track hide="audio" producer="playlist10"/>
  <track hide="audio" producer="playlist11"/>
 </tractor>
 <tractor id="{seq-uuid-1}" in="00:00:00.000" out="00:00:42.320">
  <property name="kdenlive:uuid">{seq-uuid-1}</property>
  <property name="kdenlive:clipname">Sequence 1</property>
  <property name="kdenlive:producer_type">17</property>
  <property name="kdenlive:maxduration">1059</property>
  <property name="kdenlive:sequenceproperties.zonein">100</property>
  <property name="kdenlive:sequenceproperties.zoneout">200</property>
  <property name="kdenlive:sequenceproperties.groups">[{"children":[{"data":"3:0:-1","leaf":"clip","type":"Leaf"},{"data":"2:0:-1","leaf":"clip","type":"Leaf"},{"data":"1:0:-1","leaf":"clip","type":"Leaf"},{"data":"0:0:-1","leaf":"clip","type":"Leaf"}],"type":"AVSplit"}]</property>
  <property name="kdenlive:sequenceproperties.guides">[{"comment":"Intro Beat","pos":125,"type":1}]</property>
  <track producer="producer0"/>
  <track producer="tractor0"/>
  <track producer="tractor1"/>
  <track producer="tractor3"/>
  <track producer="tractor4"/>
  <track producer="tractor5"/>
  <transition id="transition4" in="00:00:27.320" out="00:00:30.280">
   <property name="a_track">0</property>
   <property name="b_track">4</property>
   <property name="mlt_service">luma</property>
   <property name="kdenlive_id">dissolve</property>
  </transition>
  <transition id="transition5">
   <property name="a_track">0</property>
   <property name="b_track">4</property>
   <property name="mlt_service">qtblend</property>
   <property name="internal_added">237</property>
  </transition>
 </tractor>
 <chain id="chain7" out="00:01:19.720">
  <property name="length">1994</property>
  <property name="resource">/Media/interview.mxf</property>
  <property name="mlt_service">avformat</property>
  <property name="kdenlive:id">4</property>
  <property name="kdenlive:folderid">10</property>
  <property name="meta.attr.timecode.markup">11:08:07:14</property>
  <property name="meta.media.nb_streams">5</property>
  <property name="meta.media.0.stream.type">video</property>
  <property name="meta.media.0.codec.name">h264</property>
  <property name="meta.media.1.stream.type">audio</property>
  <property name="meta.media.1.codec.channels">1</property>
  <property name="meta.media.1.codec.sample_rate">48000</property>
  <property name="meta.media.1.codec.name">pcm_s16le</property>
  <property name="meta.media.2.stream.type">audio</property>
  <property name="meta.media.2.codec.channels">1</property>
  <property name="meta.media.3.stream.type">audio</property>
  <property name="meta.media.3.codec.channels">1</property>
  <property name="meta.media.4.stream.type">audio</property>
  <property name="meta.media.4.codec.channels">1</property>
  <property name="meta.media.sample_aspect_num">4</property>
  <property name="meta.media.sample_aspect_den">3</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
  <property name="meta.media.width">1440</property>
  <property name="meta.media.height">1080</property>
  <property name="meta.media.color_range">mpeg</property>
 </chain>
 <playlist id="main_bin">
  <property name="kdenlive:folder.-1.2">Sequences</property>
  <property name="kdenlive:folder.-1.10">Footage</property>
  <property name="kdenlive:sequenceFolder">2</property>
  <property name="kdenlive:docproperties.kdenliveversion">26.08.3</property>
  <property name="kdenlive:docproperties.activetimeline">{seq-uuid-1}</property>
  <entry in="00:00:00.000" out="00:00:00.000" producer="{seq-uuid-1}"/>
  <entry in="00:00:00.000" out="00:01:19.720" producer="chain7"/>
 </playlist>
 <tractor id="tractor7" in="00:00:00.000" out="00:00:42.320">
  <property name="kdenlive:projectTractor">1</property>
  <track in="00:00:00.000" out="00:00:42.320" producer="{seq-uuid-1}"/>
 </tractor>
</mlt>"#;

        let proj = parse_kdenlive_str(xml, "KdenliveTest").expect("parse kdenlive");
        assert_eq!(proj.source_format, NleFormat::Kdenlive);
        assert_eq!(proj.bins.len(), 1);
        assert_eq!(proj.bins[0].name, "Footage");
        assert_eq!(proj.media_assets.len(), 2);

        let a0 = &proj.media_assets[0];
        assert_eq!(a0.path, "/Media/interview.mxf");
        assert_eq!(a0.width, 1440);
        assert_eq!(a0.height, 1080);
        assert_eq!(a0.audio_channels, 4);
        assert_eq!(a0.source_tc_string, "11:08:07:14");
        assert_eq!(a0.video_codec.as_deref(), Some("avc1"));
        assert_eq!(a0.audio_codec.as_deref(), Some("Linear PCM"));
        assert_eq!(a0.data_levels, DataLevels::Video);
        assert!((a0.pixel_aspect_ratio.unwrap() - 4.0 / 3.0).abs() < 1e-3);

        assert_eq!(proj.sequences.len(), 1);
        let seq = &proj.sequences[0];
        assert_eq!(seq.name, "Sequence 1");
        assert_eq!(seq.width, 1440);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.frame_rate, Rational::FPS_25);
        assert_eq!(seq.mark_in, Some(100));
        assert_eq!(seq.mark_out, Some(200));
        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].frame, 125);
        assert_eq!(seq.markers[0].name, "Intro Beat");

        // Audio tracks reversed so A1 = tractor3 (astream 0), A2 = tractor1 (timewarp astream 2), A3 = tractor0 (astream 3)
        assert_eq!(seq.audio_tracks.len(), 3);
        let a1_clip = &seq.audio_tracks[0].clips[0];
        assert_eq!(a1_clip.audio_channel, 1);
        assert_eq!(a1_clip.start_frame, 0);
        assert_eq!(a1_clip.end_frame, 704);
        assert_eq!(a1_clip.fade_in_frames, 98);
        assert_eq!(a1_clip.fade_out_frames, 97);
        assert_eq!(a1_clip.volume_keyframes.len(), 4);
        assert!((a1_clip.volume_keyframes[1].value - (-7.0)).abs() < 1e-4);
        assert!((a1_clip.volume_keyframes[3].value - 2.0).abs() < 1e-4);

        // Timewarp clip on A2
        let a2_clip = &seq.audio_tracks[1].clips[0];
        assert_eq!(a2_clip.audio_channel, 3);
        assert_eq!(a2_clip.duration_frames(), 551);
        assert!((a2_clip.speed_percent - 127.7677).abs() < 0.01);
        assert_eq!(a2_clip.maintain_audio_pitch, Some(false));

        // Video tracks: V1 has interview (gblur) + blank + broll (timeremap + fade_from_black), V2 has Title Clip
        assert_eq!(seq.video_tracks.len(), 2);
        let v1 = &seq.video_tracks[0];
        assert_eq!(v1.clips.len(), 2);
        assert_eq!(v1.clips[0].start_frame, 0);
        assert_eq!(v1.clips[0].end_frame, 704);
        assert_eq!(v1.clips[0].source_in_frame, 155);
        assert_eq!(v1.clips[0].source_out_frame, 859);
        assert_eq!(v1.clips[0].effects.len(), 1);
        assert_eq!(v1.clips[0].effects[0].match_name, "avfilter.gblur");
        assert!(v1.clips[0].effects[0].is_animated);

        // Timeremap clip on V1
        let v1_remap = &v1.clips[1];
        assert_eq!(v1_remap.start_frame, 704 + 82);
        assert_eq!(v1_remap.duration_frames(), 273);
        assert!(v1_remap.speed_keyframes.len() >= 3);
        assert_eq!(v1_remap.fade_in_frames, 40);
        assert_eq!(v1_remap.retime_interpolation, RetimeInterpolation::FrameSampling);

        // Transition on V1 (skipping internal_added qtblend)
        assert_eq!(v1.transitions.len(), 1);
        assert_eq!(v1.transitions[0].name, "Cross Dissolve");
        assert_eq!(v1.transitions[0].start_frame, 683);
        assert_eq!(v1.transitions[0].end_frame, 758);

        // Linked clip group connects V1[0] + A1[0] + A2[0] + A3[0]
        assert!(v1.clips[0].link_group_id.is_some());
        assert_eq!(v1.clips[0].link_group_id, a1_clip.link_group_id);
        assert_eq!(v1.clips[0].link_group_id, a2_clip.link_group_id);
        assert_eq!(
            v1.clips[0].link_group_id,
            seq.audio_tracks[2].clips[0].link_group_id
        );

        // Title Clip on V2
        let v2_title = &seq.video_tracks[1].clips[0];
        assert_eq!(v2_title.source_kind, ClipSourceKind::Title);
        assert_eq!(v2_title.start_frame, 145);
        assert_eq!(v2_title.end_frame, 145 + 243);
        let td = v2_title.title_data.as_ref().expect("title_data");
        assert_eq!(td.text, "Title Clip");
        assert_eq!(td.style.font_family.as_deref(), Some("Arial"));
        assert_eq!(td.style.color_rgb, Some([255, 200, 0]));
        assert_eq!(td.style.font_style.as_deref(), Some("Bold"));
        assert!(td.style.shadow_enabled);
    }

    #[test]
    fn roundtrips_kdenlive_multitrack_transform_speed_ramp_titles_subtitles_and_markers() {
        let dir = std::env::temp_dir().join("aagedal_nle_kdenlive_roundtrip_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let proj = Project {
            name: "KdenliveRoundtrip".into(),
            source_format: NleFormat::PremierePro,
            color_config: ColorConfig {
                working_space: Some("Rec. 709".into()),
                output_space: Some("Rec. 709".into()),
            },
            bins: vec![ProjectBin {
                id: "b1".into(),
                name: "Camera A".into(),
                parent_id: None,
                media_paths: vec!["/Media/ClipA.mov".into()],
                sequence_ids: Vec::new(),
                custom_metadata: BTreeMap::new(),
            }],
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "ClipA.mov".into(),
                path: "/Media/ClipA.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
                source_tc_frame: 90_000,
                source_tc_string: "01:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: Some("Rec. 709".into()),
                video_codec: Some("avc1".into()),
                audio_codec: Some("Linear PCM".into()),
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Video,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "seq1".into(),
                name: "Main Edit".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                start_tc_frame: 0,
                mark_in: Some(25),
                mark_out: Some(150),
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
                                id: "v1".into(),
                                name: "ClipA.mov".into(),
                                media_id: "m1".into(),
                                media_path: "/Media/ClipA.mov".into(),
                                media_kind: MediaKind::Video,
                                start_frame: 0,
                                end_frame: 100,
                                source_in_frame: 25,
                                source_out_frame: 125,
                                source_fps: Rational::FPS_25,
                                source_width: 1920,
                                source_height: 1080,
                                link_group_id: Some("grp-1".into()),
                                motion: MotionTransform {
                                    scale: 120.0,
                                    position_x: 0.1,
                                    position_y: -0.05,
                                    rotation: 12.5,
                                    flip_h: true,
                                    ..Default::default()
                                },
                                opacity: 85.0,
                                blend_mode: BlendMode::Multiply,
                                fade_in_frames: 15,
                                fade_out_frames: 10,
                                ..Default::default()
                            },
                            Clip {
                                id: "v2".into(),
                                name: "ClipA.mov".into(),
                                media_id: "m1".into(),
                                media_path: "/Media/ClipA.mov".into(),
                                media_kind: MediaKind::Video,
                                start_frame: 125,
                                end_frame: 225,
                                source_in_frame: 0,
                                source_out_frame: 150,
                                source_fps: Rational::FPS_25,
                                source_width: 1920,
                                source_height: 1080,
                                speed_percent: 150.0,
                                speed_keyframes: vec![
                                    SpeedKeyframe::linear(0.0, 0.0),
                                    SpeedKeyframe::linear(2.0, 4.0),
                                    SpeedKeyframe::linear(4.0, 6.0),
                                ],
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
                        markers: Vec::new(),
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
                            id: "t1".into(),
                            name: "Lower Third".into(),
                            source_kind: ClipSourceKind::Title,
                            start_frame: 10,
                            end_frame: 85,
                            source_in_frame: 0,
                            source_out_frame: 75,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            title_data: Some(TitleData {
                                text: "Hello Kdenlive".into(),
                                kind: TitleKind::Basic,
                                style: TextStyle {
                                    font_family: Some("Helvetica".into()),
                                    font_style: Some("Bold".into()),
                                    font_size: Some(72.0),
                                    color_rgb: Some([255, 255, 0]),
                                    alignment: TextAlignment::Center,
                                    position_x: Some(0.5),
                                    position_y: Some(0.8),
                                    shadow_enabled: true,
                                    ..Default::default()
                                },
                            }),
                            ..Default::default()
                        }],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                ],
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
                        name: "ClipA.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/ClipA.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        audio_source_channels: Vec::new(),
                        link_group_id: Some("grp-1".into()),
                        volume_db: -3.0,
                        volume_keyframes: vec![
                            ScalarKeyframe { time_sec: 0.0, value: -3.0 },
                            ScalarKeyframe { time_sec: 2.0, value: -12.0 },
                            ScalarKeyframe { time_sec: 4.0, value: 0.0 },
                        ],
                        pan: -50.0,
                        fade_in_frames: 12,
                        fade_out_frames: 18,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                subtitle_tracks: vec![SubtitleTrack {
                    index: 1,
                    name: "English".into(),
                    language: Some("en".into()),
                    enabled: true,
                    locked: false,
                    style: TextStyle {
                        font_family: Some("Arial".into()),
                        font_size: Some(60.0),
                        color_rgb: Some([255, 255, 255]),
                        alignment: TextAlignment::Center,
                        position_y: Some(0.89),
                        ..Default::default()
                    },
                    cues: vec![
                        SubtitleCue {
                            id: "s1".into(),
                            start_frame: 25,
                            end_frame: 100,
                            text: "First subtitle\nLine 2".into(),
                            enabled: true,
                            style_override: None,
                        },
                        SubtitleCue {
                            id: "s2".into(),
                            start_frame: 125,
                            end_frame: 200,
                            text: "Second subtitle".into(),
                            enabled: true,
                            style_override: None,
                        },
                    ],
                }],
                audio_buses: Vec::new(),
                markers: vec![Marker {
                    frame: 50,
                    duration_frames: 1,
                    name: "Chapter 1".into(),
                    comment: "Chapter 1".into(),
                    color: "Green".into(),
                    scope: MarkerScope::Sequence,
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out_path = dir.join("roundtrip.kdenlive");
        let rep = write_kdenlive_file(&proj, &out_path, &ConversionOptions::default())
            .expect("write kdenlive");
        assert_eq!(rep.sequences_converted, 1);
        assert_eq!(rep.video_clips_converted, 3);
        assert_eq!(rep.audio_clips_converted, 1);
        assert_eq!(rep.markers_written, 1);
        assert!(dir.join("roundtrip.kdenlive.ass").exists());

        let reread = read_kdenlive_file(&out_path).expect("read back kdenlive");
        assert_eq!(reread.source_format, NleFormat::Kdenlive);
        assert_eq!(reread.bins.len(), 1);
        assert_eq!(reread.bins[0].name, "Camera A");
        assert_eq!(reread.sequences.len(), 1);

        let rseq = &reread.sequences[0];
        assert_eq!(rseq.name, "Main Edit");
        assert_eq!(rseq.mark_in, Some(25));
        assert_eq!(rseq.mark_out, Some(150));
        assert_eq!(rseq.markers.len(), 1);
        assert_eq!(rseq.markers[0].frame, 50);
        assert_eq!(rseq.markers[0].color, "Green");

        // V1 clip 0 transform, opacity, blend mode, flip, fades, link group
        let rv0 = &rseq.video_tracks[0].clips[0];
        assert_eq!(rv0.start_frame, 0);
        assert_eq!(rv0.end_frame, 100);
        assert_eq!(rv0.source_in_frame, 25);
        assert!((rv0.motion.scale - 120.0).abs() < 0.2);
        assert!((rv0.motion.position_x - 0.1).abs() < 0.01);
        assert!((rv0.motion.position_y - (-0.05)).abs() < 0.01);
        assert!((rv0.motion.rotation - 12.5).abs() < 0.1);
        assert!(rv0.motion.flip_h);
        assert!((rv0.opacity - 85.0).abs() < 0.5);
        assert_eq!(rv0.blend_mode, BlendMode::Multiply);
        assert_eq!(rv0.fade_in_frames, 15);
        assert_eq!(rv0.fade_out_frames, 10);

        // V1 clip 1 speed ramp
        let rv1 = &rseq.video_tracks[0].clips[1];
        assert_eq!(rv1.start_frame, 125);
        assert_eq!(rv1.end_frame, 225);
        assert_eq!(rv1.speed_keyframes.len(), 3);
        assert!((rv1.speed_keyframes[1].source_sec - 4.0).abs() < 0.05);

        // V1 transition
        assert_eq!(rseq.video_tracks[0].transitions.len(), 1);
        assert_eq!(rseq.video_tracks[0].transitions[0].start_frame, 90);
        assert_eq!(rseq.video_tracks[0].transitions[0].end_frame, 110);

        // V2 Title
        let rtitle = &rseq.video_tracks[1].clips[0];
        assert_eq!(rtitle.source_kind, ClipSourceKind::Title);
        let rtd = rtitle.title_data.as_ref().expect("reread title");
        assert_eq!(rtd.text, "Hello Kdenlive");
        assert_eq!(rtd.style.color_rgb, Some([255, 255, 0]));
        assert!(rtd.style.shadow_enabled);

        // A1 audio volume keyframes, pan, fades, link group
        let ra0 = &rseq.audio_tracks[0].clips[0];
        assert_eq!(ra0.volume_keyframes.len(), 3);
        assert!((ra0.volume_keyframes[1].value - (-12.0)).abs() < 0.01);
        assert!((ra0.pan - (-50.0)).abs() < 0.5);
        assert_eq!(ra0.fade_in_frames, 12);
        assert_eq!(ra0.fade_out_frames, 18);
        assert!(rv0.link_group_id.is_some());
        assert_eq!(rv0.link_group_id, ra0.link_group_id);

        // Subtitles from companion .ass
        assert_eq!(rseq.subtitle_tracks.len(), 1);
        assert_eq!(rseq.subtitle_tracks[0].cues.len(), 2);
        assert_eq!(rseq.subtitle_tracks[0].cues[0].text, "First subtitle\nLine 2");
        assert_eq!(rseq.subtitle_tracks[0].cues[0].start_frame, 25);
        assert_eq!(rseq.subtitle_tracks[0].cues[0].end_frame, 100);
        assert_eq!(rseq.subtitle_tracks[0].cues[1].text, "Second subtitle");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kdenlive_solid_color_round_trip() {
        let proj = Project {
            name: "KdenliveSolid".into(),
            source_format: NleFormat::Kdenlive,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 75,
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
                        id: "sc-1".into(),
                        name: "Blue Solid".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(SolidColorData {
                            color_rgb: [64, 128, 255],
                            alpha: 1.0,
                        }),
                        start_frame: 0,
                        end_frame: 75,
                        source_in_frame: 0,
                        source_out_frame: 75,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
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
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!(
            "nle_kdenlive_solid_{}.kdenlive",
            std::process::id()
        ));
        write_kdenlive_file(&proj, &out, &ConversionOptions::default()).expect("write kdenlive");
        let reread = read_kdenlive_file(&out).expect("read kdenlive");
        let _ = std::fs::remove_file(&out);
        let c = &reread.sequences[0].video_tracks[0].clips[0];
        assert_eq!(c.source_kind, ClipSourceKind::SolidColor);
        assert_eq!(c.solid_color.as_ref().unwrap().color_rgb, [64, 128, 255]);
    }

    #[test]
    fn kdenlive_track_mixer_volume_and_pan_round_trip() {
        let proj = Project {
            name: "KdenliveTrackMixer".into(),
            source_format: NleFormat::Kdenlive,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 75,
                mark_in: None,
                mark_out: None,
                video_tracks: Vec::new(),
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    audio_channels: 2,
                    volume_db: -4.5,
                    pan: -60.0,
                    clips: Vec::new(),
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
            "nle_kdenlive_track_mixer_{}.kdenlive",
            std::process::id()
        ));
        write_kdenlive_file(&proj, &out, &ConversionOptions::default()).expect("write kdenlive");
        let reread = read_kdenlive_file(&out).expect("read kdenlive");
        let _ = std::fs::remove_file(&out);
        let trk = &reread.sequences[0].audio_tracks[0];
        assert!((trk.volume_db - (-4.5)).abs() < 0.01, "got {}", trk.volume_db);
        assert!((trk.pan - (-60.0)).abs() < 0.5, "got {}", trk.pan);
    }
}
