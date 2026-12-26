use crate::error::Diagnostic;
use crate::spec::{SequenceSpec, SpineItem};
use crate::time::{ResolvedSpan, seconds_to_frames};
use crate::transcript::{CutTranscriptSpan, Transcript};
use nle_core::{
    AudioBus, Marker, MarkerScope, MediaKind, Rational, Sequence, SequenceKind, Track, TrackKind,
    frames_to_timecode, timecode_to_frames,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::assets::lookup_asset_index;
use super::audio::{apply_ducking_keyframes, roll_trim_spine_audio};
use super::spine::compile_spine_clip;
use super::styling::{check_track_overlaps, ensure_track, register_anchor, resolve_marker};
use super::subtitles::compile_subtitle_tracks;
use super::tracks::{compile_audio_track_clip, compile_video_track_clip};
use super::{AnchorSummary, AssetRecord, CompileOptions, CompiledContainer, SequenceSummary};

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_sequence(
    spec: &SequenceSpec,
    seq_id: &str,
    kind: SequenceKind,
    diag_prefix: &str,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    media_root: &Path,
    default_fps: Rational,
    options: CompileOptions,
    extra_duck_tracks: &[Track],
    base_anchors: &BTreeMap<String, ResolvedSpan>,
    used_assets: &mut BTreeSet<usize>,
    transcript_cache: &mut HashMap<PathBuf, Transcript>,
    diags: &mut Vec<Diagnostic>,
) -> (Sequence, BTreeMap<String, ResolvedSpan>) {
    // Infer auto FPS & resolution from the first referenced video asset/container in the sequence
    let inferred = infer_sequence_format(spec, records, rel_to_idx, containers);
    let seq_fps = match spec.fps.resolve() {
        Ok(Some(r)) => r,
        Ok(None) => inferred.map(|(fps, _, _)| fps).unwrap_or(default_fps),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_FPS",
                Some(format!("{diag_prefix}.fps")),
                e,
            ));
            default_fps
        }
    };
    let (seq_w, seq_h) = match spec.resolution.resolve() {
        Ok(Some(dims)) => dims,
        Ok(None) => inferred
            .filter(|(_, w, h)| *w > 0 && *h > 0)
            .map(|(_, w, h)| (w, h))
            .unwrap_or((1920, 1080)),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_RESOLUTION",
                Some(format!("{diag_prefix}.resolution")),
                e,
            ));
            (1920, 1080)
        }
    };
    let start_tc_frame = timecode_to_frames(&spec.start_tc, seq_fps).unwrap_or_else(|| {
        diags.push(Diagnostic::warning(
            "INVALID_START_TC",
            Some(format!("{diag_prefix}.start_tc")),
            format!("Invalid start_tc '{}'; defaulting to 00:00:00:00", spec.start_tc),
        ));
        0
    });
    let default_still_frames = seconds_to_frames(spec.default_still_duration.max(0.1), seq_fps)
        .unwrap_or(125)
        .max(1);

    // Build audio buses
    let mut audio_buses: Vec<AudioBus> = Vec::new();
    let mut bus_lookup: HashMap<String, String> = HashMap::new();
    for b in &spec.audio_buses {
        bus_lookup.insert(b.id.to_ascii_lowercase(), b.id.clone());
        bus_lookup.insert(b.name.to_ascii_lowercase(), b.id.clone());
        audio_buses.push(AudioBus {
            id: b.id.clone(),
            name: b.name.clone(),
            channels: b.channels.max(1),
            is_main: b.is_main,
            parent_bus_id: b.parent.clone(),
        });
    }

    let mut video_tracks_map: BTreeMap<usize, Track> = BTreeMap::new();
    let mut audio_tracks_map: BTreeMap<usize, Track> = BTreeMap::new();
    let mut anchors: BTreeMap<String, ResolvedSpan> = base_anchors.clone();
    let mut transcript_spans: Vec<CutTranscriptSpan> = Vec::new();
    let mut clip_uid = 1usize;

    let has_spine = !spec.spine.is_empty();
    if has_spine {
        ensure_track(&mut video_tracks_map, 1, TrackKind::Video, "V1", 0);
        ensure_track(&mut audio_tracks_map, 1, TrackKind::Audio, "A1", 2);

        let mut cursor_frame = 0i64;
        let mut l_cut_audio_clip_ids: BTreeSet<String> = BTreeSet::new();
        for (item_idx, item) in spec.spine.iter().enumerate() {
            let item_path = format!("{diag_prefix}.spine[{item_idx}]");
            match item {
                SpineItem::Gap(g) => {
                    let dur = match g.gap.to_relative_frames(seq_fps) {
                        Ok(f) if f > 0 => f,
                        Ok(_) => {
                            diags.push(Diagnostic::error(
                                "INVALID_GAP",
                                Some(format!("{item_path}.gap")),
                                "Gap duration must be > 0",
                            ));
                            continue;
                        }
                        Err(e) => {
                            diags.push(Diagnostic::error(
                                "INVALID_TIME",
                                Some(format!("{item_path}.gap")),
                                e,
                            ));
                            continue;
                        }
                    };
                    let start = cursor_frame;
                    let end = cursor_frame + dur;
                    if let Some(id) = &g.id {
                        register_anchor(&mut anchors, id, start, end, &item_path, diags);
                    }
                    cursor_frame = end;
                }
                SpineItem::Clip(sc) => {
                    compile_spine_clip(
                        sc,
                        &item_path,
                        seq_id,
                        seq_fps,
                        default_still_frames,
                        records,
                        rel_to_idx,
                        containers,
                        options,
                        &mut cursor_frame,
                        &mut clip_uid,
                        &mut video_tracks_map,
                        &mut audio_tracks_map,
                        &mut l_cut_audio_clip_ids,
                        &mut anchors,
                        used_assets,
                        &mut transcript_spans,
                        transcript_cache,
                        diags,
                    );
                }
            }
        }
        // Resolve J/L-cut roll trims cleanly on spine A1 so audio_in_offset < 0 or
        // audio_out_offset > 0 rolls the adjacent edit point instead of colliding.
        if let Some(a1) = audio_tracks_map.get_mut(&1) {
            roll_trim_spine_audio(&mut a1.clips, seq_fps, &l_cut_audio_clip_ids);
        }
    }

    // Track pending audio ducking directives until all audio tracks are populated
    struct PendingDuck {
        track_idx: usize,
        clip_idx: usize,
        target_tracks: Vec<String>,
        duck_db: f64,
        ramp_sec: f64,
        diag_path: String,
    }
    let mut pending_ducks: Vec<PendingDuck> = Vec::new();

    // Compile explicit video tracks (reserve explicit indices up front so auto-assigned tracks never collide)
    let explicit_v_indices: BTreeSet<usize> =
        spec.video_tracks.iter().filter_map(|vt| vt.index).collect();
    let mut next_auto_v = if has_spine { 2 } else { 1 };
    for (vt_pos, vt_spec) in spec.video_tracks.iter().enumerate() {
        let vt_path = format!("{diag_prefix}.video_tracks[{vt_pos}]");
        let t_idx = match vt_spec.index {
            Some(0) => {
                diags.push(Diagnostic::error(
                    "INVALID_TRACK_INDEX",
                    Some(format!("{vt_path}.index")),
                    "Track indices are 1-based (V1 = 1, V2 = 2, ...)",
                ));
                continue;
            }
            Some(1) if has_spine => {
                diags.push(Diagnostic::error(
                    "TRACK_CONFLICT_WITH_SPINE",
                    Some(format!("{vt_path}.index")),
                    "video_tracks index 1 (V1) conflicts with non-empty 'spine'; use index >= 2 or omit 'spine'.",
                ));
                continue;
            }
            Some(i) => i,
            None => {
                while video_tracks_map.contains_key(&next_auto_v)
                    || explicit_v_indices.contains(&next_auto_v)
                {
                    next_auto_v += 1;
                }
                let chosen = next_auto_v;
                next_auto_v += 1;
                chosen
            }
        };
        let t_name = vt_spec
            .name
            .clone()
            .unwrap_or_else(|| format!("V{t_idx}"));
        let tr = ensure_track(&mut video_tracks_map, t_idx, TrackKind::Video, &t_name, 0);
        tr.name = t_name;
        tr.enabled = vt_spec.enabled;
        tr.locked = vt_spec.locked;

        let mut track_cursor = 0i64;
        for (c_pos, vc) in vt_spec.clips.iter().enumerate() {
            let c_path = format!("{vt_path}.clips[{c_pos}]");
            compile_video_track_clip(
                vc,
                t_idx,
                &c_path,
                seq_id,
                seq_fps,
                start_tc_frame,
                default_still_frames,
                records,
                rel_to_idx,
                containers,
                options,
                &mut track_cursor,
                &mut clip_uid,
                &mut video_tracks_map,
                &mut audio_tracks_map,
                &mut anchors,
                used_assets,
                &mut transcript_spans,
                transcript_cache,
                diags,
            );
        }
        // Track-level markers
        for (m_pos, m) in vt_spec.markers.iter().enumerate() {
            if let Some(marker) = resolve_marker(
                m,
                MarkerScope::Track,
                seq_fps,
                start_tc_frame,
                None,
                &anchors,
                &format!("{vt_path}.markers[{m_pos}]"),
                diags,
            ) && let Some(t) = video_tracks_map.get_mut(&t_idx)
            {
                t.markers.push(marker);
            }
        }
    }

    // Compile explicit audio tracks (reserve explicit indices up front so auto-assigned tracks never collide)
    let explicit_a_indices: BTreeSet<usize> =
        spec.audio_tracks.iter().filter_map(|at| at.index).collect();
    let mut next_auto_a = if has_spine { 2 } else { 1 };
    for (at_pos, at_spec) in spec.audio_tracks.iter().enumerate() {
        let at_path = format!("{diag_prefix}.audio_tracks[{at_pos}]");
        let t_idx = match at_spec.index {
            Some(0) => {
                diags.push(Diagnostic::error(
                    "INVALID_TRACK_INDEX",
                    Some(format!("{at_path}.index")),
                    "Track indices are 1-based (A1 = 1, A2 = 2, ...)",
                ));
                continue;
            }
            Some(1) if has_spine => {
                diags.push(Diagnostic::error(
                    "TRACK_CONFLICT_WITH_SPINE",
                    Some(format!("{at_path}.index")),
                    "audio_tracks index 1 (A1) conflicts with non-empty 'spine'; use index >= 2 or omit 'spine'.",
                ));
                continue;
            }
            Some(i) => i,
            None => {
                while audio_tracks_map.contains_key(&next_auto_a)
                    || explicit_a_indices.contains(&next_auto_a)
                {
                    next_auto_a += 1;
                }
                let chosen = next_auto_a;
                next_auto_a += 1;
                chosen
            }
        };
        let t_name = at_spec
            .name
            .clone()
            .unwrap_or_else(|| format!("A{t_idx}"));
        let tr = ensure_track(
            &mut audio_tracks_map,
            t_idx,
            TrackKind::Audio,
            &t_name,
            at_spec.channels.max(1),
        );
        tr.name = t_name;
        tr.audio_channels = at_spec.channels.max(1);
        tr.enabled = at_spec.enabled;
        tr.locked = at_spec.locked;
        tr.muted = at_spec.muted;
        tr.solo = at_spec.solo;
        if let Some(bus_ref) = &at_spec.bus {
            if let Some(bus_id) = bus_lookup.get(&bus_ref.to_ascii_lowercase()) {
                tr.output_bus_id = Some(bus_id.clone());
            } else {
                diags.push(Diagnostic::warning(
                    "UNKNOWN_AUDIO_BUS",
                    Some(format!("{at_path}.bus")),
                    format!("Audio bus '{bus_ref}' not defined in sequence audio_buses"),
                ));
            }
        }

        let mut track_cursor = 0i64;
        for (c_pos, ac) in at_spec.clips.iter().enumerate() {
            let c_path = format!("{at_path}.clips[{c_pos}]");
            let emitted_idx = compile_audio_track_clip(
                ac,
                t_idx,
                &c_path,
                seq_id,
                seq_fps,
                start_tc_frame,
                records,
                rel_to_idx,
                containers,
                options,
                &mut track_cursor,
                &mut clip_uid,
                &mut audio_tracks_map,
                &mut anchors,
                used_assets,
                diags,
            );
            if let Some(ci) = emitted_idx {
                let mut targets = ac.duck_under_tracks.clone();
                let mut duck_db = ac.duck_db;
                if let Some(sp_db) = ac.duck_under_spine_db {
                    if targets.is_empty() {
                        targets.push("A1".into());
                    }
                    duck_db.get_or_insert(sp_db);
                }
                if !targets.is_empty()
                    && let Some(db) = duck_db
                    && db.abs() > 0.05
                {
                    pending_ducks.push(PendingDuck {
                        track_idx: t_idx,
                        clip_idx: ci,
                        target_tracks: targets,
                        duck_db: if db > 0.0 { -db } else { db },
                        ramp_sec: ac.duck_ramp.max(0.05),
                        diag_path: c_path,
                    });
                }
            }
        }
        for (m_pos, m) in at_spec.markers.iter().enumerate() {
            if let Some(marker) = resolve_marker(
                m,
                MarkerScope::Track,
                seq_fps,
                start_tc_frame,
                None,
                &anchors,
                &format!("{at_path}.markers[{m_pos}]"),
                diags,
            ) && let Some(t) = audio_tracks_map.get_mut(&t_idx)
            {
                t.markers.push(marker);
            }
        }
    }

    // Apply auto-ducking keyframes now that all audio tracks are populated
    let extra_zero_based = extra_duck_tracks.iter().any(|t| t.index == 0);
    for duck in pending_ducks {
        let mut active_intervals: Vec<(i64, i64)> = Vec::new();
        for target_name in &duck.target_tracks {
            let mut found_any = false;
            for (t, is_extra) in audio_tracks_map
                .values()
                .map(|t| (t, false))
                .chain(extra_duck_tracks.iter().map(|t| (t, true)))
            {
                let disp_idx = if is_extra && extra_zero_based {
                    t.index + 1
                } else {
                    t.index
                };
                if t.name.eq_ignore_ascii_case(target_name)
                    || format!("A{disp_idx}").eq_ignore_ascii_case(target_name)
                {
                    found_any = true;
                    for c in &t.clips {
                        if c.enabled && c.end_frame > c.start_frame {
                            active_intervals.push((c.start_frame, c.end_frame));
                        }
                    }
                }
            }
            if !found_any {
                diags.push(Diagnostic::warning(
                    "DUCK_TARGET_TRACK_NOT_FOUND",
                    Some(duck.diag_path.clone()),
                    format!("Auto-duck target track '{target_name}' was not found"),
                ));
            }
        }
        if !active_intervals.is_empty()
            && let Some(track) = audio_tracks_map.get_mut(&duck.track_idx)
            && let Some(clip) = track.clips.get_mut(duck.clip_idx)
        {
            apply_ducking_keyframes(clip, &active_intervals, duck.duck_db, duck.ramp_sec, seq_fps);
        }
    }

    // Sort clips & validate overlaps on every video & audio track
    let mut video_tracks: Vec<Track> = Vec::new();
    for (_, mut tr) in video_tracks_map {
        tr.clips.sort_by_key(|c| (c.start_frame, c.end_frame));
        check_track_overlaps(
            &tr.clips,
            &format!("sequence '{}' video track '{}'", spec.name, tr.name),
            &format!("{diag_prefix}.video_tracks"),
            diags,
        );
        video_tracks.push(tr);
    }

    let mut audio_tracks: Vec<Track> = Vec::new();
    for (_, mut tr) in audio_tracks_map {
        tr.clips.sort_by_key(|c| (c.start_frame, c.end_frame));
        check_track_overlaps(
            &tr.clips,
            &format!("sequence '{}' audio track '{}'", spec.name, tr.name),
            &format!("{diag_prefix}.audio_tracks"),
            diags,
        );
        // Drop empty auto-created A1 if spine was video-only and no other clips used it
        if tr.clips.is_empty() && tr.markers.is_empty() && has_spine && tr.index == 1 {
            continue;
        }
        audio_tracks.push(tr);
    }

    // Compile subtitle tracks
    let subtitle_tracks = compile_subtitle_tracks(
        &spec.subtitles,
        diag_prefix,
        seq_fps,
        start_tc_frame,
        &anchors,
        &transcript_spans,
        diags,
    );

    // Compile sequence markers
    let mut seq_markers: Vec<Marker> = Vec::new();
    for (m_pos, m) in spec.markers.iter().enumerate() {
        if let Some(marker) = resolve_marker(
            m,
            MarkerScope::Sequence,
            seq_fps,
            start_tc_frame,
            None,
            &anchors,
            &format!("{diag_prefix}.markers[{m_pos}]"),
            diags,
        ) {
            seq_markers.push(marker);
        }
    }

    let _ = media_root; // reserved for future per-sequence relative resolution
    let mut seq = Sequence {
        id: seq_id.to_string(),
        name: spec.name.clone(),
        kind,
        width: seq_w,
        height: seq_h,
        frame_rate: seq_fps,
        duration_frames: 0,
        start_tc_frame,
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses,
        markers: seq_markers,
        metadata: BTreeMap::new(),
    };
    seq.duration_frames = seq.computed_duration_frames();

    (seq, anchors)
}

fn infer_sequence_format(
    spec: &SequenceSpec,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
) -> Option<(Rational, u32, u32)> {
    // Check spine first
    for item in &spec.spine {
        if let SpineItem::Clip(sc) = item {
            if let Some(mc) = &sc.multicam
                && let Some(c) = containers.get(mc)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(cp) = &sc.compound
                && let Some(c) = containers.get(cp)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(m) = &sc.media
                && let Some(idx) = lookup_asset_index(records, rel_to_idx, m)
                && records[idx].asset.media_kind == MediaKind::Video
                && records[idx].asset.width > 0
            {
                let a = &records[idx].asset;
                return Some((a.frame_rate, a.width, a.height));
            }
        }
    }
    // Check explicit video tracks
    for vt in &spec.video_tracks {
        for vc in &vt.clips {
            if let Some(mc) = &vc.multicam
                && let Some(c) = containers.get(mc)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(cp) = &vc.compound
                && let Some(c) = containers.get(cp)
            {
                return Some((c.fps, c.width, c.height));
            }
            if let Some(m) = &vc.media
                && let Some(idx) = lookup_asset_index(records, rel_to_idx, m)
                && records[idx].asset.media_kind == MediaKind::Video
                && records[idx].asset.width > 0
            {
                let a = &records[idx].asset;
                return Some((a.frame_rate, a.width, a.height));
            }
        }
    }
    // Fall back to first video asset in manifest
    records
        .iter()
        .find(|r| r.asset.media_kind == MediaKind::Video && r.asset.width > 0)
        .map(|r| (r.asset.frame_rate, r.asset.width, r.asset.height))
}

pub(super) fn summarize_sequence(seq: &Sequence, anchors: BTreeMap<String, ResolvedSpan>) -> SequenceSummary {
    let dur = seq.computed_duration_frames();
    let fps_f = seq.frame_rate.as_f64();
    let video_clips = seq.video_tracks.iter().map(|t| t.clips.len()).sum();
    let audio_clips = seq.audio_tracks.iter().map(|t| t.clips.len()).sum();
    let subtitle_cues = seq.subtitle_tracks.iter().map(|t| t.cues.len()).sum();
    let mut resolved_anchors = BTreeMap::new();
    for (k, sp) in anchors {
        resolved_anchors.insert(
            k,
            AnchorSummary {
                start_frame: sp.start_frame,
                end_frame: sp.end_frame,
                start_sec: (sp.start_frame as f64 / fps_f * 1000.0).round() / 1000.0,
                end_sec: (sp.end_frame as f64 / fps_f * 1000.0).round() / 1000.0,
                start_tc: frames_to_timecode(seq.start_tc_frame + sp.start_frame, seq.frame_rate),
            },
        );
    }
    SequenceSummary {
        id: seq.id.clone(),
        name: seq.name.clone(),
        kind: seq.kind,
        width: seq.width,
        height: seq.height,
        fps: seq.frame_rate.label(),
        duration_frames: dur,
        duration_sec: (dur as f64 / fps_f * 1000.0).round() / 1000.0,
        duration_tc: frames_to_timecode(dur, seq.frame_rate),
        video_tracks: seq.video_tracks.len(),
        audio_tracks: seq.audio_tracks.len(),
        video_clips,
        audio_clips,
        subtitle_cues,
        markers: seq.markers.len(),
        resolved_anchors,
    }
}
