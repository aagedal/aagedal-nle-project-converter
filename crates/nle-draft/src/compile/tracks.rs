use crate::error::Diagnostic;
use crate::spec::{AudioClipSpec, VideoClipSpec};
use crate::time::ResolvedSpan;
use crate::transcript::{CutTranscriptSpan, Transcript};
use nle_core::{
    Clip, ClipSourceKind, Marker, MarkerScope, MediaKind, Rational, SequenceKind, Track, TrackKind,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use super::assets::load_cached_transcript;
use super::multicam::validate_multicam_angle;
use super::source::{
    ResolvedSource, make_source_clip, make_title_clip, resolve_clip_source, resolve_source_and_end,
    resolve_synthetic_end,
};
use super::styling::{
    apply_audio_styling, apply_video_styling, attach_transition_if_present, ensure_track,
    parse_speed, register_anchor, resolve_marker,
};
use super::{AssetRecord, CompileOptions, CompiledContainer};

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_video_track_clip(
    vc: &VideoClipSpec,
    track_idx: usize,
    c_path: &str,
    seq_id: &str,
    seq_fps: Rational,
    start_tc_frame: i64,
    default_still_frames: i64,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    options: CompileOptions,
    track_cursor: &mut i64,
    clip_uid: &mut usize,
    video_tracks_map: &mut BTreeMap<usize, Track>,
    audio_tracks_map: &mut BTreeMap<usize, Track>,
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    used_assets: &mut BTreeSet<usize>,
    transcript_spans: &mut Vec<CutTranscriptSpan>,
    transcript_cache: &mut HashMap<PathBuf, Transcript>,
    diags: &mut Vec<Diagnostic>,
) {
    let start_frame = match &vc.at {
        Some(a) => match a.resolve(seq_fps, start_tc_frame, anchors) {
            Ok(f) => f.max(0),
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.at")), e));
                return;
            }
        },
        None => *track_cursor,
    };

    // Synthetic clips: Title or Adjustment Layer
    if let Some(title) = &vc.title {
        let end_frame = resolve_synthetic_end(
            start_frame,
            vc.end.as_ref(),
            vc.duration.as_ref(),
            default_still_frames,
            seq_fps,
            start_tc_frame,
            anchors,
            c_path,
            diags,
        );
        if end_frame <= start_frame {
            return;
        }
        let mut clip = make_title_clip(
            format!("{seq_id}-v{track_idx}-{}", *clip_uid),
            vc.name.clone(),
            title,
            start_frame,
            end_frame,
            seq_fps,
        );
        clip.enabled = vc.enabled;
        apply_video_styling(
            &mut clip,
            vc.transform.as_ref(),
            vc.opacity,
            vc.blend_mode.as_deref(),
            vc.fade_in.as_ref(),
            vc.fade_out.as_ref(),
            vc.color.as_deref(),
            vc.note.as_deref(),
            seq_fps,
            c_path,
            diags,
        );
        if let Some(id) = &vc.id {
            register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
        }
        for (m_pos, m) in vc.markers.iter().enumerate() {
            if let Some(mk) = resolve_marker(
                m,
                MarkerScope::Clip,
                seq_fps,
                0,
                Some(start_frame),
                anchors,
                &format!("{c_path}.markers[{m_pos}]"),
                diags,
            ) {
                clip.markers.push(mk);
            }
        }
        video_tracks_map.get_mut(&track_idx).unwrap().clips.push(clip);
        attach_transition_if_present(
            video_tracks_map.get_mut(&track_idx).unwrap(),
            vc.transition_in.as_ref(),
            start_frame,
            seq_fps,
            &format!("{c_path}.transition_in"),
            diags,
        );
        *clip_uid += 1;
        *track_cursor = end_frame;
        return;
    }

    if vc.adjustment {
        let end_frame = resolve_synthetic_end(
            start_frame,
            vc.end.as_ref(),
            vc.duration.as_ref(),
            default_still_frames,
            seq_fps,
            start_tc_frame,
            anchors,
            c_path,
            diags,
        );
        if end_frame <= start_frame {
            return;
        }
        let mut clip = Clip {
            id: format!("{seq_id}-v{track_idx}-{}", *clip_uid),
            name: vc
                .name
                .clone()
                .unwrap_or_else(|| "Adjustment Layer".to_string()),
            media_kind: MediaKind::Video,
            source_kind: ClipSourceKind::AdjustmentLayer,
            start_frame,
            end_frame,
            source_in_frame: 0,
            source_out_frame: end_frame - start_frame,
            source_fps: seq_fps,
            enabled: vc.enabled,
            ..Default::default()
        };
        apply_video_styling(
            &mut clip,
            vc.transform.as_ref(),
            vc.opacity,
            vc.blend_mode.as_deref(),
            vc.fade_in.as_ref(),
            vc.fade_out.as_ref(),
            vc.color.as_deref(),
            vc.note.as_deref(),
            seq_fps,
            c_path,
            diags,
        );
        if let Some(id) = &vc.id {
            register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
        }
        for (m_pos, m) in vc.markers.iter().enumerate() {
            if let Some(mk) = resolve_marker(
                m,
                MarkerScope::Clip,
                seq_fps,
                0,
                Some(start_frame),
                anchors,
                &format!("{c_path}.markers[{m_pos}]"),
                diags,
            ) {
                clip.markers.push(mk);
            }
        }
        video_tracks_map.get_mut(&track_idx).unwrap().clips.push(clip);
        attach_transition_if_present(
            video_tracks_map.get_mut(&track_idx).unwrap(),
            vc.transition_in.as_ref(),
            start_frame,
            seq_fps,
            &format!("{c_path}.transition_in"),
            diags,
        );
        *clip_uid += 1;
        *track_cursor = end_frame;
        return;
    }

    let source = match resolve_clip_source(
        vc.media.as_deref(),
        vc.multicam.as_deref(),
        vc.compound.as_deref(),
        c_path,
        records,
        rel_to_idx,
        containers,
        used_assets,
        diags,
    ) {
        Some(s) => s,
        None => return,
    };

    let speed_raw = vc.speed.unwrap_or(1.0);
    let (speed_percent, reversed, speed_abs) = parse_speed(speed_raw, c_path, diags);
    let is_still = matches!(source, ResolvedSource::Media(idx) if records[idx].asset.media_kind == MediaKind::Image);
    let (src_fps, src_tc_frame, src_dur_frames) = source.timing_info(records, containers);

    let (src_in, src_out, end_frame) = resolve_source_and_end(
        start_frame,
        vc.source_in.as_ref(),
        vc.source_out.as_ref(),
        vc.duration.as_ref(),
        vc.end.as_ref(),
        is_still,
        default_still_frames,
        speed_percent,
        speed_abs,
        src_fps,
        src_tc_frame,
        src_dur_frames,
        seq_fps,
        start_tc_frame,
        anchors,
        source.label(records, containers),
        c_path,
        options.clamp,
        diags,
    );
    if end_frame <= start_frame {
        return;
    }

    if let Some(id) = &vc.id {
        register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
    }

    // Also collect transcript span for V1 clips when sequence uses explicit video_tracks without spine
    if track_idx == 1
        && let Some(tr_path) = source.transcript_path(records, containers)
        && speed_abs > 0.0
        && !reversed
        && let Some(tr) = load_cached_transcript(tr_path, transcript_cache, c_path, diags)
    {
        let tr_offset = source.transcript_offset_sec(containers);
        let tr_in = src_in as f64 / src_fps.as_f64() - tr_offset;
        let tr_out = src_out as f64 / src_fps.as_f64() - tr_offset;
        if tr_out > 0.0 && tr_out > tr_in {
            transcript_spans.push(CutTranscriptSpan {
                timeline_start_frame: start_frame,
                timeline_end_frame: end_frame,
                source_in_sec: tr_in,
                source_out_sec: tr_out,
                speed_factor: speed_abs,
                transcript: tr,
            });
        }
    }

    let (active_angle, audio_active_angle) = if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
    {
        let container = &containers[cid];
        let ang = vc
            .angle
            .clone()
            .or_else(|| container.video_angles.first().cloned());
        if let Some(ref a) = ang {
            validate_multicam_angle(container, a, true, &format!("{c_path}.angle"), diags);
        }
        let audio_ang = match container.default_audio_angle.as_deref() {
            Some(s) if s.eq_ignore_ascii_case("follow_video") => ang
                .clone()
                .filter(|v| container.audio_angles.iter().any(|a| a.eq_ignore_ascii_case(v)))
                .or_else(|| container.audio_angles.first().cloned()),
            Some(s) => Some(s.to_string()),
            None => ang
                .clone()
                .filter(|v| container.audio_angles.iter().any(|a| a.eq_ignore_ascii_case(v)))
                .or_else(|| container.audio_angles.first().cloned()),
        };
        (ang, audio_ang)
    } else {
        (None, None)
    };

    let spawn_audio = vc.audio && source.has_audio(records, containers);
    let link_id = vc.link_group.clone().or_else(|| {
        if spawn_audio {
            Some(format!("{seq_id}-v{track_idx}-link-{}", *clip_uid))
        } else {
            None
        }
    });

    let mut vclip = make_source_clip(
        format!("{seq_id}-v{track_idx}-{}", *clip_uid),
        &source,
        records,
        containers,
        start_frame,
        end_frame,
        src_in,
        src_out,
        false,
    );
    vclip.active_angle = active_angle.clone();
    vclip.link_group_id = link_id.clone();
    vclip.speed_percent = speed_percent;
    vclip.reversed = reversed;
    vclip.enabled = vc.enabled;
    if let Some(n) = &vc.name {
        vclip.name = n.clone();
    }
    apply_video_styling(
        &mut vclip,
        vc.transform.as_ref(),
        vc.opacity,
        vc.blend_mode.as_deref(),
        vc.fade_in.as_ref(),
        vc.fade_out.as_ref(),
        vc.color.as_deref(),
        vc.note.as_deref(),
        seq_fps,
        c_path,
        diags,
    );
    for (m_pos, m) in vc.markers.iter().enumerate() {
        if let Some(mk) = resolve_marker(
            m,
            MarkerScope::Clip,
            seq_fps,
            0,
            Some(start_frame),
            anchors,
            &format!("{c_path}.markers[{m_pos}]"),
            diags,
        ) {
            vclip.markers.push(mk);
        }
    }
    video_tracks_map.get_mut(&track_idx).unwrap().clips.push(vclip);

    if spawn_audio {
        let a_tidx = vc.audio_track.unwrap_or(track_idx).max(1);
        let a_name = format!("A{a_tidx}");
        ensure_track(audio_tracks_map, a_tidx, TrackKind::Audio, &a_name, 2);
        let mut aclip = make_source_clip(
            format!("{seq_id}-a{a_tidx}-{}", *clip_uid),
            &source,
            records,
            containers,
            start_frame,
            end_frame,
            src_in,
            src_out,
            true,
        );
        aclip.active_angle = audio_active_angle;
        aclip.link_group_id = link_id;
        aclip.speed_percent = speed_percent;
        aclip.reversed = reversed;
        aclip.enabled = vc.enabled;
        audio_tracks_map.get_mut(&a_tidx).unwrap().clips.push(aclip);
    }

    attach_transition_if_present(
        video_tracks_map.get_mut(&track_idx).unwrap(),
        vc.transition_in.as_ref(),
        start_frame,
        seq_fps,
        &format!("{c_path}.transition_in"),
        diags,
    );

    *clip_uid += 1;
    *track_cursor = end_frame;
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_audio_track_clip(
    ac: &AudioClipSpec,
    track_idx: usize,
    c_path: &str,
    seq_id: &str,
    seq_fps: Rational,
    start_tc_frame: i64,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    options: CompileOptions,
    track_cursor: &mut i64,
    clip_uid: &mut usize,
    audio_tracks_map: &mut BTreeMap<usize, Track>,
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    used_assets: &mut BTreeSet<usize>,
    diags: &mut Vec<Diagnostic>,
) -> Option<usize> {
    let start_frame = match &ac.at {
        Some(a) => match a.resolve(seq_fps, start_tc_frame, anchors) {
            Ok(f) => f.max(0),
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.at")), e));
                return None;
            }
        },
        None => *track_cursor,
    };

    let source = resolve_clip_source(
        ac.media.as_deref(),
        ac.multicam.as_deref(),
        ac.compound.as_deref(),
        c_path,
        records,
        rel_to_idx,
        containers,
        used_assets,
        diags,
    )?;

    let speed_raw = ac.speed.unwrap_or(1.0);
    let (speed_percent, reversed, speed_abs) = parse_speed(speed_raw, c_path, diags);
    let (src_fps, src_tc_frame, src_dur_frames) = source.timing_info(records, containers);

    let (src_in, src_out, end_frame) = resolve_source_and_end(
        start_frame,
        ac.source_in.as_ref(),
        ac.source_out.as_ref(),
        ac.duration.as_ref(),
        ac.end.as_ref(),
        false,
        125,
        speed_percent,
        speed_abs,
        src_fps,
        src_tc_frame,
        src_dur_frames,
        seq_fps,
        start_tc_frame,
        anchors,
        source.label(records, containers),
        c_path,
        options.clamp,
        diags,
    );
    if end_frame <= start_frame {
        return None;
    }

    if let Some(id) = &ac.id {
        register_anchor(anchors, id, start_frame, end_frame, c_path, diags);
    }

    let active_angle = if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
    {
        let container = &containers[cid];
        let inherited_default = container
            .default_audio_angle
            .as_deref()
            .filter(|a| !a.eq_ignore_ascii_case("follow_video"))
            .map(str::to_string);
        let ang = match ac.audio_angle.as_deref() {
            Some(a) if a.eq_ignore_ascii_case("follow_video") => {
                container.audio_angles.first().cloned()
            }
            Some(a) => Some(a.to_string()),
            None => inherited_default.or_else(|| container.audio_angles.first().cloned()),
        };
        if let Some(ref a) = ang {
            validate_multicam_angle(container, a, false, &format!("{c_path}.audio_angle"), diags);
        }
        ang
    } else {
        None
    };

    let mut aclip = make_source_clip(
        format!("{seq_id}-a{track_idx}-{}", *clip_uid),
        &source,
        records,
        containers,
        start_frame,
        end_frame,
        src_in,
        src_out,
        true,
    );
    aclip.active_angle = active_angle;
    aclip.audio_channel = ac.audio_channel.unwrap_or(0);
    aclip.link_group_id = ac.link_group.clone();
    aclip.speed_percent = speed_percent;
    aclip.reversed = reversed;
    aclip.enabled = ac.enabled;
    if let Some(n) = &ac.name {
        aclip.name = n.clone();
    }
    apply_audio_styling(
        &mut aclip,
        ac.volume_db,
        ac.pan,
        ac.pitch_semitones,
        ac.fade_in.as_ref(),
        ac.fade_out.as_ref(),
        ac.color.as_deref(),
        seq_fps,
        c_path,
        diags,
    );
    if let Some(note) = &ac.note {
        aclip.markers.push(Marker {
            frame: 0,
            duration_frames: 0,
            name: note.clone(),
            comment: String::new(),
            color: ac.color.clone().unwrap_or_else(|| "blue".into()),
            scope: MarkerScope::Clip,
            ..Default::default()
        });
    }
    for (m_pos, m) in ac.markers.iter().enumerate() {
        if let Some(mk) = resolve_marker(
            m,
            MarkerScope::Clip,
            seq_fps,
            0,
            Some(start_frame),
            anchors,
            &format!("{c_path}.markers[{m_pos}]"),
            diags,
        ) {
            aclip.markers.push(mk);
        }
    }

    let tr = audio_tracks_map.get_mut(&track_idx).unwrap();
    let idx = tr.clips.len();
    tr.clips.push(aclip);
    attach_transition_if_present(
        tr,
        ac.transition_in.as_ref(),
        start_frame,
        seq_fps,
        &format!("{c_path}.transition_in"),
        diags,
    );

    *clip_uid += 1;
    *track_cursor = end_frame;
    Some(idx)
}
