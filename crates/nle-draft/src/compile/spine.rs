use crate::error::Diagnostic;
use crate::spec::SpineClipSpec;
use crate::time::ResolvedSpan;
use crate::transcript::{CutTranscriptSpan, Transcript};
use nle_core::{Marker, MarkerScope, MediaKind, Rational, SequenceKind, Track, convert_frames};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use super::assets::load_cached_transcript;
use super::audio::apply_jl_cut_offsets;
use super::multicam::validate_multicam_angle;
use super::source::{ResolvedSource, make_source_clip, resolve_clip_source, validate_source_range};
use super::styling::{
    apply_audio_styling, apply_video_styling, attach_transition_if_present, parse_speed,
    register_anchor, resolve_marker,
};
use super::{AssetRecord, CompileOptions, CompiledContainer};

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_spine_clip(
    sc: &SpineClipSpec,
    item_path: &str,
    seq_id: &str,
    seq_fps: Rational,
    default_still_frames: i64,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    options: CompileOptions,
    cursor_frame: &mut i64,
    clip_uid: &mut usize,
    video_tracks_map: &mut BTreeMap<usize, Track>,
    audio_tracks_map: &mut BTreeMap<usize, Track>,
    l_cut_audio_clip_ids: &mut BTreeSet<String>,
    anchors: &mut BTreeMap<String, ResolvedSpan>,
    used_assets: &mut BTreeSet<usize>,
    transcript_spans: &mut Vec<CutTranscriptSpan>,
    transcript_cache: &mut HashMap<PathBuf, Transcript>,
    diags: &mut Vec<Diagnostic>,
) {
    let source = match resolve_clip_source(
        sc.media.as_deref(),
        sc.multicam.as_deref(),
        sc.compound.as_deref(),
        item_path,
        records,
        rel_to_idx,
        containers,
        used_assets,
        diags,
    ) {
        Some(s) => s,
        None => return,
    };

    let speed_raw = sc.speed.unwrap_or(1.0);
    let (speed_percent, reversed, speed_abs) = parse_speed(speed_raw, item_path, diags);
    let is_still = matches!(source, ResolvedSource::Media(idx) if records[idx].asset.media_kind == MediaKind::Image);

    let (src_fps, src_tc_frame, src_dur_frames) = source.timing_info(records, containers);
    let src_in = match &sc.source_in {
        Some(tv) => match tv.to_source_frames(src_fps, src_tc_frame) {
            Ok(f) => f,
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{item_path}.in")), e));
                return;
            }
        },
        None => 0,
    };

    let (src_in, src_out, timeline_dur) = if is_still {
        let dur_f = match &sc.duration {
            Some(tv) => match tv.to_relative_frames(seq_fps) {
                Ok(d) if d > 0 => d,
                Ok(_) => {
                    diags.push(Diagnostic::error(
                        "INVALID_CLIP_DURATION",
                        Some(format!("{item_path}.duration")),
                        "Clip duration must be > 0",
                    ));
                    return;
                }
                Err(e) => {
                    diags.push(Diagnostic::error(
                        "INVALID_TIME",
                        Some(format!("{item_path}.duration")),
                        e,
                    ));
                    return;
                }
            },
            None => default_still_frames.max(1),
        };
        (0, dur_f, dur_f)
    } else {
        let (raw_out, explicit_tl_dur) = if let Some(tv) = &sc.source_out {
            match tv.to_source_frames(src_fps, src_tc_frame) {
                Ok(f) => (f, None),
                Err(e) => {
                    diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{item_path}.out")), e));
                    return;
                }
            }
        } else if let Some(dur_tv) = &sc.duration {
            match dur_tv.to_relative_frames(seq_fps) {
                Ok(d) if d > 0 => {
                    if speed_percent.abs() < 1e-6 {
                        (src_in.saturating_add(1), Some(d))
                    } else {
                        let src_span = (convert_frames(d, seq_fps, src_fps) as f64 * speed_abs)
                            .round()
                            .clamp(1.0, (i64::MAX / 2) as f64) as i64;
                        (src_in.saturating_add(src_span), Some(d))
                    }
                }
                Ok(_) => {
                    diags.push(Diagnostic::error(
                        "INVALID_CLIP_DURATION",
                        Some(format!("{item_path}.duration")),
                        "Clip duration must be > 0",
                    ));
                    return;
                }
                Err(e) => {
                    diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{item_path}.duration")), e));
                    return;
                }
            }
        } else {
            (src_dur_frames, None)
        };

        let (ci, co) = validate_source_range(
            src_in,
            raw_out,
            src_dur_frames,
            false,
            source.label(records, containers),
            item_path,
            options.clamp,
            diags,
        );
        if co <= ci {
            return;
        }
        let tl_dur = if speed_percent.abs() < 1e-6 {
            // Freeze frame: use explicit duration or default still duration
            explicit_tl_dur.unwrap_or(default_still_frames).max(1)
        } else if let Some(ed) = explicit_tl_dur
            && ci == src_in
            && co == raw_out
        {
            ed.max(1)
        } else {
            let src_span_seq = convert_frames(co.saturating_sub(ci), src_fps, seq_fps) as f64;
            (src_span_seq / speed_abs)
                .round()
                .clamp(1.0, (i64::MAX / 2) as f64) as i64
        };
        (ci, co, tl_dur)
    };

    let start_frame = *cursor_frame;
    let end_frame = start_frame.saturating_add(timeline_dur);

    if let Some(id) = &sc.id {
        register_anchor(anchors, id, start_frame, end_frame, item_path, diags);
    }

    let include_video = sc.video.unwrap_or(source.has_video(records, containers));
    let include_audio = sc.audio.unwrap_or(source.has_audio(records, containers));

    // Attach transcript span if available
    if let Some(tr_path) = source.transcript_path(records, containers)
        && speed_abs > 0.0
        && !reversed
        && let Some(tr) = load_cached_transcript(tr_path, transcript_cache, item_path, diags)
    {
        let tr_offset = source.transcript_offset_sec(containers);
        // Keep `tr_in` signed so if the transcribed angle starts after `src_in`,
        // `remap_transcripts_to_cues` preserves the lead-in offset `(w.start_sec - tr_in)`.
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

    // Handle multicam `cuts` shorthand: desugar into contiguous V1 angle cuts
    if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
        && !sc.cuts.is_empty()
    {
        let container = &containers[cid];
        let initial_angle = sc
            .angle
            .clone()
            .or_else(|| container.video_angles.first().cloned());
        if let Some(ref ang) = initial_angle {
            validate_multicam_angle(container, ang, true, &format!("{item_path}.angle"), diags);
        }

        // Resolve and sort cut source points inside (src_in, src_out)
        struct CutPt {
            src_frame: i64,
            angle: String,
            audio_angle: Option<String>,
            id: Option<String>,
            note: Option<String>,
            color: Option<String>,
        }
        let mut pts: Vec<CutPt> = Vec::new();
        for (k, cut) in sc.cuts.iter().enumerate() {
            let cut_path = format!("{item_path}.cuts[{k}]");
            validate_multicam_angle(container, &cut.angle, true, &format!("{cut_path}.angle"), diags);
            if let Some(ref aa) = cut.audio_angle
                && !aa.eq_ignore_ascii_case("follow_video")
            {
                validate_multicam_angle(
                    container,
                    aa,
                    false,
                    &format!("{cut_path}.audio_angle"),
                    diags,
                );
            }
            match cut.at.to_source_frames(src_fps, 0) {
                Ok(f) if f > src_in && f < src_out => {
                    pts.push(CutPt {
                        src_frame: f,
                        angle: cut.angle.clone(),
                        audio_angle: cut.audio_angle.clone(),
                        id: cut.id.clone(),
                        note: cut.note.clone(),
                        color: cut.color.clone(),
                    });
                }
                Ok(f) => diags.push(Diagnostic::warning(
                    "MULTICAM_CUT_OUT_OF_RANGE",
                    Some(format!("{cut_path}.at")),
                    format!(
                        "Multicam cut point at frame {f} is outside clip source range [{src_in}, {src_out}]; skipping."
                    ),
                )),
                Err(e) => diags.push(Diagnostic::error(
                    "INVALID_TIME",
                    Some(format!("{cut_path}.at")),
                    e,
                )),
            }
        }
        pts.sort_by_key(|p| p.src_frame);

        let default_audio_pref = sc
            .audio_angle
            .as_deref()
            .or(container.default_audio_angle.as_deref());
        if let Some(aa) = default_audio_pref
            && !aa.eq_ignore_ascii_case("follow_video")
        {
            validate_multicam_angle(container, aa, false, &format!("{item_path}.audio_angle"), diags);
        }
        let audio_follows_video = default_audio_pref
            .is_some_and(|a| a.eq_ignore_ascii_case("follow_video"))
            || pts.iter().any(|p| p.audio_angle.is_some());

        let fixed_audio_angle: Option<String> = if !audio_follows_video {
            let chosen = default_audio_pref
                .map(str::to_string)
                .or_else(|| container.audio_angles.first().cloned());
            if default_audio_pref.is_none()
                && let Some(ref aa) = chosen
            {
                validate_multicam_angle(
                    container,
                    aa,
                    false,
                    &format!("{item_path}.audio_angle"),
                    diags,
                );
            }
            chosen
        } else {
            None
        };

        // Build contiguous sub-segments
        struct CutSeg {
            s_in: i64,
            s_out: i64,
            v_ang: Option<String>,
            a_ang: Option<String>,
            seg_id: Option<String>,
            seg_note: Option<String>,
            seg_color: Option<String>,
        }
        let mut segs: Vec<CutSeg> = Vec::new();
        let mut cur_s = src_in;
        let mut cur_v_angle = initial_angle;
        let mut cur_a_angle = default_audio_pref
            .filter(|a| !a.eq_ignore_ascii_case("follow_video"))
            .map(str::to_string);
        let mut cur_id: Option<String> = None;
        let mut cur_note = sc.note.clone();
        let mut cur_color = sc.color.clone();

        for pt in pts {
            if pt.src_frame > cur_s {
                segs.push(CutSeg {
                    s_in: cur_s,
                    s_out: pt.src_frame,
                    v_ang: cur_v_angle.clone(),
                    a_ang: cur_a_angle.clone(),
                    seg_id: cur_id.take(),
                    seg_note: cur_note.take(),
                    seg_color: cur_color.clone(),
                });
            } else {
                diags.push(Diagnostic::warning(
                    "DUPLICATE_MULTICAM_CUT",
                    Some(format!("{item_path}.cuts")),
                    format!(
                        "Duplicate multicam cut at source frame {}; later cut overrides angle to '{}'.",
                        pt.src_frame, pt.angle
                    ),
                ));
            }
            cur_s = pt.src_frame;
            cur_v_angle = Some(pt.angle);
            if pt.audio_angle.is_some() {
                cur_a_angle = pt.audio_angle;
            }
            cur_id = pt.id;
            cur_note = pt.note;
            if pt.color.is_some() {
                cur_color = pt.color;
            }
        }
        if src_out > cur_s {
            segs.push(CutSeg {
                s_in: cur_s,
                s_out: src_out,
                v_ang: cur_v_angle,
                a_ang: cur_a_angle,
                seg_id: cur_id,
                seg_note: cur_note,
                seg_color: cur_color,
            });
        }

        let mut seg_tl_cursor = start_frame;
        let mut audio_transition_frame = start_frame;
        let first_v_seg_idx = video_tracks_map.get(&1).map_or(0, |t| t.clips.len());
        let first_a_seg_idx = audio_tracks_map.get(&1).map_or(0, |t| t.clips.len());
        let shared_link = if include_video && include_audio && !audio_follows_video {
            Some(format!("{seq_id}-link-{}", *clip_uid))
        } else {
            None
        };

        let total_segs = segs.len();
        for (seg_idx, seg) in segs.iter().enumerate() {
            let CutSeg {
                s_in,
                s_out,
                v_ang,
                a_ang,
                seg_id,
                seg_note,
                seg_color,
            } = seg;
            let seg_end = if seg_idx + 1 == total_segs {
                end_frame.max(seg_tl_cursor + 1)
            } else {
                let remaining_segs = (total_segs - 1 - seg_idx) as i64;
                let max_end = (end_frame - remaining_segs).max(seg_tl_cursor + 1);
                let cum_seq =
                    convert_frames(s_out - src_in, src_fps, seq_fps) as f64 / speed_abs.max(0.01);
                let target_end = start_frame + cum_seq.round() as i64;
                target_end.max(seg_tl_cursor + 1).min(max_end)
            };

            if let Some(sid) = seg_id {
                register_anchor(anchors, sid, seg_tl_cursor, seg_end, item_path, diags);
            }

            let per_seg_link = if audio_follows_video && include_video && include_audio {
                Some(format!("{seq_id}-link-{}", *clip_uid))
            } else {
                shared_link.clone()
            };

            if include_video {
                let mut vclip = make_source_clip(
                    format!("{seq_id}-v-{}", *clip_uid),
                    &source,
                    records,
                    containers,
                    seg_tl_cursor,
                    seg_end,
                    *s_in,
                    *s_out,
                    false,
                );
                vclip.active_angle = v_ang.clone();
                vclip.link_group_id = per_seg_link.clone();
                vclip.speed_percent = speed_percent;
                vclip.reversed = reversed;
                vclip.enabled = sc.enabled;
                if let Some(n) = &sc.name {
                    vclip.name = n.clone();
                }
                apply_video_styling(
                    &mut vclip,
                    sc.transform.as_ref(),
                    sc.opacity,
                    sc.blend_mode.as_deref(),
                    sc.fade_in.as_ref().filter(|_| seg_idx == 0),
                    sc.fade_out.as_ref().filter(|_| seg_idx + 1 == segs.len()),
                    seg_color.as_deref(),
                    seg_note.as_deref(),
                    seq_fps,
                    item_path,
                    diags,
                );
                video_tracks_map.get_mut(&1).unwrap().clips.push(vclip);
            }

            if include_audio && audio_follows_video {
                let eff_a_ang = a_ang
                    .as_deref()
                    .filter(|a| !a.eq_ignore_ascii_case("follow_video"))
                    .map(str::to_string)
                    .or_else(|| v_ang.clone());
                let (a_start, a_end, a_src_in, a_src_out) = apply_jl_cut_offsets(
                    seg_tl_cursor,
                    seg_end,
                    *s_in,
                    *s_out,
                    src_dur_frames,
                    src_fps,
                    seq_fps,
                    speed_abs,
                    reversed,
                    sc.audio_in_offset.as_ref().filter(|_| seg_idx == 0),
                    sc.audio_out_offset
                        .as_ref()
                        .filter(|_| seg_idx + 1 == total_segs),
                    item_path,
                    options.clamp,
                    diags,
                );
                if seg_idx == 0 {
                    audio_transition_frame = a_start;
                }
                let mut aclip = make_source_clip(
                    format!("{seq_id}-a-{}", *clip_uid),
                    &source,
                    records,
                    containers,
                    a_start,
                    a_end,
                    a_src_in,
                    a_src_out,
                    true,
                );
                aclip.active_angle = eff_a_ang;
                aclip.link_group_id = per_seg_link;
                aclip.speed_percent = speed_percent;
                aclip.reversed = reversed;
                aclip.enabled = sc.enabled;
                if let Some(n) = &sc.name {
                    aclip.name = n.clone();
                }
                apply_audio_styling(
                    &mut aclip,
                    sc.volume_db,
                    sc.pan,
                    None,
                    sc.fade_in.as_ref().filter(|_| seg_idx == 0),
                    sc.fade_out.as_ref().filter(|_| seg_idx + 1 == segs.len()),
                    seg_color.as_deref(),
                    seq_fps,
                    item_path,
                    diags,
                );
                if seg_idx + 1 == total_segs && a_end > seg_end {
                    l_cut_audio_clip_ids.insert(aclip.id.clone());
                }
                audio_tracks_map.get_mut(&1).unwrap().clips.push(aclip);
            }

            *clip_uid += 1;
            seg_tl_cursor = seg_end;
        }

        let effective_end = seg_tl_cursor.max(end_frame);
        if effective_end != end_frame
            && let Some(id) = &sc.id
            && let Some(span) = anchors.get_mut(id)
        {
            span.end_frame = effective_end;
        }

        // Emit single continuous audio clip when audio is locked to a master angle
        if include_audio && !audio_follows_video {
            let (a_start, a_end, a_src_in, a_src_out) = apply_jl_cut_offsets(
                start_frame,
                effective_end,
                src_in,
                src_out,
                src_dur_frames,
                src_fps,
                seq_fps,
                speed_abs,
                reversed,
                sc.audio_in_offset.as_ref(),
                sc.audio_out_offset.as_ref(),
                item_path,
                options.clamp,
                diags,
            );
            audio_transition_frame = a_start;
            let mut aclip = make_source_clip(
                format!("{seq_id}-a-{}", *clip_uid),
                &source,
                records,
                containers,
                a_start,
                a_end,
                a_src_in,
                a_src_out,
                true,
            );
            aclip.active_angle = fixed_audio_angle;
            aclip.link_group_id = shared_link;
            aclip.speed_percent = speed_percent;
            aclip.reversed = reversed;
            aclip.enabled = sc.enabled;
            if let Some(n) = &sc.name {
                aclip.name = n.clone();
            }
            apply_audio_styling(
                &mut aclip,
                sc.volume_db,
                sc.pan,
                None,
                sc.fade_in.as_ref(),
                sc.fade_out.as_ref(),
                sc.color.as_deref(),
                seq_fps,
                item_path,
                diags,
            );
            if a_end > effective_end {
                l_cut_audio_clip_ids.insert(aclip.id.clone());
            }
            audio_tracks_map.get_mut(&1).unwrap().clips.push(aclip);
            *clip_uid += 1;
        }

        // Emit clip markers on the covering video segment (or audio segment if video is excluded)
        if !sc.markers.is_empty() {
            let mut resolved_markers = Vec::new();
            for (m_pos, m) in sc.markers.iter().enumerate() {
                if let Some(mk) = resolve_marker(
                    m,
                    MarkerScope::Clip,
                    seq_fps,
                    0,
                    Some(start_frame),
                    anchors,
                    &format!("{item_path}.markers[{m_pos}]"),
                    diags,
                ) {
                    resolved_markers.push(mk);
                }
            }
            if include_video {
                let v_clips = &mut video_tracks_map.get_mut(&1).unwrap().clips[first_v_seg_idx..];
                if !v_clips.is_empty() {
                    for mut mk in resolved_markers {
                        let abs_frame = start_frame + mk.frame;
                        let target_idx = v_clips
                            .iter()
                            .position(|c| abs_frame >= c.start_frame && abs_frame < c.end_frame)
                            .unwrap_or_else(|| {
                                if abs_frame < v_clips[0].start_frame {
                                    0
                                } else {
                                    v_clips.len() - 1
                                }
                            });
                        mk.frame = (abs_frame - v_clips[target_idx].start_frame).max(0);
                        v_clips[target_idx].markers.push(mk);
                    }
                }
            } else if include_audio {
                let a_clips = &mut audio_tracks_map.get_mut(&1).unwrap().clips[first_a_seg_idx..];
                if !a_clips.is_empty() {
                    for mut mk in resolved_markers {
                        let abs_frame = start_frame + mk.frame;
                        let target_idx = a_clips
                            .iter()
                            .position(|c| abs_frame >= c.start_frame && abs_frame < c.end_frame)
                            .unwrap_or_else(|| {
                                if abs_frame < a_clips[0].start_frame {
                                    0
                                } else {
                                    a_clips.len() - 1
                                }
                            });
                        mk.frame = (abs_frame - a_clips[target_idx].start_frame).max(0);
                        a_clips[target_idx].markers.push(mk);
                    }
                }
            }
        }

        attach_transition_if_present(
            video_tracks_map.get_mut(&1).unwrap(),
            sc.transition_in.as_ref(),
            start_frame,
            seq_fps,
            &format!("{item_path}.transition_in"),
            diags,
        );
        attach_transition_if_present(
            audio_tracks_map.get_mut(&1).unwrap(),
            sc.audio_transition_in.as_ref(),
            audio_transition_frame,
            seq_fps,
            &format!("{item_path}.audio_transition_in"),
            diags,
        );

        *cursor_frame = effective_end;
        return;
    }

    // Standard single spine clip (media, multicam without `cuts`, or compound)
    let (v_angle, a_angle) = if let ResolvedSource::Container(ref cid) = source
        && containers[cid].kind == SequenceKind::MulticamClip
    {
        let container = &containers[cid];
        let va = sc
            .angle
            .clone()
            .or_else(|| container.video_angles.first().cloned());
        if let Some(ref ang) = va {
            validate_multicam_angle(container, ang, true, &format!("{item_path}.angle"), diags);
        }
        let raw_aa = sc
            .audio_angle
            .as_deref()
            .or(container.default_audio_angle.as_deref());
        let aa = match raw_aa {
            Some(s) if s.eq_ignore_ascii_case("follow_video") => va.clone(),
            Some(s) => {
                validate_multicam_angle(container, s, false, &format!("{item_path}.audio_angle"), diags);
                Some(s.to_string())
            }
            None => va
                .clone()
                .filter(|v| container.audio_angles.iter().any(|a| a.eq_ignore_ascii_case(v)))
                .or_else(|| container.audio_angles.first().cloned()),
        };
        (va, aa)
    } else {
        (None, None)
    };

    let link_id = if include_video && include_audio {
        Some(format!("{seq_id}-link-{}", *clip_uid))
    } else {
        None
    };

    if include_video {
        let mut vclip = make_source_clip(
            format!("{seq_id}-v-{}", *clip_uid),
            &source,
            records,
            containers,
            start_frame,
            end_frame,
            src_in,
            src_out,
            false,
        );
        vclip.active_angle = v_angle;
        vclip.link_group_id = link_id.clone();
        vclip.speed_percent = speed_percent;
        vclip.reversed = reversed;
        vclip.enabled = sc.enabled;
        if let Some(n) = &sc.name {
            vclip.name = n.clone();
        }
        apply_video_styling(
            &mut vclip,
            sc.transform.as_ref(),
            sc.opacity,
            sc.blend_mode.as_deref(),
            sc.fade_in.as_ref(),
            sc.fade_out.as_ref(),
            sc.color.as_deref(),
            sc.note.as_deref(),
            seq_fps,
            item_path,
            diags,
        );
        for (m_pos, m) in sc.markers.iter().enumerate() {
            if let Some(mk) = resolve_marker(
                m,
                MarkerScope::Clip,
                seq_fps,
                0,
                Some(start_frame),
                anchors,
                &format!("{item_path}.markers[{m_pos}]"),
                diags,
            ) {
                vclip.markers.push(mk);
            }
        }
        video_tracks_map.get_mut(&1).unwrap().clips.push(vclip);
    }

    let mut audio_transition_frame = start_frame;
    if include_audio {
        let (a_start, a_end, a_src_in, a_src_out) = apply_jl_cut_offsets(
            start_frame,
            end_frame,
            src_in,
            src_out,
            src_dur_frames,
            src_fps,
            seq_fps,
            speed_abs,
            reversed,
            sc.audio_in_offset.as_ref(),
            sc.audio_out_offset.as_ref(),
            item_path,
            options.clamp,
            diags,
        );
        audio_transition_frame = a_start;
        let mut aclip = make_source_clip(
            format!("{seq_id}-a-{}", *clip_uid),
            &source,
            records,
            containers,
            a_start,
            a_end,
            a_src_in,
            a_src_out,
            true,
        );
        aclip.active_angle = a_angle;
        aclip.link_group_id = link_id;
        aclip.speed_percent = speed_percent;
        aclip.reversed = reversed;
        aclip.enabled = sc.enabled;
        if let Some(n) = &sc.name {
            aclip.name = n.clone();
        }
        apply_audio_styling(
            &mut aclip,
            sc.volume_db,
            sc.pan,
            None,
            sc.fade_in.as_ref(),
            sc.fade_out.as_ref(),
            sc.color.as_deref(),
            seq_fps,
            item_path,
            diags,
        );
        if !include_video {
            if let Some(n) = sc.note.as_deref() {
                aclip.markers.push(Marker {
                    frame: 0,
                    duration_frames: 0,
                    name: n.to_string(),
                    comment: String::new(),
                    color: sc.color.as_deref().unwrap_or("blue").to_string(),
                    scope: MarkerScope::Clip,
                    ..Default::default()
                });
            }
            for (m_pos, m) in sc.markers.iter().enumerate() {
                if let Some(mk) = resolve_marker(
                    m,
                    MarkerScope::Clip,
                    seq_fps,
                    0,
                    Some(a_start),
                    anchors,
                    &format!("{item_path}.markers[{m_pos}]"),
                    diags,
                ) {
                    aclip.markers.push(mk);
                }
            }
        }
        if a_end > end_frame {
            l_cut_audio_clip_ids.insert(aclip.id.clone());
        }
        audio_tracks_map.get_mut(&1).unwrap().clips.push(aclip);
    }

    attach_transition_if_present(
        video_tracks_map.get_mut(&1).unwrap(),
        sc.transition_in.as_ref(),
        start_frame,
        seq_fps,
        &format!("{item_path}.transition_in"),
        diags,
    );
    attach_transition_if_present(
        audio_tracks_map.get_mut(&1).unwrap(),
        sc.audio_transition_in.as_ref(),
        audio_transition_frame,
        seq_fps,
        &format!("{item_path}.audio_transition_in"),
        diags,
    );

    *clip_uid += 1;
    *cursor_frame = end_frame;
}
