use super::*;
use crate::model::{BlendMode, MediaKind, MotionTransform, RetimeInterpolation};
use std::collections::BTreeMap;

fn make_media_clip(
    id: &str,
    name: &str,
    path: &str,
    start: i64,
    end: i64,
    src_in: i64,
    src_out: i64,
) -> Clip {
    Clip {
        id: id.into(),
        name: name.into(),
        media_id: id.into(),
        media_path: path.into(),
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::Media,
        active_angle: None,
        start_frame: start,
        end_frame: end,
        source_in_frame: src_in,
        source_out_frame: src_out,
        start_ticks: None,
        end_ticks: None,
        source_in_ticks: None,
        source_out_ticks: None,
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        speed_percent: 100.0,
        reversed: false,
        speed_keyframes: Vec::new(),
        retime_interpolation: RetimeInterpolation::Default,
        enabled: true,
        audio_channel: 0,
        link_group_id: None,
        label_name: None,
        label_preset_index: None,
        motion: MotionTransform::default(),
        opacity: 100.0,
        blend_mode: BlendMode::Normal,
        lumetri_effects: Vec::new(),
        effects: Vec::new(),
        markers: Vec::new(),
        ..Default::default()
    }
}

fn make_track(index: usize, name: &str, kind: TrackKind, clips: Vec<Clip>) -> Track {
    Track {
        index,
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

#[test]
fn flattens_multicam_angle_cuts_and_removes_helper_sequence() {
    let mc_seq = Sequence {
        id: "mc-1".into(),
        name: "Multicam_3Cam".into(),
        kind: SequenceKind::MulticamClip,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 200,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![
            make_track(
                1,
                "Camera 1",
                TrackKind::Video,
                vec![make_media_clip(
                    "cam1",
                    "CamA.mov",
                    "/media/CamA.mov",
                    0,
                    200,
                    10,
                    210,
                )],
            ),
            make_track(
                2,
                "Camera 2",
                TrackKind::Video,
                vec![make_media_clip(
                    "cam2",
                    "CamB.mov",
                    "/media/CamB.mov",
                    0,
                    200,
                    50,
                    250,
                )],
            ),
        ],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut cut1 = make_media_clip("cut1", "MC Cut 1", "", 0, 75, 0, 75);
    cut1.source_kind = ClipSourceKind::MulticamClip;
    cut1.media_id = "mc-1".into();
    cut1.active_angle = Some("Camera 1".into());

    let mut cut2 = make_media_clip("cut2", "MC Cut 2", "", 75, 150, 75, 150);
    cut2.source_kind = ClipSourceKind::MulticamClip;
    cut2.media_id = "mc-1".into();
    cut2.active_angle = Some("Camera 2".into());

    let main_seq = Sequence {
        id: "main".into(),
        name: "Main Edit".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 150,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![cut1, cut2])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut project = Project {
        sequences: vec![mc_seq, main_seq],
        ..Default::default()
    };

    let summary = flatten_nested_and_multicam_clips(&mut project);
    assert_eq!(summary.clips_flattened, 2);
    assert_eq!(summary.multicam_clips_flattened, 2);
    assert_eq!(summary.helper_sequences_removed, 1);
    assert_eq!(project.sequences.len(), 1);

    let clips = &project.sequences[0].video_tracks[0].clips;
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0].source_kind, ClipSourceKind::Media);
    assert_eq!(clips[0].media_path, "/media/CamA.mov");
    assert_eq!((clips[0].start_frame, clips[0].end_frame), (0, 75));
    assert_eq!(
        (clips[0].source_in_frame, clips[0].source_out_frame),
        (10, 85)
    );

    assert_eq!(clips[1].source_kind, ClipSourceKind::Media);
    assert_eq!(clips[1].media_path, "/media/CamB.mov");
    assert_eq!((clips[1].start_frame, clips[1].end_frame), (75, 150));
    assert_eq!(
        (clips[1].source_in_frame, clips[1].source_out_frame),
        (125, 200)
    );
}

#[test]
fn flattens_multilayer_compound_clip_into_multiple_tracks() {
    let comp_seq = Sequence {
        id: "comp-1".into(),
        name: "Logo_Compound".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![
            make_track(
                1,
                "V1",
                TrackKind::Video,
                vec![make_media_clip(
                    "bg",
                    "BG.mov",
                    "/media/BG.mov",
                    0,
                    100,
                    0,
                    100,
                )],
            ),
            make_track(
                2,
                "V2",
                TrackKind::Video,
                vec![make_media_clip(
                    "fg",
                    "Logo.png",
                    "/media/Logo.png",
                    20,
                    80,
                    0,
                    60,
                )],
            ),
        ],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut comp_clip = make_media_clip("c1", "Logo_Compound", "", 50, 120, 10, 80);
    comp_clip.source_kind = ClipSourceKind::CompoundClip;
    comp_clip.media_id = "comp-1".into();
    comp_clip.opacity = 50.0;

    let main_seq = Sequence {
        id: "main".into(),
        name: "Main".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 120,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![comp_clip])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut project = Project {
        sequences: vec![comp_seq, main_seq],
        ..Default::default()
    };

    let summary = flatten_nested_and_multicam_clips(&mut project);
    assert_eq!(summary.compound_clips_flattened, 1);
    assert_eq!(project.sequences.len(), 1);
    assert_eq!(project.sequences[0].video_tracks.len(), 2);

    let v1 = &project.sequences[0].video_tracks[0].clips[0];
    assert_eq!(v1.media_path, "/media/BG.mov");
    assert_eq!((v1.start_frame, v1.end_frame), (50, 120));
    assert_eq!((v1.source_in_frame, v1.source_out_frame), (10, 80));
    assert!((v1.opacity - 50.0).abs() < 1e-6);

    let v2 = &project.sequences[0].video_tracks[1].clips[0];
    assert_eq!(v2.media_path, "/media/Logo.png");
    // inner 20..80 sliced against window 10..80 -> offset +10..+70 -> parent 60..120
    assert_eq!((v2.start_frame, v2.end_frame), (60, 120));
    assert!((v2.opacity - 50.0).abs() < 1e-6);
}

#[test]
fn handles_missing_nested_sequence_gracefully() {
    let mut missing = make_media_clip("m1", "MissingNest", "", 0, 50, 0, 50);
    missing.source_kind = ClipSourceKind::NestedSequence;
    missing.media_id = "non-existent".into();

    let main_seq = Sequence {
        id: "main".into(),
        name: "Main".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 50,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![missing])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut project = Project {
        sequences: vec![main_seq],
        ..Default::default()
    };

    let summary = flatten_nested_and_multicam_clips(&mut project);
    assert_eq!(summary.clips_flattened, 0);
    assert_eq!(summary.messages.len(), 1);
    assert_eq!(summary.messages[0].code, "FLATTEN_UNRESOLVED");
    assert_eq!(project.sequences[0].video_tracks[0].clips.len(), 1);
}

#[test]
fn flattens_premiere_multicam_audio_channels_empty_leading_nest_track_and_nested_scale() {
    let mut a_ch1 = make_media_clip("a1", "FX6.MXF", "/media/FX6.MXF", 0, 200, 0, 200);
    a_ch1.media_kind = MediaKind::Audio;
    a_ch1.audio_channel = 1;
    let mut a_ch5 = make_media_clip("a5", "FX6.MXF", "/media/FX6.MXF", 0, 200, 0, 200);
    a_ch5.media_kind = MediaKind::Audio;
    a_ch5.audio_channel = 5;

    let mc_seq = Sequence {
        id: "mc-1".into(),
        name: "FX6_Multicam".into(),
        kind: SequenceKind::MulticamClip,
        width: 3840,
        height: 2160,
        frame_rate: Rational::FPS_50,
        duration_frames: 200,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(
            1,
            "V1",
            TrackKind::Video,
            vec![make_media_clip("v1", "FX6.MXF", "/media/FX6.MXF", 0, 200, 0, 200)],
        )],
        audio_tracks: vec![
            make_track(1, "A1", TrackKind::Audio, vec![a_ch1]),
            make_track(2, "A2", TrackKind::Audio, Vec::new()),
            make_track(3, "A3", TrackKind::Audio, Vec::new()),
            make_track(4, "A4", TrackKind::Audio, Vec::new()),
            make_track(5, "A5", TrackKind::Audio, vec![a_ch5]),
        ],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    // Nested sequence with empty V1 and scaled clip on V2
    let mut inner_v2 = make_media_clip("nv2", "Face.MOV", "/media/Face.MOV", 0, 100, 0, 100);
    inner_v2.motion.scale = 50.0;
    let nest_seq = Sequence {
        id: "nest-1".into(),
        name: "Nested Sequence 01".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_50,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![
            make_track(1, "V1", TrackKind::Video, Vec::new()),
            make_track(2, "V2", TrackKind::Video, vec![inner_v2]),
        ],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut outer_a1 = make_media_clip("oa1", "FX6_Multicam", "", 0, 100, 0, 100);
    outer_a1.media_kind = MediaKind::Audio;
    outer_a1.source_kind = ClipSourceKind::MulticamClip;
    outer_a1.media_id = "mc-1".into();
    outer_a1.audio_channel = 1;

    let mut outer_a5 = make_media_clip("oa5", "FX6_Multicam", "", 0, 100, 0, 100);
    outer_a5.media_kind = MediaKind::Audio;
    outer_a5.source_kind = ClipSourceKind::MulticamClip;
    outer_a5.media_id = "mc-1".into();
    outer_a5.audio_channel = 5;

    let mut outer_nest = make_media_clip("onest", "Nested Sequence 01", "", 100, 200, 0, 100);
    outer_nest.source_kind = ClipSourceKind::NestedSequence;
    outer_nest.media_id = "nest-1".into();
    outer_nest.motion.scale = 80.0;

    let main_seq = Sequence {
        id: "main".into(),
        name: "Multicam".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_50,
        duration_frames: 200,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![
            make_track(1, "V1", TrackKind::Video, Vec::new()),
            make_track(2, "V2", TrackKind::Video, vec![outer_nest]),
        ],
        audio_tracks: vec![
            make_track(1, "A1", TrackKind::Audio, vec![outer_a1]),
            make_track(2, "A5", TrackKind::Audio, vec![outer_a5]),
        ],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut project = Project {
        sequences: vec![mc_seq, nest_seq, main_seq],
        ..Default::default()
    };

    flatten_nested_and_multicam_clips(&mut project);
    let main = project
        .sequences
        .iter()
        .find(|s| s.name == "Multicam")
        .expect("main seq");
    // Empty leading V1 inside Nested Sequence 01 rebases V2 directly onto parent V2 (no V3 spill)
    assert_eq!(main.video_tracks.len(), 2);
    let flat_v2 = &main.video_tracks[1].clips[0];
    assert_eq!(flat_v2.media_path, "/media/Face.MOV");
    // 50% inner * 80% outer = 40%
    assert!((flat_v2.motion.scale - 40.0).abs() < 1e-4);
    // Premiere multicam adaptive audio tracks resolve channel 1 -> ch 1 and channel 5 -> ch 5
    assert_eq!(main.audio_tracks[0].clips[0].audio_channel, 1);
    assert_eq!(main.audio_tracks[1].clips[0].audio_channel, 5);
}

#[test]
fn flattens_mixed_fps_head_trimmed_keyframes_and_inner_freeze_accurately() {
    // 50fps inner sequence with an opacity ramp 0->100 over 0..4s (frames 0..200) and a freeze clip
    let mut ramped = make_media_clip("v-ramp", "Ramp.mov", "/media/Ramp.mov", 0, 200, 0, 200);
    ramped.source_fps = Rational::FPS_50;
    ramped.opacity_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 4.0,
            value: 100.0,
            interpolation: Default::default(),
        },
    ];

    let mut frozen = make_media_clip("v-freeze", "Freeze.mov", "/media/Freeze.mov", 200, 300, 42, 43);
    frozen.source_fps = Rational::FPS_50;
    frozen.speed_percent = 0.0;

    let inner_seq = Sequence {
        id: "inner-50".into(),
        name: "Inner50".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_50,
        duration_frames: 300,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![ramped, frozen])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    // 25fps parent referencing frames 100..250 of the 50fps inner sequence (t=2s..5s)
    let mut outer = Clip {
        id: "outer-1".into(),
        name: "Inner50".into(),
        media_id: "inner-50".into(),
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::CompoundClip,
        start_frame: 0,
        end_frame: 75, // 3s at 25fps
        source_in_frame: 100, // 2.0s at 50fps
        source_out_frame: 250, // 5.0s at 50fps
        source_fps: Rational::FPS_50,
        ..Default::default()
    };
    outer.speed_percent = 100.0;

    let parent_seq = Sequence {
        id: "parent-25".into(),
        name: "Parent25".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 75,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut project = Project {
        sequences: vec![inner_seq, parent_seq],
        ..Default::default()
    };

    flatten_nested_and_multicam_clips(&mut project);
    let parent = project.sequences.iter().find(|s| s.id == "parent-25").unwrap();
    let clips = &parent.video_tracks[0].clips;
    assert_eq!(clips.len(), 2, "expected ramped + freeze clips without double FPS scaling");

    // Ramped clip covers t=2s..4s (parent frames 0..50), so opacity at t=0 must interpolate to 50.0, not snap back to 0.0!
    assert_eq!(clips[0].start_frame, 0);
    assert_eq!(clips[0].end_frame, 50);
    assert!((clips[0].opacity_keyframes[0].time_sec - 0.0).abs() < 1e-4);
    assert!((clips[0].opacity_keyframes[0].value - 50.0).abs() < 1e-3);

    // Freeze clip covers inner frames 200..250 (parent frames 50..75) and must hold source_in_frame == 42
    assert_eq!(clips[1].start_frame, 50);
    assert_eq!(clips[1].end_frame, 75);
    assert_eq!(clips[1].source_in_frame, 42);
    assert_eq!(clips[1].speed_percent, 0.0);
}

#[test]
fn flatten_inverted_outer_range_does_not_panic_and_speed_ramp_slice_updates_source_and_speed() {
    use crate::SpeedKeyframe;

    // Inner clip at 25fps: 0..200f (0s..8s) with a ramp:
    //   0s..4s: 100% (source 0s..4s)
    //   4s..8s: 200% (source 4s..12s)
    // Average speed on the clip is 150%, while slicing 4s..8s falls strictly inside the 200% segment.
    let mut ramp_clip = Clip {
        id: "inner-ramp".into(),
        name: "RampClip".into(),
        media_id: "m1".into(),
        media_path: "/Media/Ramp.mov".into(),
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::Media,
        start_frame: 0,
        end_frame: 200,
        source_in_frame: 0,
        source_out_frame: 300,
        source_fps: Rational::FPS_25,
        speed_percent: 150.0,
        speed_keyframes: vec![
            SpeedKeyframe {
                timeline_sec: 0.0,
                source_sec: 0.0,
                ..Default::default()
            },
            SpeedKeyframe {
                timeline_sec: 4.0,
                source_sec: 4.0,
                ..Default::default()
            },
            SpeedKeyframe {
                timeline_sec: 8.0,
                source_sec: 12.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    ramp_clip.enabled = true;

    let inner_seq = Sequence {
        id: "inner-seq".into(),
        name: "InnerSeq".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 200,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![ramp_clip])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    // Outer 1: malformed inverted clip (end_frame < start_frame) must not panic
    let inverted_outer = Clip {
        id: "outer-inverted".into(),
        name: "Inverted".into(),
        media_id: "inner-seq".into(),
        source_kind: ClipSourceKind::NestedSequence,
        start_frame: 50,
        end_frame: 10,
        source_in_frame: 0,
        source_out_frame: 50,
        source_fps: Rational::FPS_25,
        speed_percent: 100.0,
        enabled: true,
        ..Default::default()
    };

    // Outer 2: slices inner 100..200 (4s..8s, the 200% segment -> source 100..300)
    let ramp_slice_outer = Clip {
        id: "outer-slice".into(),
        name: "Slice".into(),
        media_id: "inner-seq".into(),
        source_kind: ClipSourceKind::NestedSequence,
        start_frame: 0,
        end_frame: 100,
        source_in_frame: 100,
        source_out_frame: 200,
        source_fps: Rational::FPS_25,
        speed_percent: 100.0,
        enabled: true,
        ..Default::default()
    };

    let parent_seq = Sequence {
        id: "parent-seq".into(),
        name: "Parent".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(
            1,
            "V1",
            TrackKind::Video,
            vec![inverted_outer, ramp_slice_outer],
        )],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut project = Project {
        sequences: vec![inner_seq, parent_seq],
        ..Default::default()
    };

    flatten_nested_and_multicam_clips(&mut project);
    let parent = project.sequences.iter().find(|s| s.id == "parent-seq").unwrap();
    let clips = &parent.video_tracks[0].clips;
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].source_in_frame, 100, "4s at 25fps = frame 100");
    assert_eq!(clips[0].source_out_frame, 300, "12s at 25fps = frame 300");
    assert!((clips[0].speed_percent - 200.0).abs() < 1e-3);
    assert!(clips[0].speed_keyframes.is_empty());
}

#[test]
fn flatten_syncs_single_keyframe_collapse_and_folds_outer_scalars_into_curves() {
    // Inner video clip has:
    // - opacity ramp 40 -> 80 over 0..4s (trimmed to 2..4s -> 60 -> 80)
    // - scale ramp 100 -> 150 finishing at 1.0s (trimmed to 2..4s -> collapses to 1 kf at 150%!)
    let mut inner_v = make_media_clip("iv", "Shot.mov", "/media/Shot.mov", 0, 100, 0, 100);
    inner_v.opacity = 100.0;
    inner_v.opacity_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 40.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 4.0,
            value: 80.0,
            interpolation: Default::default(),
        },
    ];
    inner_v.motion.scale = 100.0;
    inner_v.motion.scale_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 100.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 1.0,
            value: 150.0,
            interpolation: Default::default(),
        },
    ];

    // Inner audio clip has a volume curve (0 dB -> -6 dB) and pan curve (-20 -> 20) over 0..4s
    let mut inner_a = make_media_clip("ia", "Shot.mov", "/media/Shot.mov", 0, 100, 0, 100);
    inner_a.media_kind = MediaKind::Audio;
    inner_a.volume_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 4.0,
            value: -6.0,
            interpolation: Default::default(),
        },
    ];
    inner_a.pan_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: -20.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 4.0,
            value: 20.0,
            interpolation: Default::default(),
        },
    ];

    let comp_seq = Sequence {
        id: "comp-kf".into(),
        name: "CompKF".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![inner_v])],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![inner_a])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    // Trim outer compound to second half (frames 50..100 -> inner 2.0s..4.0s)
    let mut outer_v = make_media_clip("ov", "CompKF", "", 0, 50, 50, 100);
    outer_v.source_kind = ClipSourceKind::CompoundClip;
    outer_v.media_id = "comp-kf".into();
    outer_v.opacity = 50.0;

    let mut outer_a = make_media_clip("oa", "CompKF", "", 0, 50, 50, 100);
    outer_a.media_kind = MediaKind::Audio;
    outer_a.source_kind = ClipSourceKind::CompoundClip;
    outer_a.media_id = "comp-kf".into();
    outer_a.volume_db = -3.0;
    outer_a.pan = 10.0;

    let main_seq = Sequence {
        id: "main-kf".into(),
        name: "MainKF".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 50,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer_v])],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![outer_a])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut proj = Project {
        sequences: vec![comp_seq, main_seq],
        ..Default::default()
    };
    flatten_nested_and_multicam_clips(&mut proj);
    let main = proj.sequences.iter().find(|s| s.id == "main-kf").unwrap();

    let fv = &main.video_tracks[0].clips[0];
    // Scale ramp finished at 1s before trimmed 2..4s window -> collapsed to 1 kf -> synced to static 150%
    assert!(fv.motion.scale_keyframes.is_empty());
    assert!((fv.motion.scale - 150.0).abs() < 1e-4);
    // Inner opacity 2..4s is [60, 80]; outer 50% folds into [30, 40]
    assert_eq!(fv.opacity_keyframes.len(), 2);
    assert!((fv.opacity_keyframes[0].value - 30.0).abs() < 1e-4);
    assert!((fv.opacity_keyframes[1].value - 40.0).abs() < 1e-4);

    let fa = &main.audio_tracks[0].clips[0];
    // Inner volume 2..4s is [-3, -6]; outer -3dB folds into [-6, -9]
    assert_eq!(fa.volume_keyframes.len(), 2);
    assert!((fa.volume_keyframes[0].value - (-6.0)).abs() < 1e-4);
    assert!((fa.volume_keyframes[1].value - (-9.0)).abs() < 1e-4);
    // Inner pan 2..4s is [0, 20]; outer +10 folds into [10, 30]
    assert_eq!(fa.pan_keyframes.len(), 2);
    assert!((fa.pan_keyframes[0].value - 10.0).abs() < 1e-4);
    assert!((fa.pan_keyframes[1].value - 30.0).abs() < 1e-4);
}

#[test]
fn flatten_cyclic_nested_emits_warning_and_preserves_helper_sequence() {
    let mut a_to_b = make_media_clip("c-ab", "CompB", "", 0, 50, 0, 50);
    a_to_b.source_kind = ClipSourceKind::CompoundClip;
    a_to_b.media_id = "seq-b".into();

    let mut b_to_a = make_media_clip("c-ba", "MainA", "", 0, 50, 0, 50);
    b_to_a.source_kind = ClipSourceKind::NestedSequence;
    b_to_a.media_id = "seq-a".into();

    let seq_a = Sequence {
        id: "seq-a".into(),
        name: "MainA".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 50,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![a_to_b])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    let seq_b = Sequence {
        id: "seq-b".into(),
        name: "CompB".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 50,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![b_to_a])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut proj = Project {
        sequences: vec![seq_a, seq_b],
        ..Default::default()
    };
    let summary = flatten_nested_and_multicam_clips(&mut proj);
    assert!(
        summary.messages.iter().any(|m| m.code == "FLATTEN_UNRESOLVED"),
        "cycle must emit FLATTEN_UNRESOLVED warning"
    );
    // Helper sequence `seq-b` must NOT be deleted when expansion failed due to cycle
    assert!(proj.sequences.iter().any(|s| s.id == "seq-b"));
    let main = proj.sequences.iter().find(|s| s.id == "seq-a").unwrap();
    assert_eq!(main.video_tracks[0].clips[0].media_id, "seq-b");
}

#[test]
fn flatten_folds_inner_track_volume_pan_and_composes_new_motion_and_fade_curves() {
    // 1. Inner audio clips on a track with volume_db = -4.0, pan = -15.0
    let mut inner_static = make_media_clip("ia-static", "A.wav", "/media/A.wav", 0, 50, 0, 50);
    inner_static.media_kind = MediaKind::Audio;
    inner_static.volume_db = -2.0;
    inner_static.pan = 5.0;
    inner_static.fade_in_frames = 10;
    inner_static.fade_in_curve = Some([0.2, 0.8]);
    inner_static.fade_out_frames = 20;
    inner_static.fade_out_curve = Some([0.7, 0.3]);

    let mut inner_kf = make_media_clip("ia-kf", "B.wav", "/media/B.wav", 50, 100, 0, 50);
    inner_kf.media_kind = MediaKind::Audio;
    inner_kf.volume_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 2.0,
            value: -6.0,
            interpolation: Default::default(),
        },
    ];
    inner_kf.pan_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: -10.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 2.0,
            value: 10.0,
            interpolation: Default::default(),
        },
    ];

    let mut inner_audio_track = make_track(
        1,
        "A1",
        TrackKind::Audio,
        vec![inner_static, inner_kf],
    );
    inner_audio_track.volume_db = -4.0;
    inner_audio_track.pan = -15.0;

    // 2. Inner video clip with non-identity motion (scale + softness + pitch/yaw + corner_pin)
    let mut inner_vid = make_media_clip("iv-motion", "V.mov", "/media/V.mov", 0, 100, 0, 100);
    inner_vid.motion.scale = 120.0;
    inner_vid.motion.crop_softness = -10.0;
    inner_vid.motion.pitch = 5.0;
    inner_vid.motion.yaw = -3.0;
    inner_vid.motion.corner_pin = Some(crate::CornerPin {
        top_left: (0.01, 0.02),
        top_right: (0.0, 0.0),
        bot_left: (0.0, 0.0),
        bot_right: (-0.01, -0.02),
    });
    inner_vid.fade_in_frames = 15;
    inner_vid.fade_in_curve = Some([0.1, 0.9]);
    inner_vid.fade_out_frames = 10;
    inner_vid.fade_out_curve = Some([0.8, 0.2]);

    let comp_seq = Sequence {
        id: "comp-ir".into(),
        name: "CompIR".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![inner_vid])],
        audio_tracks: vec![inner_audio_track],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    // Outer reversed audio clip covering 0..50 (static inner clip) with outer fade_in overriding swapped fade_in
    let mut outer_a_rev = make_media_clip("oa-rev", "CompIR", "", 0, 50, 0, 50);
    outer_a_rev.media_kind = MediaKind::Audio;
    outer_a_rev.source_kind = ClipSourceKind::CompoundClip;
    outer_a_rev.media_id = "comp-ir".into();
    outer_a_rev.reversed = true;
    outer_a_rev.volume_db = -3.0;
    outer_a_rev.pan = 10.0;
    outer_a_rev.fade_in_frames = 25; // wins over swapped inner fade_out (20)
    outer_a_rev.fade_in_curve = Some([0.4, 0.6]);

    // Outer forward audio clip covering 50..100 (keyframed inner clip)
    let mut outer_a_kf = make_media_clip("oa-kf", "CompIR", "", 50, 100, 50, 100);
    outer_a_kf.media_kind = MediaKind::Audio;
    outer_a_kf.source_kind = ClipSourceKind::CompoundClip;
    outer_a_kf.media_id = "comp-ir".into();
    outer_a_kf.volume_db = -1.0;
    outer_a_kf.pan = 5.0;

    // Outer video clip trimming head by 20 frames (clears inner 15f fade_in + curve) and composing motion
    let mut outer_v = make_media_clip("ov", "CompIR", "", 0, 80, 20, 100);
    outer_v.source_kind = ClipSourceKind::CompoundClip;
    outer_v.media_id = "comp-ir".into();
    outer_v.motion.scale = 50.0;
    outer_v.motion.crop_softness = -15.0;
    outer_v.motion.pitch = 7.0;
    outer_v.motion.yaw = 8.0;
    outer_v.motion.corner_pin = Some(crate::CornerPin {
        top_left: (0.02, -0.01),
        top_right: (0.03, 0.04),
        bot_left: (0.0, 0.0),
        bot_right: (0.0, 0.0),
    });
    outer_v.fade_out_frames = 30;
    outer_v.fade_out_curve = Some([0.6, 0.4]);

    let main_seq = Sequence {
        id: "main-ir".into(),
        name: "MainIR".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer_v])],
        audio_tracks: vec![make_track(
            1,
            "A1",
            TrackKind::Audio,
            vec![outer_a_rev, outer_a_kf],
        )],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut proj = Project {
        sequences: vec![comp_seq, main_seq],
        ..Default::default()
    };
    flatten_nested_and_multicam_clips(&mut proj);
    let main = proj.sequences.iter().find(|s| s.id == "main-ir").unwrap();

    // Check static reversed audio clip:
    // volume: inner(-2) + inner_track(-4) + outer(-3) = -9 dB
    // pan: inner(5) + inner_track(-15) + outer(10) = 0
    // fade_in: outer(25) won over swapped inner fade_out(20) -> curve is outer [0.4, 0.6]
    // fade_out: swapped from inner fade_in(10) -> curve is inner fade_in_curve [0.2, 0.8]
    let fa0 = &main.audio_tracks[0].clips[0];
    assert!((fa0.volume_db - (-9.0)).abs() < 1e-4);
    assert!(fa0.pan.abs() < 1e-4);
    assert_eq!(fa0.fade_in_frames, 25);
    assert_eq!(fa0.fade_in_curve, Some([0.4, 0.6]));
    assert_eq!(fa0.fade_out_frames, 10);
    assert_eq!(fa0.fade_out_curve, Some([0.2, 0.8]));

    // Check keyframed audio clip:
    // volume kfs: [0, -6] + inner_track(-4) + outer(-1) = [-5, -11]
    // pan kfs: [-10, 10] + inner_track(-15) + outer(5) = [-20, 0]
    let fa1 = &main.audio_tracks[0].clips[1];
    assert_eq!(fa1.volume_keyframes.len(), 2);
    assert!((fa1.volume_keyframes[0].value - (-5.0)).abs() < 1e-4);
    assert!((fa1.volume_keyframes[1].value - (-11.0)).abs() < 1e-4);
    assert_eq!(fa1.pan_keyframes.len(), 2);
    assert!((fa1.pan_keyframes[0].value - (-20.0)).abs() < 1e-4);
    assert!(fa1.pan_keyframes[1].value.abs() < 1e-4);

    // Check video clip motion composition and fade curve trim/override:
    let fv = &main.video_tracks[0].clips[0];
    assert!((fv.motion.scale - 60.0).abs() < 1e-4);
    assert!((fv.motion.crop_softness - (-25.0)).abs() < 1e-4);
    assert!((fv.motion.pitch - 12.0).abs() < 1e-4);
    assert!((fv.motion.yaw - 5.0).abs() < 1e-4);
    let cp = fv.motion.corner_pin.expect("composed corner_pin");
    assert!((cp.top_left.0 - 0.03).abs() < 1e-6);
    assert!((cp.top_left.1 - 0.01).abs() < 1e-6);
    assert!((cp.top_right.0 - 0.03).abs() < 1e-6);
    assert!((cp.top_right.1 - 0.04).abs() < 1e-6);
    assert!((cp.bot_right.0 - (-0.01)).abs() < 1e-6);
    assert!((cp.bot_right.1 - (-0.02)).abs() < 1e-6);
    // Head trimmed by 20 frames cleared inner 15f fade_in and its curve
    assert_eq!(fv.fade_in_frames, 0);
    assert_eq!(fv.fade_in_curve, None);
    // Outer 30f fade_out beat inner 10f fade_out and propagated outer curve
    assert_eq!(fv.fade_out_frames, 30);
    assert_eq!(fv.fade_out_curve, Some([0.6, 0.4]));
}

#[test]
fn flatten_fixes_opacity_fade_in_cw_rotation_scale_y_kfs_and_sticky_has_keyframes() {
    let fps = Rational::FPS_25;

    let mut inner_clip = make_media_clip("c1", "Clip 1", "/media/c1.mov", 0, 100, 0, 100);
    inner_clip.opacity = 80.0;
    inner_clip.motion.position_x = 0.25; // +480 px right on 1920x1080
    inner_clip.motion.position_y = 0.0;
    inner_clip.motion.scale = 100.0;
    inner_clip.motion.scale_y = Some(50.0);
    // Keyframes only before trim start (will collapse to static when outer starts at frame 25 = 1.0s)
    inner_clip.motion.has_keyframes = true;
    inner_clip.motion.rotation_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 0.5,
            value: 10.0,
            interpolation: Default::default(),
        },
    ];

    let comp_seq = Sequence {
        id: "comp-fix".into(),
        name: "Comp Fix".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![inner_clip])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut outer = make_media_clip("outer-fix", "Outer", "", 0, 50, 25, 75);
    outer.source_kind = ClipSourceKind::CompoundClip;
    outer.media_id = "comp-fix".into();
    // Fade-in from 0% -> 100% with outer.opacity == 0.0 (as Premiere sets it)
    outer.opacity = 0.0;
    outer.opacity_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 1.0,
            value: 100.0,
            interpolation: Default::default(),
        },
    ];
    // CW +90 deg rotation, scale_y = 200% with keyframes 200% -> 300%, and outer crop keyframes
    outer.motion.rotation = 90.0;
    outer.motion.scale = 100.0;
    outer.motion.scale_y = Some(200.0);
    outer.motion.scale_y_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 200.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 2.0,
            value: 300.0,
            interpolation: Default::default(),
        },
    ];
    outer.motion.crop_left_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 5.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 2.0,
            value: 15.0,
            interpolation: Default::default(),
        },
    ];

    let main_seq = Sequence {
        id: "main-fix".into(),
        name: "Main Fix".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 50,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer])],
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut proj = Project {
        sequences: vec![comp_seq, main_seq],
        ..Default::default()
    };
    flatten_nested_and_multicam_clips(&mut proj);
    let main = proj.sequences.iter().find(|s| s.id == "main-fix").unwrap();
    let flat = &main.video_tracks[0].clips[0];

    // 1. Outer opacity fade-in starting at 0% must scale by inner opacity (80%), NOT wipe to 0%.
    assert_eq!(flat.opacity_keyframes.len(), 2);
    assert!(flat.opacity_keyframes[0].value.abs() < 1e-4);
    assert!((flat.opacity_keyframes[1].value - 80.0).abs() < 1e-4);

    // 2. +90° CW rotation in +X right, +Y up on 1920x1080 maps (+480px, 0) -> (0, -480px) = (0, -480/1080).
    assert!(flat.motion.position_x.abs() < 1e-4);
    assert!(
        (flat.motion.position_y - (-480.0 / 1080.0)).abs() < 1e-4,
        "expected CW aspect-corrected position_y=-0.4444, got {}",
        flat.motion.position_y
    );

    // 3. scale_y_keyframes scaled by inner_base_scale_y (50%) once -> [100%, 150%], not double-scaled [200%, 300%].
    assert_eq!(flat.motion.scale_y_keyframes.len(), 2);
    assert!((flat.motion.scale_y_keyframes[0].value - 100.0).abs() < 1e-4);
    assert!((flat.motion.scale_y_keyframes[1].value - 150.0).abs() < 1e-4);

    // 4. Outer crop_left_keyframes propagated onto composed motion.
    assert_eq!(flat.motion.crop_left_keyframes.len(), 2);
    assert!((flat.motion.crop_left_keyframes[1].value - 15.0).abs() < 1e-4);

    // 5. Sticky has_keyframes clears when all explicit keyframes collapse after trim.
    let mut trimmed_only = crate::MotionTransform {
        has_keyframes: true,
        rotation_keyframes: vec![
            crate::ScalarKeyframe {
                time_sec: 0.0,
                value: 0.0,
                interpolation: Default::default(),
            },
            crate::ScalarKeyframe {
                time_sec: 0.5,
                value: 15.0,
                interpolation: Default::default(),
            },
        ],
        ..Default::default()
    };
    remap_motion_keyframes(&mut trimmed_only, 1.0, 2.0, 1.0, false);
    assert!(trimmed_only.rotation_keyframes.is_empty());
    assert!(!trimmed_only.has_keyframes);
    assert!((trimmed_only.rotation - 15.0).abs() < 1e-4);
}

#[test]
fn flatten_collapses_single_audio_keyframes_and_preserves_uniform_scale_on_nonuniform_y() {
    let fps = Rational::FPS_25;
    let mut inner_video = make_media_clip("v-inner", "InnerV", "/a.mov", 0, 100, 0, 100);
    inner_video.motion.scale = 100.0;
    inner_video.motion.scale_y = Some(50.0);

    let mut inner_audio = make_media_clip("a-inner", "InnerA", "/a.wav", 50, 100, 0, 50);
    inner_audio.volume_db = 0.0;
    inner_audio.pan = 0.0;

    let comp_seq = Sequence {
        id: "comp-audio-y".into(),
        name: "Comp".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![inner_video])],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![inner_audio])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut outer_video = make_media_clip("v-outer", "OuterV", "", 0, 100, 0, 100);
    outer_video.source_kind = ClipSourceKind::CompoundClip;
    outer_video.media_id = "comp-audio-y".into();
    outer_video.motion.scale = 100.0;
    outer_video.motion.scale_y = None;
    outer_video.motion.scale_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 100.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 4.0,
            value: 200.0,
            interpolation: Default::default(),
        },
    ];

    let mut outer_audio = make_media_clip("a-outer", "OuterA", "", 0, 100, 0, 100);
    outer_audio.source_kind = ClipSourceKind::CompoundClip;
    outer_audio.media_id = "comp-audio-y".into();
    outer_audio.volume_db = 0.0;
    outer_audio.volume_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 1.0,
            value: -12.0,
            interpolation: Default::default(),
        },
    ];
    outer_audio.pan = 0.0;
    outer_audio.pan_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 1.0,
            value: -50.0,
            interpolation: Default::default(),
        },
    ];

    let main_seq = Sequence {
        id: "main-audio-y".into(),
        name: "Main".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer_video])],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![outer_audio])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    let mut proj = Project {
        sequences: vec![comp_seq, main_seq],
        ..Default::default()
    };
    flatten_nested_and_multicam_clips(&mut proj);
    let main = proj
        .sequences
        .iter()
        .find(|s| s.id == "main-audio-y")
        .unwrap();
    let flat_v = &main.video_tracks[0].clips[0];
    assert_eq!(flat_v.motion.scale_keyframes.len(), 2);
    assert_eq!(flat_v.motion.scale_y_keyframes.len(), 2);
    assert!((flat_v.motion.scale_y_keyframes[0].value - 50.0).abs() < 1e-4);
    assert!((flat_v.motion.scale_y_keyframes[1].value - 100.0).abs() < 1e-4);

    let flat_a = &main.audio_tracks[0].clips[0];
    assert!(flat_a.volume_keyframes.is_empty());
    assert!((flat_a.volume_db - (-12.0)).abs() < 1e-4);
    assert!(flat_a.pan_keyframes.is_empty());
    assert!((flat_a.pan - (-50.0)).abs() < 1e-4);
}

#[test]
fn flatten_handles_negative_src_in_nan_speed_and_unsorted_freeze_keyframes() {
    let fps = Rational::FPS_25;
    let mut inner = make_media_clip("inner", "Inner", "/inner.mov", 0, 100, 0, 100);
    inner.speed_percent = f64::NAN;
    inner.opacity_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 2.0,
            value: 80.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: 20.0,
            interpolation: Default::default(),
        },
    ];
    inner.volume_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 2.0,
            value: 0.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: -12.0,
            interpolation: Default::default(),
        },
    ];
    inner.pan_keyframes = vec![
        crate::ScalarKeyframe {
            time_sec: 2.0,
            value: 50.0,
            interpolation: Default::default(),
        },
        crate::ScalarKeyframe {
            time_sec: 0.0,
            value: -50.0,
            interpolation: Default::default(),
        },
    ];

    let comp_seq = Sequence {
        id: "comp-edge".into(),
        name: "Comp Edge".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![inner.clone()])],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![inner])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    // 1) Negative outer.source_in_frame with huge source_out_frame + NaN inner speed
    let mut outer_nan = make_media_clip("o-nan", "OuterNaN", "", 0, 50, -10, i64::MAX);
    outer_nan.source_kind = ClipSourceKind::CompoundClip;
    outer_nan.media_id = "comp-edge".into();

    // 2) Frozen outer at t=1.0s (frame 25) evaluating unsorted inner keyframes -> midpoint!
    let mut outer_freeze = make_media_clip("o-frz", "OuterFreeze", "", 50, 100, 25, 26);
    outer_freeze.source_kind = ClipSourceKind::CompoundClip;
    outer_freeze.media_id = "comp-edge".into();
    outer_freeze.speed_percent = 0.0;

    let main_seq = Sequence {
        id: "main-edge".into(),
        name: "Main Edge".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(
            1,
            "V1",
            TrackKind::Video,
            vec![outer_nan, outer_freeze.clone()],
        )],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![outer_freeze])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut proj = Project {
        sequences: vec![comp_seq, main_seq],
        ..Default::default()
    };
    flatten_nested_and_multicam_clips(&mut proj);
    let main = proj
        .sequences
        .iter()
        .find(|s| s.id == "main-edge")
        .unwrap();
    let flat_nan = &main.video_tracks[0].clips[0];
    assert!(flat_nan.speed_percent.is_finite());
    assert!((flat_nan.speed_percent - 100.0).abs() < 1e-4);

    let flat_freeze_v = &main.video_tracks[0].clips[1];
    assert!((flat_freeze_v.opacity - 50.0).abs() < 1e-4);
    let flat_freeze_a = &main.audio_tracks[0].clips[0];
    assert!((flat_freeze_a.volume_db - (-6.0)).abs() < 1e-4);
    assert!(flat_freeze_a.pan.abs() < 1e-4);
}

#[test]
fn flatten_clears_inner_subframe_ticks_and_preserves_interpolation() {
    let fps = Rational::FPS_25;
    let mut inner_a = make_media_clip("ia", "InnerAudio", "/media/a.wav", 0, 50, 0, 50);
    inner_a.media_kind = MediaKind::Audio;
    inner_a.start_ticks = Some(fps.frames_to_adobe_ticks(0) + 123_456);
    inner_a.end_ticks = Some(fps.frames_to_adobe_ticks(50) - 123_456);

    let mut inner_v = make_media_clip("iv", "InnerVideo", "/media/v.mov", 0, 50, 0, 50);
    inner_v.motion.scale_keyframes = vec![
        crate::ScalarKeyframe::with_interpolation(0.0, 100.0, crate::KeyframeInterpolation::Hold),
        crate::ScalarKeyframe::with_interpolation(1.0, 150.0, crate::KeyframeInterpolation::Bezier),
        crate::ScalarKeyframe::with_interpolation(2.0, 200.0, crate::KeyframeInterpolation::Linear),
    ];

    let comp_seq = Sequence {
        id: "comp-sub".into(),
        name: "Comp Sub".into(),
        kind: SequenceKind::CompoundClip,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 50,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![inner_v])],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![inner_a])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut outer_a = make_media_clip("oa", "OuterAudio", "", 100, 150, 0, 50);
    outer_a.source_kind = ClipSourceKind::CompoundClip;
    outer_a.media_id = "comp-sub".into();
    outer_a.media_kind = MediaKind::Audio;

    // Trim inner_v from frame 10..50 (0.4s..2.0s) so 0.4s falls inside the Hold segment [0.0..1.0],
    // and outer has Bezier opacity keyframes that should keep their Bezier interpolation.
    let mut outer_v = make_media_clip("ov", "OuterVideo", "", 100, 140, 10, 50);
    outer_v.source_kind = ClipSourceKind::CompoundClip;
    outer_v.media_id = "comp-sub".into();
    outer_v.opacity_keyframes = vec![
        crate::ScalarKeyframe::with_interpolation(0.0, 50.0, crate::KeyframeInterpolation::Bezier),
        crate::ScalarKeyframe::with_interpolation(1.6, 100.0, crate::KeyframeInterpolation::Linear),
    ];

    let main_seq = Sequence {
        id: "main-sub".into(),
        name: "Main Sub".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: fps,
        duration_frames: 150,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![make_track(1, "V1", TrackKind::Video, vec![outer_v])],
        audio_tracks: vec![make_track(1, "A1", TrackKind::Audio, vec![outer_a])],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };

    let mut proj = Project {
        sequences: vec![comp_seq, main_seq],
        ..Default::default()
    };
    flatten_nested_and_multicam_clips(&mut proj);

    let main = proj.sequences.iter().find(|s| s.id == "main-sub").unwrap();
    let flat_a = &main.audio_tracks[0].clips[0];
    assert_eq!(flat_a.start_frame, 100);
    assert_eq!(flat_a.end_frame, 150);
    assert_eq!(flat_a.start_ticks, None);
    assert_eq!(flat_a.end_ticks, None);

    let flat_v = &main.video_tracks[0].clips[0];
    assert_eq!(
        flat_v.motion.scale_keyframes[0].interpolation,
        crate::KeyframeInterpolation::Hold
    );
    assert_eq!(
        flat_v.motion.scale_keyframes[1].interpolation,
        crate::KeyframeInterpolation::Bezier
    );
    assert_eq!(
        flat_v.opacity_keyframes[0].interpolation,
        crate::KeyframeInterpolation::Bezier
    );
}
