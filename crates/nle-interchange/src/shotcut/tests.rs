use super::*;
use nle_core::{
    Clip, ClipSourceKind, ConversionOptions, MediaKind, NleFormat, Project, Rational, Sequence,
    SequenceKind, TextStyle, TitleData, Track, TrackKind, Transition,
};

/// A Shotcut 24.x style project: V1 with two clips joined by a dissolve, a fade-in, a gain
/// filter, a transform, a text clip on V2, a music bed on A1, and two timeline markers.
const SHOTCUT_FIXTURE: &str = r##"<?xml version="1.0" standalone="no"?>
<mlt LC_NUMERIC="C" version="7.28.0" title="Shotcut version 24.11.17" producer="main_bin">
  <profile description="HD 1080p 25 fps" width="1920" height="1080" progressive="1" sample_aspect_num="1" sample_aspect_den="1" display_aspect_num="16" display_aspect_den="9" frame_rate_num="25" frame_rate_den="1" colorspace="709"/>
  <chain id="chain0" out="00:00:59.960">
    <property name="length">00:01:00.000</property>
    <property name="eof">pause</property>
    <property name="resource">/media/interview.mp4</property>
    <property name="mlt_service">avformat-novalidate</property>
    <property name="seekable">1</property>
    <property name="audio_index">1</property>
    <property name="video_index">0</property>
    <property name="shotcut:caption">interview.mp4</property>
  </chain>
  <playlist id="main_bin">
    <property name="xml_retain">1</property>
    <entry producer="chain0" in="00:00:00.000" out="00:00:59.960"/>
  </playlist>
  <producer id="black" in="00:00:00.000" out="00:00:15.960">
    <property name="length">00:00:16.000</property>
    <property name="eof">pause</property>
    <property name="resource">0</property>
    <property name="aspect_ratio">1</property>
    <property name="mlt_service">color</property>
    <property name="mlt_image_format">rgba</property>
    <property name="set.test_audio">0</property>
  </producer>
  <playlist id="background">
    <entry producer="black" in="00:00:00.000" out="00:00:15.960"/>
  </playlist>
  <chain id="chain1" out="00:00:59.960">
    <property name="length">00:01:00.000</property>
    <property name="eof">pause</property>
    <property name="resource">/media/interview.mp4</property>
    <property name="mlt_service">avformat-novalidate</property>
    <property name="seekable">1</property>
    <property name="audio_index">1</property>
    <property name="video_index">0</property>
    <property name="shotcut:caption">Interview A</property>
    <filter id="filter0" in="00:00:02.000" out="00:00:07.960">
      <property name="start">1</property>
      <property name="level">00:00:00.000=0;00:00:00.960=1</property>
      <property name="mlt_service">brightness</property>
      <property name="shotcut:filter">fadeInBrightness</property>
      <property name="shotcut:animIn">00:00:01.000</property>
    </filter>
    <filter id="filter1" in="00:00:02.000" out="00:00:07.960">
      <property name="window">75</property>
      <property name="max_gain">20dB</property>
      <property name="level">-6</property>
      <property name="mlt_service">volume</property>
    </filter>
  </chain>
  <chain id="chain2" out="00:00:59.960">
    <property name="length">00:01:00.000</property>
    <property name="eof">pause</property>
    <property name="resource">/media/broll.mov</property>
    <property name="mlt_service">avformat-novalidate</property>
    <property name="seekable">1</property>
    <property name="audio_index">-1</property>
    <property name="video_index">0</property>
    <property name="shotcut:caption">B-roll</property>
    <filter id="filter2" in="00:00:09.000" out="00:00:16.960">
      <property name="background">color:0</property>
      <property name="mlt_service">affine</property>
      <property name="shotcut:filter">affineSizePosition</property>
      <property name="transition.fill">1</property>
      <property name="transition.distort">0</property>
      <property name="transition.rect">480 270 960 540 1</property>
      <property name="transition.fix_rotate_x">0</property>
    </filter>
  </chain>
  <tractor id="tractor0" in="00:00:00.000" out="00:00:00.960">
    <property name="shotcut:transition">lumaMix</property>
    <track producer="chain1" in="00:00:07.000" out="00:00:07.960"/>
    <track producer="chain2" in="00:00:09.000" out="00:00:09.960"/>
    <transition id="transition0" out="00:00:00.960">
      <property name="a_track">0</property>
      <property name="b_track">1</property>
      <property name="factory">loader</property>
      <property name="mlt_service">luma</property>
    </transition>
    <transition id="transition1" out="00:00:00.960">
      <property name="a_track">0</property>
      <property name="b_track">1</property>
      <property name="start">-1</property>
      <property name="accepts_blanks">1</property>
      <property name="mlt_service">mix</property>
    </transition>
  </tractor>
  <playlist id="playlist0">
    <property name="shotcut:video">1</property>
    <property name="shotcut:name">V1</property>
    <entry producer="chain1" in="00:00:02.000" out="00:00:06.960"/>
    <entry producer="tractor0" in="00:00:00.000" out="00:00:00.960"/>
    <entry producer="chain2" in="00:00:10.000" out="00:00:14.960"/>
  </playlist>
  <producer id="producer0" in="00:00:00.000" out="00:00:03.960">
    <property name="length">04:00:00.000</property>
    <property name="eof">pause</property>
    <property name="resource">#00000000</property>
    <property name="aspect_ratio">1</property>
    <property name="mlt_service">color</property>
    <property name="mlt_image_format">rgba</property>
    <property name="shotcut:caption">transparent</property>
    <filter id="filter3" out="00:00:03.960">
      <property name="argument">Hello Shotcut</property>
      <property name="geometry">0 0 1920 1080 1</property>
      <property name="family">DejaVu Sans</property>
      <property name="size">144</property>
      <property name="fgcolour">#ffffcc00</property>
      <property name="bgcolour">#00000000</property>
      <property name="halign">center</property>
      <property name="valign">bottom</property>
      <property name="mlt_service">dynamictext</property>
      <property name="shotcut:filter">dynamicText</property>
    </filter>
  </producer>
  <playlist id="playlist1">
    <property name="shotcut:video">1</property>
    <property name="shotcut:name">Titles</property>
    <property name="shotcut:lock">1</property>
    <blank length="00:00:01.000"/>
    <entry producer="producer0" in="00:00:00.000" out="00:00:03.960"/>
  </playlist>
  <chain id="chain3" out="00:02:59.960">
    <property name="length">00:03:00.000</property>
    <property name="eof">pause</property>
    <property name="resource">music/bed.wav</property>
    <property name="mlt_service">avformat-novalidate</property>
    <property name="seekable">1</property>
    <property name="audio_index">0</property>
    <property name="video_index">-1</property>
    <property name="shotcut:caption">bed.wav</property>
    <filter id="filter4" in="00:00:00.000" out="00:00:15.960">
      <property name="window">75</property>
      <property name="max_gain">20dB</property>
      <property name="level">00:00:00.000=-60;00:00:01.960=0</property>
      <property name="mlt_service">volume</property>
      <property name="shotcut:filter">fadeInVolume</property>
      <property name="shotcut:animIn">00:00:02.000</property>
    </filter>
  </chain>
  <playlist id="playlist2">
    <property name="shotcut:audio">1</property>
    <property name="shotcut:name">Music</property>
    <entry producer="chain3" in="00:00:00.000" out="00:00:15.960"/>
  </playlist>
  <tractor id="tractor1" title="Shotcut version 24.11.17" in="00:00:00.000" out="00:00:15.960">
    <property name="shotcut">1</property>
    <property name="shotcut:projectAudioChannels">2</property>
    <property name="shotcut:projectFolder">0</property>
    <properties name="shotcut:markers">
      <properties name="0">
        <property name="text">Intro</property>
        <property name="start">00:00:01.000</property>
        <property name="end">00:00:01.000</property>
        <property name="color">#008000</property>
      </properties>
      <properties name="1">
        <property name="text">Act 2</property>
        <property name="start">00:00:08.000</property>
        <property name="end">00:00:10.000</property>
        <property name="color">#da4453</property>
      </properties>
    </properties>
    <track producer="background"/>
    <track producer="playlist0"/>
    <track producer="playlist1" hide="audio"/>
    <track producer="playlist2" hide="video"/>
    <transition id="transition2">
      <property name="a_track">0</property>
      <property name="b_track">1</property>
      <property name="mlt_service">mix</property>
      <property name="always_active">1</property>
      <property name="sum">1</property>
    </transition>
    <transition id="transition3">
      <property name="a_track">0</property>
      <property name="b_track">1</property>
      <property name="version">0.9</property>
      <property name="mlt_service">frei0r.cairoblend</property>
      <property name="disable">1</property>
    </transition>
  </tractor>
</mlt>
"##;

fn read_fixture() -> Project {
    parse_shotcut_str(SHOTCUT_FIXTURE, "Fixture").expect("fixture parses")
}

#[test]
fn detects_shotcut_vs_kdenlive_mlt() {
    assert!(is_shotcut_mlt_str(SHOTCUT_FIXTURE));
    assert!(!is_shotcut_mlt_str(
        r#"<mlt><playlist id="main_bin"><property name="kdenlive:docproperties.version">1.1</property></playlist></mlt>"#
    ));
}

#[test]
fn reads_profile_tracks_and_names() {
    let p = read_fixture();
    assert_eq!(p.source_format, NleFormat::Shotcut);
    assert_eq!(
        p.metadata.get("shotcut_version").map(String::as_str),
        Some("24.11.17")
    );
    let seq = &p.sequences[0];
    assert_eq!((seq.width, seq.height), (1920, 1080));
    assert_eq!(seq.frame_rate, Rational::FPS_25);
    assert_eq!(seq.duration_frames, 400);

    let vnames: Vec<&str> = seq.video_tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(vnames, ["V1", "Titles"]);
    assert!(seq.video_tracks[1].locked);
    // Companion audio for V1 (interview has audio; b-roll has audio_index -1), then the music track.
    let anames: Vec<&str> = seq.audio_tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(anames, ["V1 Audio", "Music"]);
}

#[test]
fn reads_dissolve_as_centered_transition_with_extended_clips() {
    let p = read_fixture();
    let v1 = &p.sequences[0].video_tracks[0];
    assert_eq!(v1.clips.len(), 2);
    let (a, b) = (&v1.clips[0], &v1.clips[1]);
    // Playlist: A [0,125) + transition [125,150) + B [150,275). Cut lands mid-transition.
    assert_eq!((a.start_frame, a.end_frame), (0, 137));
    assert_eq!((b.start_frame, b.end_frame), (137, 275));
    assert_eq!(a.name, "Interview A");
    assert_eq!(a.source_in_frame, 50);
    assert_eq!(a.source_out_frame, 187);
    assert_eq!(b.source_in_frame, 237);
    assert_eq!(b.source_out_frame, 375);
    assert_eq!(v1.transitions.len(), 1);
    let tr = &v1.transitions[0];
    assert_eq!((tr.start_frame, tr.end_frame), (125, 150));
    assert_eq!(tr.name, "Cross Dissolve");
}

#[test]
fn reads_filters_fades_transform_and_linked_audio() {
    let p = read_fixture();
    let seq = &p.sequences[0];
    let a = &seq.video_tracks[0].clips[0];
    assert_eq!(a.fade_in_frames, 25);
    assert!(
        a.effects.is_empty(),
        "fade/gain must not leak as video effects: {:?}",
        a.effects
    );
    let b = &seq.video_tracks[0].clips[1];
    assert!((b.motion.scale - 50.0).abs() < 1e-6);
    assert!(b.motion.position_x.abs() < 1e-6 && b.motion.position_y.abs() < 1e-6);
    assert!(b.link_group_id.is_none(), "b-roll has no audio stream");

    let companion = &seq.audio_tracks[0];
    assert_eq!(companion.clips.len(), 1);
    let aa = &companion.clips[0];
    assert_eq!(aa.link_group_id, a.link_group_id);
    assert!(aa.link_group_id.is_some());
    assert!((aa.volume_db + 6.0).abs() < 1e-6);
    assert_eq!((aa.start_frame, aa.end_frame), (a.start_frame, a.end_frame));
    // Audio crossfade preserved for the transition.
    assert_eq!(companion.transitions.len(), 1);

    let music = &seq.audio_tracks[1].clips[0];
    assert_eq!(music.fade_in_frames, 50);
    assert_eq!(music.media_kind, MediaKind::Audio);
}

#[test]
fn reads_text_clip_as_title_and_markers() {
    let p = read_fixture();
    let seq = &p.sequences[0];
    let title = &seq.video_tracks[1].clips[0];
    assert_eq!(title.source_kind, ClipSourceKind::Title);
    assert_eq!(title.start_frame, 25);
    let td = title.title_data.as_ref().unwrap();
    assert_eq!(td.text, "Hello Shotcut");
    assert_eq!(td.style.font_family.as_deref(), Some("DejaVu Sans"));
    assert_eq!(td.style.color_rgb, Some([255, 204, 0]));
    assert!(td.style.position_y.unwrap() > 0.9);
    assert_eq!(title.name, "Hello Shotcut");

    assert_eq!(seq.markers.len(), 2);
    assert_eq!(seq.markers[0].name, "Intro");
    assert_eq!(seq.markers[0].frame, 25);
    assert_eq!(seq.markers[1].frame, 200);
    assert_eq!(seq.markers[1].duration_frames, 50);
    assert_eq!(seq.markers[1].color, "Red");
}

#[test]
fn shotcut_roundtrip_preserves_structure() {
    let p = read_fixture();
    let (xml, report) = encode_shotcut_str(&p, &ConversionOptions::default()).unwrap();
    assert_eq!(report.target_format, NleFormat::Shotcut);
    assert!(xml.contains("<property name=\"shotcut\">1</property>"));
    assert!(xml.contains("shotcut:transition"));
    assert!(xml.contains("dynamictext"));

    let back = parse_shotcut_str(&xml, "Roundtrip").expect("writer output parses");
    let s0 = &p.sequences[0];
    let s1 = &back.sequences[0];
    assert_eq!(s1.video_tracks.len(), s0.video_tracks.len());
    assert_eq!(s1.audio_tracks.len(), s0.audio_tracks.len());
    for (t0, t1) in s0
        .video_tracks
        .iter()
        .chain(s0.audio_tracks.iter())
        .zip(s1.video_tracks.iter().chain(s1.audio_tracks.iter()))
    {
        assert_eq!(t0.name, t1.name);
        assert_eq!(t0.clips.len(), t1.clips.len(), "track {}", t0.name);
        assert_eq!(
            t0.transitions.len(),
            t1.transitions.len(),
            "track {}",
            t0.name
        );
        for (c0, c1) in t0.clips.iter().zip(t1.clips.iter()) {
            assert_eq!(
                (c0.start_frame, c0.end_frame),
                (c1.start_frame, c1.end_frame),
                "{}",
                c0.name
            );
            assert_eq!(
                (c0.source_in_frame, c0.source_out_frame),
                (c1.source_in_frame, c1.source_out_frame),
                "{}",
                c0.name
            );
            assert_eq!(c0.fade_in_frames, c1.fade_in_frames, "{}", c0.name);
            assert_eq!(c0.source_kind, c1.source_kind);
            assert!((c0.volume_db - c1.volume_db).abs() < 1e-6);
            assert!((c0.motion.scale - c1.motion.scale).abs() < 1e-3);
        }
        for (x0, x1) in t0.transitions.iter().zip(t1.transitions.iter()) {
            assert_eq!(
                (x0.start_frame, x0.end_frame),
                (x1.start_frame, x1.end_frame)
            );
        }
    }
    assert!(s1.video_tracks[1].locked);
    assert_eq!(s1.markers.len(), 2);
    assert_eq!(s1.markers[1].duration_frames, 50);
    assert_eq!(s1.markers[1].color, "Red");
    assert_eq!(
        s1.video_tracks[1].clips[0]
            .title_data
            .as_ref()
            .unwrap()
            .text,
        "Hello Shotcut"
    );
}

fn media_clip(id: &str, path: &str, start: i64, end: i64, src_in: i64) -> Clip {
    Clip {
        id: id.into(),
        name: id.into(),
        media_id: format!("m-{path}"),
        media_path: path.into(),
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::Media,
        start_frame: start,
        end_frame: end,
        source_in_frame: src_in,
        source_out_frame: src_in + (end - start),
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        speed_percent: 100.0,
        enabled: true,
        ..Default::default()
    }
}

fn track(kind: TrackKind, name: &str, clips: Vec<Clip>) -> Track {
    Track {
        index: 1,
        kind,
        name: name.into(),
        enabled: true,
        locked: false,
        muted: false,
        solo: false,
        audio_channels: if kind == TrackKind::Audio { 2 } else { 0 },
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        clips,
        transitions: Vec::new(),
        markers: Vec::new(),
    }
}

fn foreign_project() -> Project {
    // Premiere-style: separate linked A/V, a constant 200% speed clip, and a title.
    let mut v1 = media_clip("v1", "/m/a.mov", 0, 100, 10);
    v1.link_group_id = Some("g1".into());
    let mut a1 = media_clip("a1", "/m/a.mov", 0, 100, 10);
    a1.link_group_id = Some("g1".into());
    a1.volume_db = -3.0;
    let mut fast = media_clip("fast", "/m/b.mov", 100, 150, 20);
    fast.speed_percent = 200.0;
    fast.source_out_frame = 20 + 100;
    let title = Clip {
        id: "t".into(),
        name: "Lower third".into(),
        source_kind: ClipSourceKind::Title,
        start_frame: 10,
        end_frame: 60,
        source_fps: Rational::FPS_25,
        enabled: true,
        title_data: Some(TitleData {
            text: "Jane Doe".into(),
            style: TextStyle {
                font_size: Some(72.0),
                color_rgb: Some([255, 255, 255]),
                ..Default::default()
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut vt = track(TrackKind::Video, "V1", vec![v1, fast]);
    vt.transitions.push(Transition {
        name: "Cross Dissolve".into(),
        effect_id: "AE.ADBE Cross Dissolve".into(),
        start_frame: 90,
        end_frame: 110,
        alignment: "center".into(),
        ..Default::default()
    });
    Project {
        name: "Foreign".into(),
        source_format: NleFormat::PremierePro,
        sequences: vec![Sequence {
            id: "s".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 150,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![vt, track(TrackKind::Video, "V2", vec![title])],
            audio_tracks: vec![track(TrackKind::Audio, "A1", vec![a1])],
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: Default::default(),
        }],
        ..Default::default()
    }
}

#[test]
fn writes_foreign_project_merging_linked_audio_speed_and_transition() {
    let proj = foreign_project();
    let (xml, report) = encode_shotcut_str(&proj, &ConversionOptions::default()).unwrap();
    assert_eq!(report.video_clips_converted, 3);
    // Linked audio merged into the V1 entry: no separate audio track remains.
    assert!(!xml.contains("shotcut:audio"), "{xml}");
    assert!(xml.contains("<property name=\"mlt_service\">timewarp</property>"));
    assert!(xml.contains("<property name=\"warp_speed\">2</property>"));

    let back = parse_shotcut_str(&xml, "Back").unwrap();
    let seq = &back.sequences[0];
    let v1 = &seq.video_tracks[0];
    assert_eq!(v1.clips.len(), 2);
    assert_eq!((v1.clips[0].start_frame, v1.clips[0].end_frame), (0, 100));
    assert_eq!(
        (v1.clips[0].source_in_frame, v1.clips[0].source_out_frame),
        (10, 110)
    );
    let fast = &v1.clips[1];
    assert_eq!((fast.start_frame, fast.end_frame), (100, 150));
    assert!((fast.speed_percent - 200.0).abs() < 1e-6);
    assert_eq!((fast.source_in_frame, fast.source_out_frame), (20, 120));
    assert_eq!(v1.transitions.len(), 1);
    assert_eq!(
        (v1.transitions[0].start_frame, v1.transitions[0].end_frame),
        (90, 110)
    );

    // Merged audio comes back as a linked companion clip with its gain; the unlinked fast clip
    // was written with its audio muted, so it has no companion.
    let companion = &seq.audio_tracks[0];
    assert_eq!(companion.clips.len(), 1);
    assert!((companion.clips[0].volume_db + 3.0).abs() < 1e-6);
    assert_eq!(companion.clips[0].link_group_id, v1.clips[0].link_group_id);

    let title = &seq.video_tracks[1].clips[0];
    assert_eq!(title.source_kind, ClipSourceKind::Title);
    assert_eq!(title.title_data.as_ref().unwrap().text, "Jane Doe");
    assert_eq!((title.start_frame, title.end_frame), (10, 60));
}

#[test]
fn writer_mutes_unmerged_video_audio_and_keeps_separate_audio_tracks() {
    let mut proj = foreign_project();
    // Break the link so audio stays on its own track.
    proj.sequences[0].audio_tracks[0].clips[0].link_group_id = None;
    let (xml, _) = encode_shotcut_str(&proj, &ConversionOptions::default()).unwrap();
    assert!(xml.contains("<property name=\"shotcut:audio\">1</property>"));
    assert!(xml.contains("<property name=\"audio_index\">-1</property>"));
    let back = parse_shotcut_str(&xml, "Back").unwrap();
    let seq = &back.sequences[0];
    // No companion track for V1 (its audio is muted), only the real A1.
    assert_eq!(seq.audio_tracks.len(), 1);
    assert_eq!(seq.audio_tracks[0].name, "A1");
    assert!((seq.audio_tracks[0].clips[0].volume_db + 3.0).abs() < 1e-6);
}

#[test]
fn xml_interchange_dispatch_routes_shotcut_mlt() {
    let dir = std::env::temp_dir().join("aagedal_nle_shotcut_dispatch_test");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("project.mlt");
    std::fs::write(&path, SHOTCUT_FIXTURE).unwrap();
    let p = read_shotcut_file(&path).unwrap();
    assert_eq!(p.source_format, NleFormat::Shotcut);
    let p2 = crate::read_xml_interchange_file(&path).unwrap();
    assert_eq!(p2.source_format, NleFormat::Shotcut);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hostile_frame_values_do_not_panic() {
    let big = i64::MAX.to_string();
    let neg = i64::MIN.to_string();
    for (a, b, c) in [
        (big.as_str(), big.as_str(), big.as_str()),
        (neg.as_str(), big.as_str(), neg.as_str()),
        ("0", big.as_str(), "0"),
        (big.as_str(), "0", big.as_str()),
        ("1e300", "-1e300", "99999999999:00:00:00"),
    ] {
        let xml = format!(
            r##"<mlt title="Shotcut"><profile width="1920" height="1080" frame_rate_num="25" frame_rate_den="1"/>
  <producer id="p0" in="0" out="{a}"><property name="resource">/a.mp4</property><property name="mlt_service">avformat</property></producer>
  <producer id="p1" in="0" out="{b}"><property name="resource">/b.mp4</property><property name="mlt_service">avformat</property></producer>
  <tractor id="tr0" in="0" out="{b}"><property name="shotcut:transition">lumaMix</property>
    <track producer="p0" in="{a}" out="{b}"/><track producer="p1" in="{c}" out="{b}"/>
    <transition><property name="mlt_service">luma</property></transition></tractor>
  <playlist id="pl0"><property name="shotcut:video">1</property>
    <blank length="{a}"/>
    <entry producer="p0" in="{c}" out="{a}"/>
    <entry producer="tr0" in="{a}" out="{b}"/>
    <entry producer="p1" in="{c}" out="{b}"/>
    <entry producer="tr0" in="0" out="{b}"/>
  </playlist>
  <tractor id="main"><property name="shotcut">1</property>
    <property name="shotcut:markers"/>
    <track producer="pl0"/></tractor>
</mlt>"##
        );
        let _ = crate::shotcut::reader::parse_shotcut_str(&xml, "x");
    }
}
