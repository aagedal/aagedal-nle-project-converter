use super::BinAssetEntry;
use super::filters::{
    emit_clip_filters, emit_same_track_mix_transition, map_transition_to_kdenlive_service,
};
use super::producers::{
    emit_color_producer, emit_media_chain, emit_timewarp_producer, emit_title_producer,
};
use super::subtitles::{
    build_groups_json, format_mlt_clock, marker_color_to_category_index, render_ass_subtitles,
};
use crate::fcpxml::time::xml_escape;
use nle_core::{
    Clip, ClipSourceKind, ConversionMessage, ConversionOptions, MediaAsset,
    RetimeInterpolation, Sequence, Severity, SubtitleTrack, TitleData, Track, TrackKind,
    Transition,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(super) struct KdenliveEmitContext<'a> {
    pub(super) messages: &'a mut Vec<ConversionMessage>,
    pub(super) output_path: &'a Path,
    pub(super) options: &'a ConversionOptions,
    pub(super) ordered_seqs: &'a [&'a Sequence],
    pub(super) seq_uuid_map: &'a HashMap<String, String>,
    pub(super) seq_kid_map: &'a HashMap<String, usize>,
    pub(super) next_kid: &'a mut usize,
    pub(super) asset_by_id: &'a HashMap<&'a str, &'a MediaAsset>,
    pub(super) asset_by_path: &'a HashMap<String, &'a MediaAsset>,
    pub(super) bin_assets: &'a [BinAssetEntry],
    pub(super) bin_asset_idx_by_path: &'a HashMap<String, usize>,
    pub(super) bin_asset_idx_by_id: &'a HashMap<String, usize>,
    pub(super) next_chain_idx: &'a mut usize,
    pub(super) next_producer_idx: &'a mut usize,
    pub(super) next_playlist_idx: &'a mut usize,
    pub(super) next_tractor_idx: &'a mut usize,
    pub(super) next_filter_idx: &'a mut usize,
    pub(super) next_transition_idx: &'a mut usize,
    pub(super) next_link_idx: &'a mut usize,
    pub(super) xml: &'a mut String,
    pub(super) total_v_clips: &'a mut usize,
    pub(super) total_a_clips: &'a mut usize,
    pub(super) total_markers: &'a mut usize,
    pub(super) total_grades: &'a mut usize,
    pub(super) extra_bin_producers: &'a mut Vec<(String, i64)>,
    pub(super) companion_subtitle_files: &'a mut Vec<(PathBuf, String)>,
}

pub(super) fn emit_sequences(ctx: KdenliveEmitContext<'_>) {
    let KdenliveEmitContext {
        messages,
        output_path,
        options,
        ordered_seqs,
        seq_uuid_map,
        seq_kid_map,
        next_kid: next_kid_ref,
        asset_by_id,
        asset_by_path,
        bin_assets,
        bin_asset_idx_by_path,
        bin_asset_idx_by_id,
        next_chain_idx: next_chain_idx_ref,
        next_producer_idx: next_producer_idx_ref,
        next_playlist_idx: next_playlist_idx_ref,
        next_tractor_idx: next_tractor_idx_ref,
        next_filter_idx: next_filter_idx_ref,
        next_transition_idx: next_transition_idx_ref,
        next_link_idx: next_link_idx_ref,
        xml,
        total_v_clips: total_v_clips_ref,
        total_a_clips: total_a_clips_ref,
        total_markers: total_markers_ref,
        total_grades: total_grades_ref,
        extra_bin_producers,
        companion_subtitle_files,
    } = ctx;

    let mut next_kid = *next_kid_ref;
    let mut next_chain_idx = *next_chain_idx_ref;
    let mut next_producer_idx = *next_producer_idx_ref;
    let mut next_playlist_idx = *next_playlist_idx_ref;
    let mut next_tractor_idx = *next_tractor_idx_ref;
    let mut next_filter_idx = *next_filter_idx_ref;
    let mut next_transition_idx = *next_transition_idx_ref;
    let mut next_link_idx = *next_link_idx_ref;
    let mut total_v_clips = *total_v_clips_ref;
    let mut total_a_clips = *total_a_clips_ref;
    let mut total_markers = *total_markers_ref;
    let mut total_grades = *total_grades_ref;

    // ── Emit each Sequence (tracks + sequence tractor) ───────────────────────
    for (seq_order_idx, seq) in ordered_seqs.iter().enumerate() {
        let seq_fps = seq.frame_rate;
        let seq_fps_f = seq_fps.as_f64().max(1.0);
        let seq_w = seq.width.max(1);
        let seq_h = seq.height.max(1);
        let seq_uuid = seq_uuid_map[&seq.id].clone();
        let seq_kid = seq_kid_map[&seq.id];
        let seq_dur = seq.computed_duration_frames().max(1);

        // Track tractors emitted in MLT order:
        // Audio tracks REVERSED (A_N .. A1), then Video tracks FORWARD (V1 .. V_M)
        struct EmittedTrackInfo {
            tractor_id: String,
            kind: TrackKind,
            hide_attr: Option<&'static str>,
            transitions: Vec<Transition>,
        }
        let mut emitted_tracks: Vec<EmittedTrackInfo> = Vec::new();
        // link_group_id -> Vec<(group_track_idx, start_frame)>
        let mut link_groups: BTreeMap<String, Vec<(usize, i64)>> = BTreeMap::new();

        // Build ordered slice of tracks: reversed audio, then forward video
        let track_refs: Vec<(&Track, TrackKind)> = seq
            .audio_tracks
            .iter()
            .rev()
            .map(|t| (t, TrackKind::Audio))
            .chain(seq.video_tracks.iter().map(|t| (t, TrackKind::Video)))
            .collect();

        for (group_track_idx, (track, kind)) in track_refs.into_iter().enumerate() {
            let pl_a_id = format!("playlist{next_playlist_idx}");
            next_playlist_idx += 1;
            let pl_b_id = format!("playlist{next_playlist_idx}");
            next_playlist_idx += 1;
            let tr_id = format!("tractor{next_tractor_idx}");
            next_tractor_idx += 1;

            let mut sorted_clips: Vec<&Clip> = track.clips.iter().collect();
            sorted_clips.sort_by_key(|c| (c.start_frame, c.end_frame));

            // Plan dual-playlist same-track mixes (`trackmodel.cpp:2150-2205`, `2773-2850`):
            // When a transition bridges two adjacent clips `i` and `i+1` on the same track,
            // alternate `i+1` onto the opposite sub-playlist (A <-> B), extend their in/out
            // handles across the overlap, and emit the mix `<transition>` inside the track tractor.
            struct TrackMixPlan<'a> {
                in_frame: i64,
                out_frame: i64,
                mix_cut: i64,
                reverse: bool,
                transition: &'a Transition,
            }

            let n_clips = sorted_clips.len();
            let mut clip_playlist: Vec<usize> = vec![0; n_clips];
            let mut clip_start_ext: Vec<i64> = sorted_clips.iter().map(|c| c.start_frame).collect();
            let mut clip_end_ext: Vec<i64> = sorted_clips.iter().map(|c| c.end_frame).collect();
            let mut clip_left_shift_seq: Vec<i64> = vec![0; n_clips];
            let mut track_mixes: Vec<TrackMixPlan<'_>> = Vec::new();
            let mut matched_transition_indices: HashSet<usize> = HashSet::new();

            if n_clips >= 2 && !track.transitions.is_empty() {
                for i in 0..(n_clips - 1) {
                    let c1 = sorted_clips[i];
                    let c2 = sorted_clips[i + 1];
                    let cut = c1.end_frame;
                    if (c2.start_frame - cut).abs() > 1 {
                        continue;
                    }
                    // Find a track transition spanning this cut
                    let found = track.transitions.iter().enumerate().find(|(tidx, tr)| {
                        !matched_transition_indices.contains(tidx)
                            && tr.start_frame < cut
                            && tr.end_frame > cut
                    });
                    let Some((tidx, tr)) = found else {
                        continue;
                    };

                    // Only apply dual-playlist overlap for normal 100% forward clips (skip speed
                    // ramps, freeze frames, and constant/reversed retimes whose source ranges
                    // or clip-relative time maps would slip out of sync when left-extended).
                    let is_retimed = |c: &Clip| {
                        let is_speed_ramp = c.speed_keyframes.len() >= 2;
                        let is_freeze =
                            c.speed_percent.abs() < 1e-4 && c.speed_keyframes.is_empty();
                        let is_const_retime = !is_speed_ramp
                            && !is_freeze
                            && ((c.speed_percent - 100.0).abs() > 0.05 || c.reversed);
                        is_speed_ramp || is_freeze || is_const_retime
                    };
                    if is_retimed(c1) || is_retimed(c2) {
                        continue;
                    }

                    let src2_fps = c2.source_fps.as_f64().max(1.0);
                    let avail_left_seq =
                        ((c2.source_in_frame.max(0) as f64) * (seq_fps_f / src2_fps)).floor()
                            as i64;
                    let gap_to_c2 = (c2.start_frame - cut).max(0);
                    let max_left = (cut - c1.start_frame - 1)
                        .max(0)
                        .min((avail_left_seq - gap_to_c2).max(0));
                    let max_right = (c2.end_frame - cut - 1).max(0);
                    let ext_left = (cut - tr.start_frame).clamp(0, max_left);
                    let ext_right = (tr.end_frame - cut).clamp(0, max_right);
                    if ext_left + ext_right <= 0 {
                        continue;
                    }

                    // Ensure extending c1 right / c2 left does not collide with an earlier clip
                    // on the same sub-playlist.
                    let pl1 = clip_playlist[i];
                    let pl2 = 1 - pl1;
                    let prev_on_pl2_end = (0..i)
                        .rev()
                        .find(|&k| clip_playlist[k] == pl2)
                        .map(|k| clip_end_ext[k])
                        .unwrap_or(0);
                    let eff_in = (cut - ext_left).max(prev_on_pl2_end);
                    let eff_left = (c2.start_frame - eff_in).max(0);
                    let mix_cut = (cut - eff_in).max(0);
                    let eff_out = cut + ext_right;
                    if eff_out <= eff_in {
                        continue;
                    }

                    clip_playlist[i + 1] = pl2;
                    clip_end_ext[i] = eff_out;
                    clip_start_ext[i + 1] = eff_in;
                    clip_left_shift_seq[i + 1] = eff_left;
                    matched_transition_indices.insert(tidx);
                    track_mixes.push(TrackMixPlan {
                        in_frame: eff_in,
                        out_frame: eff_out,
                        mix_cut,
                        reverse: pl1 == 1,
                        transition: tr,
                    });
                }
            }

            let remaining_transitions: Vec<Transition> = track
                .transitions
                .iter()
                .enumerate()
                .filter(|(tidx, _)| !matched_transition_indices.contains(tidx))
                .map(|(_, tr)| tr.clone())
                .collect();

            let mut playlist_bodies = [String::new(), String::new()];
            let mut cursors = [0i64, 0i64];
            let mut track_max_frame = 0i64;

            for (clip_idx, clip) in sorted_clips.into_iter().enumerate() {
                let pl_idx = clip_playlist[clip_idx];
                let start = clip_start_ext[clip_idx].max(cursors[pl_idx]);
                let dur = (clip_end_ext[clip_idx] - start).max(0);
                if dur <= 0 {
                    continue;
                }
                let left_shift_seq = clip_left_shift_seq[clip_idx];
                if start > cursors[pl_idx] {
                    let gap = start - cursors[pl_idx];
                    playlist_bodies[pl_idx].push_str(&format!(
                        "  <blank length=\"{}\"/>\n",
                        format_mlt_clock(gap, seq_fps)
                    ));
                }

                // Resolve producer ID for this clip
                let (producer_id, entry_in_f, entry_out_f, clip_kid) =
                    match clip.source_kind {
                        ClipSourceKind::NestedSequence
                        | ClipSourceKind::CompoundClip
                        | ClipSourceKind::MulticamClip => {
                            if let Some(target_uuid) = seq_uuid_map.get(&clip.media_id) {
                                let tin = (clip.source_in_frame - left_shift_seq).max(0);
                                let tout = (tin + dur - 1).max(tin);
                                let tkid = seq_kid_map.get(&clip.media_id).copied().unwrap_or(3);
                                (target_uuid.clone(), tin, tout, tkid)
                            } else {
                                // Fallback placeholder if nested target wasn't included
                                let pid = format!("producer{next_producer_idx}");
                                next_producer_idx += 1;
                                let kid = next_kid;
                                next_kid += 1;
                                emit_color_producer(xml, &pid, kid, &clip.name, "0x000000ff", dur, seq_fps);
                                (pid, 0, dur - 1, kid)
                            }
                        }
                        ClipSourceKind::Title => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            let td = clip.title_data.clone().unwrap_or_else(|| TitleData {
                                text: clip.name.clone(),
                                ..Default::default()
                            });
                            emit_title_producer(xml, &pid, kid, &clip.name, &td, dur, seq_w, seq_h, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::AdjustmentLayer => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            emit_color_producer(xml, &pid, kid, &clip.name, "0x00000000", dur, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            messages.push(ConversionMessage {
                                severity: Severity::Info,
                                code: "KDENLIVE_ADJUSTMENT_LAYER".into(),
                                sequence: Some(seq.name.clone()),
                                clip: Some(clip.name.clone()),
                                message: "Adjustment layer exported as transparent clip placeholder in Kdenlive.".into(),
                            });
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::SolidColor => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            let sc = clip.solid_color.unwrap_or_default();
                            let a = (sc.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                            let hex = format!(
                                "0x{:02x}{:02x}{:02x}{:02x}",
                                sc.color_rgb[0], sc.color_rgb[1], sc.color_rgb[2], a
                            );
                            emit_color_producer(xml, &pid, kid, &clip.name, &hex, dur, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::Media if clip.media_path.is_empty() => {
                            let pid = format!("producer{next_producer_idx}");
                            next_producer_idx += 1;
                            let kid = next_kid;
                            next_kid += 1;
                            emit_color_producer(xml, &pid, kid, &clip.name, "0x000000ff", dur, seq_fps);
                            extra_bin_producers.push((pid.clone(), dur));
                            (pid, 0, dur - 1, kid)
                        }
                        ClipSourceKind::Media => {
                            let pkey = clip.media_path.to_ascii_lowercase();
                            let bidx = bin_asset_idx_by_path
                                .get(&pkey)
                                .copied()
                                .or_else(|| bin_asset_idx_by_id.get(&clip.media_id).copied());
                            let (kid, cuuid, asset_dur, asset_audio_ch, asset_kind) =
                                if let Some(bi) = bidx {
                                    let b = &bin_assets[bi];
                                    (
                                        b.kdenlive_id,
                                        b.control_uuid.clone(),
                                        b.duration_frames,
                                        b.audio_channels,
                                        b.media_kind,
                                    )
                                } else {
                                    let k = next_kid;
                                    next_kid += 1;
                                    (
                                        k,
                                        format!("{{{}}}", Uuid::new_v4()),
                                        clip.source_out_frame.max(dur).max(250),
                                        2,
                                        clip.media_kind,
                                    )
                                };

                            let matched_asset = asset_by_id
                                .get(clip.media_id.as_str())
                                .copied()
                                .or_else(|| asset_by_path.get(&pkey).copied());
                            let src_fps = clip.source_fps;
                            let fps_scale = seq_fps_f / src_fps.as_f64().max(1.0);
                            let in_seq_f = (((clip.source_in_frame.max(0) as f64) * fps_scale)
                                .round() as i64)
                                .saturating_sub(left_shift_seq)
                                .max(0);
                            let out_seq_f =
                                ((clip.source_out_frame.max(clip.source_in_frame.max(0)) as f64)
                                    * fps_scale)
                                    .round() as i64;
                            let is_freeze = clip.speed_percent.abs() < 1e-4
                                && clip.speed_keyframes.is_empty();
                            let is_speed_ramp = clip.speed_keyframes.len() >= 2;
                            let is_const_retime = !is_speed_ramp
                                && !is_freeze
                                && ((clip.speed_percent - 100.0).abs() > 0.05 || clip.reversed);

                            let asset_dur_seq =
                                ((asset_dur as f64) * fps_scale).round().max(1.0) as i64;
                            if is_speed_ramp || is_freeze {
                                // Emit <chain> with <link> timeremap
                                let cid = format!("chain{next_chain_idx}");
                                next_chain_idx += 1;
                                let lid = format!("link{next_link_idx}");
                                next_link_idx += 1;
                                let time_map = if is_freeze {
                                    let hold_sec = clip.source_in_frame.max(0) as f64
                                        / src_fps.as_f64().max(1.0);
                                    let dur_clock = format_mlt_clock(dur, seq_fps);
                                    format!("00:00:00.000={hold_sec:.6};{dur_clock}={hold_sec:.6}")
                                } else {
                                    clip.speed_keyframes
                                        .iter()
                                        .map(|k| {
                                            let t_f = (k.timeline_sec * seq_fps_f).round() as i64;
                                            format!(
                                                "{}={:.6}",
                                                format_mlt_clock(t_f, seq_fps),
                                                k.source_sec.max(0.0)
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join(";")
                                };
                                let img_mode = match clip.retime_interpolation {
                                    RetimeInterpolation::FrameBlending => "blend",
                                    _ => "nearest",
                                };
                                let pitch_flag = if clip.maintain_audio_pitch.unwrap_or(false) {
                                    "1"
                                } else {
                                    "0"
                                };
                                let chain_dur = dur.max(asset_dur_seq);
                                emit_media_chain(
                                    xml,
                                    &cid,
                                    kid,
                                    &cuuid,
                                    &clip.media_path,
                                    chain_dur,
                                    seq_fps,
                                    kind,
                                    clip.enabled,
                                    clip.audio_channel,
                                    asset_audio_ch,
                                    asset_kind,
                                    matched_asset,
                                    Some((&lid, &time_map, img_mode, pitch_flag)),
                                );
                                (cid, 0, dur - 1, kid)
                            } else if is_const_retime {
                                // Emit <producer> with mlt_service="timewarp"
                                let pid = format!("producer{next_producer_idx}");
                                next_producer_idx += 1;
                                let mut spd = clip.speed_percent / 100.0;
                                if clip.reversed && spd > 0.0 {
                                    spd = -spd;
                                }
                                let abs_spd = spd.abs().max(0.01);
                                let warped_in = if spd > 0.0 {
                                    (in_seq_f as f64 / abs_spd).round() as i64
                                } else {
                                    ((asset_dur_seq.saturating_sub(out_seq_f)).max(0) as f64
                                        / abs_spd)
                                        .round() as i64
                                };
                                let warped_out = (warped_in + dur - 1).max(warped_in);
                                let warped_len = ((asset_dur_seq as f64 / abs_spd).ceil() as i64)
                                    .max(warped_out + 1)
                                    .max(1);
                                emit_timewarp_producer(
                                    xml,
                                    &pid,
                                    kid,
                                    &cuuid,
                                    &clip.media_path,
                                    spd,
                                    clip.maintain_audio_pitch.unwrap_or(false),
                                    warped_len,
                                    seq_fps,
                                    kind,
                                    clip.enabled,
                                    clip.audio_channel,
                                    asset_kind,
                                    matched_asset,
                                );
                                (pid, warped_in, warped_out, kid)
                            } else {
                                // Normal 100% media <chain>
                                let cid = format!("chain{next_chain_idx}");
                                next_chain_idx += 1;
                                let tout = (in_seq_f + dur - 1).max(in_seq_f);
                                let chain_dur = asset_dur_seq.max(tout + 1);
                                emit_media_chain(
                                    xml,
                                    &cid,
                                    kid,
                                    &cuuid,
                                    &clip.media_path,
                                    chain_dur,
                                    seq_fps,
                                    kind,
                                    clip.enabled,
                                    clip.audio_channel,
                                    asset_audio_ch,
                                    asset_kind,
                                    matched_asset,
                                    None,
                                );
                                (cid, in_seq_f, tout, kid)
                            }
                        }
                    };

                // Record link group membership
                if let Some(gid) = &clip.link_group_id {
                    link_groups
                        .entry(gid.clone())
                        .or_default()
                        .push((group_track_idx, start));
                }

                // Emit <entry> + clip-level filters
                let in_clock = format_mlt_clock(entry_in_f, seq_fps);
                let out_clock = format_mlt_clock(entry_out_f, seq_fps);
                playlist_bodies[pl_idx].push_str(&format!(
                    "  <entry in=\"{in_clock}\" out=\"{out_clock}\" producer=\"{}\">\n",
                    xml_escape(&producer_id)
                ));
                playlist_bodies[pl_idx].push_str(&format!(
                    "   <property name=\"kdenlive:id\">{clip_kid}</property>\n"
                ));
                if !clip.enabled {
                    playlist_bodies[pl_idx]
                        .push_str("   <property name=\"kdenlive:disabled\">1</property>\n");
                }

                let filter_origin_in_f = entry_in_f.saturating_add(left_shift_seq);
                total_grades += emit_clip_filters(
                    &mut playlist_bodies[pl_idx],
                    clip,
                    kind,
                    entry_in_f,
                    entry_out_f,
                    filter_origin_in_f,
                    dur,
                    seq_w,
                    seq_h,
                    seq_fps,
                    options.include_lumetri_grades,
                    &mut next_filter_idx,
                );

                playlist_bodies[pl_idx].push_str("  </entry>\n");

                cursors[pl_idx] = start + dur;
                track_max_frame = track_max_frame.max(cursors[pl_idx]);

                match kind {
                    TrackKind::Video => total_v_clips += 1,
                    TrackKind::Audio => total_a_clips += 1,
                }
            }

            // Emit Playlist A & Playlist B
            xml.push_str(&format!(" <playlist id=\"{pl_a_id}\">\n"));
            if kind == TrackKind::Audio {
                xml.push_str("  <property name=\"kdenlive:audio_track\">1</property>\n");
            }
            xml.push_str(&playlist_bodies[0]);
            xml.push_str(" </playlist>\n");

            if playlist_bodies[1].is_empty() && kind != TrackKind::Audio {
                xml.push_str(&format!(" <playlist id=\"{pl_b_id}\"/>\n"));
            } else {
                xml.push_str(&format!(" <playlist id=\"{pl_b_id}\">\n"));
                if kind == TrackKind::Audio {
                    xml.push_str("  <property name=\"kdenlive:audio_track\">1</property>\n");
                }
                xml.push_str(&playlist_bodies[1]);
                xml.push_str(" </playlist>\n");
            }

            // Emit Track Tractor
            let track_out_attr = if track_max_frame > 0 {
                format!(
                    " out=\"{}\"",
                    format_mlt_clock(track_max_frame - 1, seq_fps)
                )
            } else {
                String::new()
            };
            xml.push_str(&format!(
                " <tractor id=\"{tr_id}\" in=\"00:00:00.000\"{track_out_attr}>\n"
            ));
            if kind == TrackKind::Audio {
                xml.push_str("  <property name=\"kdenlive:audio_track\">1</property>\n");
            }
            if !track.name.is_empty() {
                xml.push_str(&format!(
                    "  <property name=\"kdenlive:track_name\">{}</property>\n",
                    xml_escape(&track.name)
                ));
            }
            if track.locked {
                xml.push_str("  <property name=\"kdenlive:locked_track\">1</property>\n");
            }
            xml.push_str("  <property name=\"kdenlive:trackheight\">57</property>\n");
            xml.push_str("  <property name=\"kdenlive:timeline_active\">1</property>\n");
            let inner_hide = if kind == TrackKind::Audio {
                "video"
            } else {
                "audio"
            };
            xml.push_str(&format!(
                "  <track hide=\"{inner_hide}\" producer=\"{pl_a_id}\"/>\n"
            ));
            xml.push_str(&format!(
                "  <track hide=\"{inner_hide}\" producer=\"{pl_b_id}\"/>\n"
            ));

            // Emit native Kdenlive same-track mix transitions inside this track tractor
            for mix in &track_mixes {
                emit_same_track_mix_transition(
                    xml,
                    mix.transition,
                    kind,
                    mix.in_frame,
                    mix.out_frame,
                    mix.mix_cut,
                    mix.reverse,
                    seq_fps,
                    &mut next_transition_idx,
                );
            }

            if kind == TrackKind::Audio {
                let f_vol = format!("filter{next_filter_idx}");
                next_filter_idx += 1;
                let f_pan = format!("filter{next_filter_idx}");
                next_filter_idx += 1;
                let f_lvl = format!("filter{next_filter_idx}");
                next_filter_idx += 1;
                let vol_has_gain = track.volume_db.is_finite() && track.volume_db.abs() > 1e-3;
                let vol_level_prop = if vol_has_gain {
                    format!(
                        "   <property name=\"level\">{:.6}</property>\n",
                        track.volume_db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0)
                    )
                } else {
                    String::new()
                };
                let vol_disable = if vol_has_gain { 0 } else { 1 };
                let pan_active = track.pan.is_finite() && track.pan.abs() > 1e-3;
                let pan_start = ((track.pan.clamp(-100.0, 100.0) + 100.0) / 200.0).clamp(0.0, 1.0);
                let pan_disable = if pan_active { 0 } else { 1 };
                xml.push_str(&format!(
                    "  <filter id=\"{f_vol}\">\n\
                     \x20  <property name=\"window\">75</property>\n\
                     \x20  <property name=\"max_gain\">20dB</property>\n\
                     {vol_level_prop}\
                     \x20  <property name=\"channel_mask\">-1</property>\n\
                     \x20  <property name=\"mlt_service\">volume</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"disable\">{vol_disable}</property>\n\
                     \x20 </filter>\n\
                     \x20 <filter id=\"{f_pan}\">\n\
                     \x20  <property name=\"channel\">-1</property>\n\
                     \x20  <property name=\"mlt_service\">panner</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"start\">{pan_start:.6}</property>\n\
                     \x20  <property name=\"disable\">{pan_disable}</property>\n\
                     \x20 </filter>\n\
                     \x20 <filter id=\"{f_lvl}\">\n\
                     \x20  <property name=\"iec_scale\">0</property>\n\
                     \x20  <property name=\"prefix\">meta.media.audio_level.</property>\n\
                     \x20  <property name=\"mlt_service\">audiolevel</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"dbpeak\">1</property>\n\
                     \x20  <property name=\"disable\">1</property>\n\
                     \x20 </filter>\n"
                ));
            }
            xml.push_str(" </tractor>\n");

            let hide_attr = match kind {
                TrackKind::Audio if track.muted => Some("audio"),
                TrackKind::Video if !track.enabled => Some("video"),
                _ => None,
            };
            emitted_tracks.push(EmittedTrackInfo {
                tractor_id: tr_id,
                kind,
                hide_attr,
                transitions: remaining_transitions,
            });
        }

        // ── Emit Sequence Tractor ────────────────────────────────────────────
        let seq_out_clock = format_mlt_clock((seq_dur - 1).max(0), seq_fps);
        let seq_dur_clock = format_mlt_clock(seq_dur, seq_fps);
        xml.push_str(&format!(
            " <tractor id=\"{}\" in=\"00:00:00.000\" out=\"{seq_out_clock}\">\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:uuid\">{}</property>\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:clipname\">{}</property>\n",
            xml_escape(&seq.name)
        ));
        xml.push_str("  <property name=\"kdenlive:sequenceproperties.hasAudio\">1</property>\n");
        xml.push_str("  <property name=\"kdenlive:sequenceproperties.hasVideo\">1</property>\n");
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.tracksCount\">{}</property>\n",
            emitted_tracks.len()
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.documentuuid\">{}</property>\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:control_uuid\">{}</property>\n",
            xml_escape(&seq_uuid)
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:duration\">{seq_dur_clock}</property>\n"
        ));
        xml.push_str(&format!(
            "  <property name=\"kdenlive:maxduration\">{seq_dur}</property>\n"
        ));
        xml.push_str("  <property name=\"kdenlive:producer_type\">17</property>\n");
        xml.push_str(&format!(
            "  <property name=\"kdenlive:id\">{seq_kid}</property>\n"
        ));
        xml.push_str("  <property name=\"kdenlive:clip_type\">0</property>\n");
        xml.push_str("  <property name=\"kdenlive:folderid\">2</property>\n");
        if let (Some(zi), Some(zo)) = (seq.mark_in, seq.mark_out)
            && zo > zi
        {
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.zonein\">{zi}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.zoneout\">{zo}</property>\n"
            ));
        }

        // Groups JSON
        let groups_json = build_groups_json(&link_groups);
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.groups\">{}</property>\n",
            xml_escape(&groups_json)
        ));

        // Guides (sequence markers, including ranged duration in frames per MarkerListModel::toJson)
        let guides_json = if options.include_markers {
            let mut marker_entries = Vec::new();
            for m in &seq.markers {
                marker_entries.push(serde_json::json!({
                    "comment": if !m.comment.is_empty() { &m.comment } else { &m.name },
                    "pos": m.frame.max(0),
                    "duration": if m.duration_frames > 1 { m.duration_frames } else { 0 },
                    "type": marker_color_to_category_index(&m.color),
                }));
                total_markers += 1;
            }
            serde_json::to_string_pretty(&marker_entries).unwrap_or_else(|_| "[]".to_string())
        } else {
            "[]".to_string()
        };
        xml.push_str(&format!(
            "  <property name=\"kdenlive:sequenceproperties.guides\">{}</property>\n",
            xml_escape(&guides_json)
        ));

        // Subtitles sidecars (`.ass`) — emit ALL non-empty subtitle tracks into `subtitlesList`
        let mut subtitle_filter_filename: Option<String> = None;
        let non_empty_sub_tracks: Vec<&SubtitleTrack> = seq
            .subtitle_tracks
            .iter()
            .filter(|t| !t.cues.is_empty())
            .collect();
        if !non_empty_sub_tracks.is_empty() {
            let base_name = output_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("project.kdenlive");
            let mut sub_list_entries = Vec::with_capacity(non_empty_sub_tracks.len());
            for (sub_idx, sub_track) in non_empty_sub_tracks.iter().enumerate() {
                let ass_filename = if seq_order_idx == 0 && sub_idx == 0 {
                    format!("{base_name}.ass")
                } else if seq_order_idx == 0 {
                    format!("{base_name}.track{}.ass", sub_idx + 1)
                } else if sub_idx == 0 {
                    format!("{base_name}.{}.ass", seq_order_idx + 1)
                } else {
                    format!("{base_name}.{}.track{}.ass", seq_order_idx + 1, sub_idx + 1)
                };
                let ass_path = output_path
                    .parent()
                    .map(|p| p.join(&ass_filename))
                    .unwrap_or_else(|| std::path::PathBuf::from(&ass_filename));
                let ass_content = render_ass_subtitles(sub_track, seq_w, seq_h, seq_fps);
                companion_subtitle_files.push((ass_path.clone(), ass_content));
                if sub_idx == 0 {
                    subtitle_filter_filename = Some(ass_filename.clone());
                }
                sub_list_entries.push(serde_json::json!({
                    "file": ass_path.to_string_lossy(),
                    "id": sub_idx,
                    "name": sub_track.name,
                }));
            }
            let sub_list_str = serde_json::to_string_pretty(&sub_list_entries)
                .unwrap_or_else(|_| "[]".to_string());
            let first_enabled = non_empty_sub_tracks[0].enabled;
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.hidesubtitle\">{}</property>\n",
                if first_enabled { 0 } else { 1 }
            ));
            xml.push_str(&format!(
                "  <property name=\"kdenlive:sequenceproperties.subtitlesList\">{}</property>\n",
                xml_escape(&sub_list_str)
            ));
        }

        // Sequence <track> references: track 0 = producer0 (black_track), 1..=N = track tractors
        xml.push_str("  <track producer=\"producer0\"/>\n");
        for et in &emitted_tracks {
            if let Some(hide) = et.hide_attr {
                xml.push_str(&format!(
                    "  <track hide=\"{hide}\" producer=\"{}\"/>\n",
                    et.tractor_id
                ));
            } else {
                xml.push_str(&format!("  <track producer=\"{}\"/>\n", et.tractor_id));
            }
        }

        // Internal transitions + any unmatched standalone video transitions (e.g. head/tail dissolves)
        let mut prev_video_track_idx = 0usize;
        for (i, et) in emitted_tracks.iter().enumerate() {
            let b_track = i + 1;
            let a_track_for_video = if et.kind == TrackKind::Video {
                let lower = prev_video_track_idx;
                prev_video_track_idx = b_track;
                lower
            } else {
                0
            };
            // Only emit unmatched video transitions on the sequence tractor (audio `mix` is
            // track-tractor only per Kdenlive's `meltBuilder.cpp:321`).
            if et.kind == TrackKind::Video {
                for tr in &et.transitions {
                    let start = tr.start_frame.max(0);
                    let end_incl = (tr.end_frame - 1).max(start);
                    let tid = format!("transition{next_transition_idx}");
                    next_transition_idx += 1;
                    let (svc, kid) = map_transition_to_kdenlive_service(tr);
                    xml.push_str(&format!(
                        "  <transition id=\"{tid}\" in=\"{}\" out=\"{}\">\n\
                         \x20  <property name=\"a_track\">{a_track_for_video}</property>\n\
                         \x20  <property name=\"b_track\">{b_track}</property>\n\
                         \x20  <property name=\"mlt_service\">{svc}</property>\n\
                         \x20  <property name=\"kdenlive_id\">{kid}</property>\n\
                         \x20 </transition>\n",
                        format_mlt_clock(start, seq_fps),
                        format_mlt_clock(end_incl, seq_fps),
                    ));
                }
            }

            // Emit Kdenlive internal track mix / compositing transition
            let tid = format!("transition{next_transition_idx}");
            next_transition_idx += 1;
            if et.kind == TrackKind::Audio {
                xml.push_str(&format!(
                    "  <transition id=\"{tid}\">\n\
                     \x20  <property name=\"a_track\">0</property>\n\
                     \x20  <property name=\"b_track\">{b_track}</property>\n\
                     \x20  <property name=\"mlt_service\">mix</property>\n\
                     \x20  <property name=\"kdenlive_id\">mix</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"always_active\">1</property>\n\
                     \x20  <property name=\"accepts_blanks\">1</property>\n\
                     \x20  <property name=\"sum\">1</property>\n\
                     \x20 </transition>\n"
                ));
            } else {
                xml.push_str(&format!(
                    "  <transition id=\"{tid}\">\n\
                     \x20  <property name=\"a_track\">0</property>\n\
                     \x20  <property name=\"b_track\">{b_track}</property>\n\
                     \x20  <property name=\"compositing\">0</property>\n\
                     \x20  <property name=\"distort\">0</property>\n\
                     \x20  <property name=\"rotate_center\">0</property>\n\
                     \x20  <property name=\"mlt_service\">qtblend</property>\n\
                     \x20  <property name=\"kdenlive_id\">qtblend</property>\n\
                     \x20  <property name=\"internal_added\">237</property>\n\
                     \x20  <property name=\"always_active\">1</property>\n\
                     \x20 </transition>\n"
                ));
            }
        }

        // Internal master volume/panner + optional subtitle filter
        let mf_vol = format!("filter{next_filter_idx}");
        next_filter_idx += 1;
        let mf_pan = format!("filter{next_filter_idx}");
        next_filter_idx += 1;
        xml.push_str(&format!(
            "  <filter id=\"{mf_vol}\">\n\
             \x20  <property name=\"window\">75</property>\n\
             \x20  <property name=\"max_gain\">20dB</property>\n\
             \x20  <property name=\"channel_mask\">-1</property>\n\
             \x20  <property name=\"mlt_service\">volume</property>\n\
             \x20  <property name=\"internal_added\">237</property>\n\
             \x20  <property name=\"disable\">1</property>\n\
             \x20 </filter>\n\
             \x20 <filter id=\"{mf_pan}\">\n\
             \x20  <property name=\"channel\">-1</property>\n\
             \x20  <property name=\"mlt_service\">panner</property>\n\
             \x20  <property name=\"internal_added\">237</property>\n\
             \x20  <property name=\"start\">0.5</property>\n\
             \x20  <property name=\"disable\">1</property>\n\
             \x20 </filter>\n"
        ));

        if let Some(sub_fname) = subtitle_filter_filename {
            let sf_id = format!("filter{next_filter_idx}");
            next_filter_idx += 1;
            xml.push_str(&format!(
                "  <filter id=\"{sf_id}\">\n\
                 \x20  <property name=\"mlt_service\">avfilter.subtitles</property>\n\
                 \x20  <property name=\"av.alpha\">1</property>\n\
                 \x20  <property name=\"internal_added\">237</property>\n\
                 \x20  <property name=\"av.filename\">{}</property>\n\
                 \x20 </filter>\n",
                xml_escape(&sub_fname)
            ));
        }

        xml.push_str(" </tractor>\n");
    }

    *next_kid_ref = next_kid;
    *next_chain_idx_ref = next_chain_idx;
    *next_producer_idx_ref = next_producer_idx;
    *next_playlist_idx_ref = next_playlist_idx;
    *next_tractor_idx_ref = next_tractor_idx;
    *next_filter_idx_ref = next_filter_idx;
    *next_transition_idx_ref = next_transition_idx;
    *next_link_idx_ref = next_link_idx;
    *total_v_clips_ref = total_v_clips;
    *total_a_clips_ref = total_a_clips;
    *total_markers_ref = total_markers;
    *total_grades_ref = total_grades;
}
