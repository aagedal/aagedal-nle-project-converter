use crate::error::Diagnostic;
use crate::spec::{MulticamSpec, MulticamSyncMode};
use crate::time::TimeValue;
use nle_core::{Clip, MediaKind, Rational, Sequence, SequenceKind, Track, TrackKind, convert_frames};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::assets::{lookup_asset_index, resolve_path};
use super::source::{make_base_media_clip, validate_source_range};
use super::styling::check_track_overlaps;
use super::{AssetRecord, CompileOptions, CompiledContainer};

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_multicam(
    spec: &MulticamSpec,
    diag_prefix: &str,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    media_root: &Path,
    default_fps: Rational,
    options: CompileOptions,
    used_assets: &mut BTreeSet<usize>,
    diags: &mut Vec<Diagnostic>,
) -> Option<(Sequence, CompiledContainer)> {
    if spec.angles.is_empty() {
        diags.push(Diagnostic::error(
            "EMPTY_MULTICAM",
            Some(format!("{diag_prefix}.angles")),
            format!("Multicam '{}' has no angles", spec.name),
        ));
        return None;
    }

    // Gather all referenced assets first to infer auto FPS / resolution and TC sync base
    struct RawAngleClip {
        angle_idx: usize,
        clip_idx: usize,
        asset_idx: usize,
        offset_spec: Option<TimeValue>,
        source_in: Option<TimeValue>,
        source_out: Option<TimeValue>,
    }

    let mut raw_clips: Vec<RawAngleClip> = Vec::new();
    for (a_idx, angle) in spec.angles.iter().enumerate() {
        let a_path = format!("{diag_prefix}.angles[{a_idx}]");
        if let Some(m) = &angle.media {
            if let Some(asset_idx) = lookup_asset_index(records, rel_to_idx, m) {
                used_assets.insert(asset_idx);
                raw_clips.push(RawAngleClip {
                    angle_idx: a_idx,
                    clip_idx: 0,
                    asset_idx,
                    offset_spec: angle.offset.clone(),
                    source_in: None,
                    source_out: None,
                });
            } else {
                diags.push(Diagnostic::error(
                    "MEDIA_NOT_FOUND",
                    Some(format!("{a_path}.media")),
                    format!("Media '{m}' not found in manifest"),
                ));
            }
        }
        for (c_idx, ac) in angle.clips.iter().enumerate() {
            if let Some(asset_idx) = lookup_asset_index(records, rel_to_idx, &ac.media) {
                used_assets.insert(asset_idx);
                raw_clips.push(RawAngleClip {
                    angle_idx: a_idx,
                    clip_idx: c_idx,
                    asset_idx,
                    offset_spec: ac.offset.clone().or_else(|| angle.offset.clone()),
                    source_in: ac.source_in.clone(),
                    source_out: ac.source_out.clone(),
                });
            } else {
                diags.push(Diagnostic::error(
                    "MEDIA_NOT_FOUND",
                    Some(format!("{a_path}.clips[{c_idx}].media")),
                    format!("Media '{}' not found in manifest", ac.media),
                ));
            }
        }
        if angle.media.is_none() && angle.clips.is_empty() {
            diags.push(Diagnostic::error(
                "EMPTY_MULTICAM_ANGLE",
                Some(a_path),
                format!("Multicam angle '{}' specifies neither 'media' nor 'clips'", angle.name),
            ));
        }
    }

    let first_video_asset = raw_clips
        .iter()
        .map(|rc| &records[rc.asset_idx])
        .find(|r| r.asset.media_kind == MediaKind::Video && r.asset.width > 0);

    let mc_fps = match spec.fps.resolve() {
        Ok(Some(r)) => r,
        Ok(None) => first_video_asset
            .map(|r| r.asset.frame_rate)
            .unwrap_or(default_fps),
        Err(e) => {
            diags.push(Diagnostic::error(
                "INVALID_FPS",
                Some(format!("{diag_prefix}.fps")),
                e,
            ));
            default_fps
        }
    };
    let (mc_w, mc_h) = match spec.resolution.resolve() {
        Ok(Some(dims)) => dims,
        Ok(None) => first_video_asset
            .map(|r| (r.asset.width, r.asset.height))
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

    // Determine earliest TC start in seconds for Timecode sync mode
    let mut min_tc_sec: Option<f64> = None;
    if spec.sync == MulticamSyncMode::Timecode {
        for rc in &raw_clips {
            let rec = &records[rc.asset_idx];
            if rec.entry.has_embedded_tc {
                let sec = rec.asset.source_tc_frame as f64 / rec.asset.frame_rate.as_f64();
                min_tc_sec = Some(match min_tc_sec {
                    Some(cur) => cur.min(sec),
                    None => sec,
                });
            } else {
                diags.push(Diagnostic::warning(
                    "MULTICAM_MISSING_TC",
                    Some(format!("{diag_prefix}.angles[{}]", rc.angle_idx)),
                    format!(
                        "Multicam '{}' uses timecode sync but '{}' has no embedded timecode; placing at offset 0.",
                        spec.name, rec.rel_path
                    ),
                ));
            }
        }
    }
    let tc_base_sec = min_tc_sec.unwrap_or(0.0);

    struct ResolvedAngleClip {
        angle_idx: usize,
        asset_idx: usize,
        src_in: i64,
        src_out: i64,
        raw_start_frame: i64,
        dur_mc_frames: i64,
    }

    let mut resolved_clips: Vec<ResolvedAngleClip> = Vec::with_capacity(raw_clips.len());
    for (a_idx, _angle) in spec.angles.iter().enumerate() {
        for rc in raw_clips.iter().filter(|rc| rc.angle_idx == a_idx) {
            let rec = &records[rc.asset_idx];
            let c_path = format!("{diag_prefix}.angles[{a_idx}].clips[{}]", rc.clip_idx);
            let src_fps = rec.asset.frame_rate;
            let src_dur = rec.asset.duration_frames.max(1);

            let src_in = match &rc.source_in {
                Some(tv) => match tv.to_source_frames(src_fps, rec.asset.source_tc_frame) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.in")), e));
                        0
                    }
                },
                None => 0,
            };
            let src_out = match &rc.source_out {
                Some(tv) => match tv.to_source_frames(src_fps, rec.asset.source_tc_frame) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.out")), e));
                        src_dur
                    }
                },
                None => src_dur,
            };
            let (src_in, src_out) = validate_source_range(
                src_in,
                src_out,
                src_dur,
                rec.asset.media_kind == MediaKind::Image,
                &rec.rel_path,
                &c_path,
                options.clamp,
                diags,
            );
            if src_out <= src_in {
                continue;
            }

            let explicit_off_frames = match &rc.offset_spec {
                Some(tv) => match tv.to_relative_frames(mc_fps) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.offset")), e));
                        0
                    }
                },
                None => 0,
            };

            let raw_start_frame = match spec.sync {
                MulticamSyncMode::Timecode => {
                    let tc_off = if rec.entry.has_embedded_tc {
                        let sec = rec.asset.source_tc_frame.saturating_add(src_in) as f64
                            / src_fps.as_f64().max(1e-6);
                        ((sec - tc_base_sec) * mc_fps.as_f64())
                            .round()
                            .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                            as i64
                    } else {
                        0
                    };
                    tc_off.saturating_add(explicit_off_frames)
                }
                MulticamSyncMode::Start | MulticamSyncMode::Offset => explicit_off_frames,
            };

            let dur_mc_frames = convert_frames(src_out.saturating_sub(src_in), src_fps, mc_fps).max(1);
            resolved_clips.push(ResolvedAngleClip {
                angle_idx: a_idx,
                asset_idx: rc.asset_idx,
                src_in,
                src_out,
                raw_start_frame,
                dur_mc_frames,
            });
        }
    }

    // Shift all clips uniformly so negative offsets preserve inter-angle sync while starting >= 0.
    let min_raw_start = resolved_clips
        .iter()
        .map(|c| c.raw_start_frame)
        .min()
        .unwrap_or(0);
    let global_shift = min_raw_start.saturating_neg().max(0);

    let mut video_tracks: Vec<Track> = Vec::new();
    let mut audio_tracks: Vec<Track> = Vec::new();
    let mut video_angles: Vec<String> = Vec::new();
    let mut audio_angles: Vec<String> = Vec::new();
    let mut clip_counter = 1usize;

    for (a_idx, angle) in spec.angles.iter().enumerate() {
        let angle_clips: Vec<&ResolvedAngleClip> = resolved_clips
            .iter()
            .filter(|rc| rc.angle_idx == a_idx)
            .collect();
        if angle_clips.is_empty() {
            continue;
        }

        let any_video = angle_clips
            .iter()
            .any(|rc| records[rc.asset_idx].asset.media_kind != MediaKind::Audio);
        let any_audio = angle_clips
            .iter()
            .any(|rc| records[rc.asset_idx].asset.audio_channels > 0);
        let include_video = angle.video.unwrap_or(any_video);
        let include_audio = angle.audio.unwrap_or(any_audio);

        let mut v_clips: Vec<Clip> = Vec::new();
        let mut a_clips: Vec<Clip> = Vec::new();
        let mut max_channels = angle.audio_channels.unwrap_or(0);

        for rc in angle_clips {
            let rec = &records[rc.asset_idx];
            let start_frame = rc.raw_start_frame.saturating_add(global_shift);
            let end_frame = start_frame.saturating_add(rc.dur_mc_frames);
            let src_in = rc.src_in;
            let src_out = rc.src_out;

            let link_id = if include_video
                && include_audio
                && rec.asset.media_kind != MediaKind::Audio
                && rec.asset.audio_channels > 0
            {
                Some(format!("mc-{}-link-{clip_counter}", spec.id))
            } else {
                None
            };

            if include_video && rec.asset.media_kind != MediaKind::Audio {
                let mut clip = make_base_media_clip(
                    format!("mc-{}-v-{clip_counter}", spec.id),
                    rec,
                    start_frame,
                    end_frame,
                    src_in,
                    src_out,
                );
                clip.link_group_id = link_id.clone();
                v_clips.push(clip);
            }
            if include_audio && rec.asset.audio_channels > 0 {
                max_channels = max_channels.max(rec.asset.audio_channels);
                let mut clip = make_base_media_clip(
                    format!("mc-{}-a-{clip_counter}", spec.id),
                    rec,
                    start_frame,
                    end_frame,
                    src_in,
                    src_out,
                );
                clip.media_kind = MediaKind::Audio;
                clip.link_group_id = link_id;
                a_clips.push(clip);
            }
            clip_counter += 1;
        }

        if include_video && !v_clips.is_empty() {
            v_clips.sort_by_key(|c| c.start_frame);
            check_track_overlaps(
                &v_clips,
                &format!("multicam '{}' angle '{}'", spec.name, angle.name),
                &format!("{diag_prefix}.angles[{a_idx}]"),
                diags,
            );
            video_angles.push(angle.name.clone());
            video_tracks.push(Track {
                index: video_tracks.len() + 1,
                kind: TrackKind::Video,
                name: angle.name.clone(),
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
                clips: v_clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            });
        }

        if include_audio && !a_clips.is_empty() {
            a_clips.sort_by_key(|c| c.start_frame);
            check_track_overlaps(
                &a_clips,
                &format!("multicam '{}' audio angle '{}'", spec.name, angle.name),
                &format!("{diag_prefix}.angles[{a_idx}]"),
                diags,
            );
            audio_angles.push(angle.name.clone());
            audio_tracks.push(Track {
                index: audio_tracks.len() + 1,
                kind: TrackKind::Audio,
                name: angle.name.clone(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: max_channels.max(1),
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: a_clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            });
        }
    }

    // Validate default_audio_angle if provided
    if let Some(ref da) = spec.default_audio_angle
        && !da.eq_ignore_ascii_case("follow_video")
        && !audio_angles.iter().any(|a| a.eq_ignore_ascii_case(da))
    {
        diags.push(Diagnostic::error(
            "UNKNOWN_MULTICAM_AUDIO_ANGLE",
            Some(format!("{diag_prefix}.default_audio_angle")),
            format!(
                "default_audio_angle '{}' does not match any audio angle in multicam '{}' (available: {})",
                da,
                spec.name,
                audio_angles.join(", ")
            ),
        ));
    }

    let mut mc_seq = Sequence {
        id: spec.id.clone(),
        name: spec.name.clone(),
        kind: SequenceKind::MulticamClip,
        width: mc_w,
        height: mc_h,
        frame_rate: mc_fps,
        duration_frames: 0,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks,
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    mc_seq.duration_frames = mc_seq.computed_duration_frames().max(1);

    let clip_offset_sec = |rc: &ResolvedAngleClip| -> f64 {
        let start_frame = rc.raw_start_frame.saturating_add(global_shift);
        let src_fps = records[rc.asset_idx].asset.frame_rate.as_f64().max(1e-6);
        let mc_start_sec = start_frame as f64 / mc_fps.as_f64().max(1e-6);
        let src_in_sec = rc.src_in as f64 / src_fps;
        mc_start_sec - src_in_sec
    };

    let (transcript_path, transcript_offset_sec) = if let Some(t) = spec.transcript.as_deref() {
        let resolved_tr = resolve_path(media_root, t);
        // If `spec.transcript` matches an angle clip's paired transcript (e.g. set by `init-draft`
        // from the master audio angle), preserve that specific clip's synced multicam offset.
        let matched_offset = resolved_clips
            .iter()
            .find(|rc| {
                records[rc.asset_idx]
                    .transcript_path
                    .as_ref()
                    .is_some_and(|p| p == &resolved_tr)
            })
            .map(clip_offset_sec)
            .unwrap_or(0.0);
        (Some(resolved_tr), matched_offset)
    } else {
        // Resolve transcript from `default_audio_angle` first, then any angle that has a clip with
        // a paired transcript, preserving that specific clip's synced multicam offset (`mc_start_sec - src_in_sec`).
        let resolve_angle_transcript = |a_idx: usize| -> Option<(Option<PathBuf>, f64)> {
            let rc = resolved_clips
                .iter()
                .find(|rc| rc.angle_idx == a_idx && records[rc.asset_idx].transcript_path.is_some())?;
            let tr_path = records[rc.asset_idx].transcript_path.clone()?;
            Some((Some(tr_path), clip_offset_sec(rc)))
        };

        spec.default_audio_angle
            .as_deref()
            .and_then(|da| spec.angles.iter().position(|a| a.name.eq_ignore_ascii_case(da)))
            .and_then(resolve_angle_transcript)
            .or_else(|| (0..spec.angles.len()).find_map(resolve_angle_transcript))
            .unwrap_or((None, 0.0))
    };

    let container = CompiledContainer {
        seq_id: mc_seq.id.clone(),
        name: mc_seq.name.clone(),
        kind: SequenceKind::MulticamClip,
        width: mc_seq.width,
        height: mc_seq.height,
        fps: mc_seq.frame_rate,
        duration_frames: mc_seq.duration_frames,
        has_video: !mc_seq.video_tracks.is_empty(),
        has_audio: !mc_seq.audio_tracks.is_empty(),
        video_angles,
        audio_angles,
        default_audio_angle: spec.default_audio_angle.clone(),
        transcript_path,
        transcript_offset_sec,
    };

    Some((mc_seq, container))
}

pub(super) fn validate_multicam_angle(
    container: &CompiledContainer,
    angle: &str,
    is_video: bool,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let list = if is_video {
        &container.video_angles
    } else {
        &container.audio_angles
    };
    if !list.iter().any(|a| a.eq_ignore_ascii_case(angle)) {
        diags.push(Diagnostic::error(
            if is_video {
                "UNKNOWN_MULTICAM_ANGLE"
            } else {
                "UNKNOWN_MULTICAM_AUDIO_ANGLE"
            },
            Some(diag_path.into()),
            format!(
                "Angle '{}' not found in multicam '{}' (available {}: {})",
                angle,
                container.name,
                if is_video { "video" } else { "audio" },
                list.join(", ")
            ),
        ));
    }
}
