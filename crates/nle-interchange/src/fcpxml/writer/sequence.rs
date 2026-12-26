use super::WriteStats;
use super::audio::{TransitionChannels, write_marker_element, write_transition_element};
use super::clips::{write_caption_element, write_clip_element};
use super::resources::{ResourceRegistry, asset_key, fcpxml_tc_format};
use crate::fcpxml::time::{FcpTime, xml_escape};
use nle_core::{
    Clip, ClipSourceKind, ConversionOptions, Marker, Sequence, SubtitleCue, SubtitleTrack,
    Transition,
};
use std::collections::{HashMap, HashSet};

pub(super) struct SpineSlot<'a> {
    pub(super) start_frame: i64,
    pub(super) end_frame: i64,
    /// Anchor item's local `start` time (used to compute connected clip & marker offsets).
    pub(super) local_start: FcpTime,
    pub(super) kind: SpineSlotKind<'a>,
    pub(super) connected: Vec<ConnectedItem<'a>>,
    pub(super) captions: Vec<ConnectedCaption<'a>>,
    pub(super) markers: Vec<&'a Marker>,
}

pub(super) struct ConnectedCaption<'a> {
    pub(super) lane: i32,
    pub(super) track: &'a SubtitleTrack,
    pub(super) cue: &'a SubtitleCue,
}

#[derive(Clone, Copy)]
pub(super) struct EmbeddedAudioChannel<'a> {
    pub(super) clip: &'a Clip,
    pub(super) track_channels: u32,
    pub(super) track_name: &'a str,
    pub(super) bus_name: Option<&'a str>,
}

pub(super) enum SpineSlotKind<'a> {
    Gap,
    Clip {
        clip: &'a Clip,
        has_embedded_audio: bool,
        embedded_audio: Vec<EmbeddedAudioChannel<'a>>,
    },
}

pub(super) struct ConnectedItem<'a> {
    pub(super) lane: i32,
    pub(super) clip: &'a Clip,
    pub(super) is_audio_only: bool,
    pub(super) audio_track_channels: u32,
    pub(super) has_embedded_audio: bool,
    pub(super) embedded_audio: Vec<EmbeddedAudioChannel<'a>>,
}

pub(super) fn write_multicam_media_resource(
    seq: &Sequence,
    mid: &str,
    res: &ResourceRegistry<'_>,
    options: &ConversionOptions,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let fmt_id = res.format_id_for(seq.width, seq.height, seq.frame_rate);
    let tc_start = FcpTime::from_frames(seq.start_tc_frame.max(0), seq.frame_rate);
    let tc_format = fcpxml_tc_format(seq.frame_rate);
    xml.push_str(&format!(
        "    <media id=\"{mid}\" name=\"{}\">\n",
        xml_escape(&seq.name)
    ));
    xml.push_str(&format!(
        "      <multicam format=\"{fmt_id}\" tcStart=\"{}\" tcFormat=\"{tc_format}\">\n",
        tc_start.to_fcpxml_string()
    ));

    let angles = res.multicam_angles.get(&seq.id);
    for (idx, vtrack) in seq.video_tracks.iter().enumerate() {
        let (angle_name, angle_id) = angles
            .and_then(|a| a.get(idx))
            .map(|(n, id)| (n.as_str(), id.as_str()))
            .unwrap_or((vtrack.name.as_str(), "angle-1"));
        xml.push_str(&format!(
            "        <mc-angle name=\"{}\" angleID=\"{angle_id}\">\n",
            xml_escape(angle_name)
        ));
        let mut sorted: Vec<&Clip> = vtrack.clips.iter().collect();
        sorted.sort_by_key(|c| c.start_frame);
        let mut cursor = 0i64;
        for clip in sorted {
            if clip.start_frame > cursor {
                let gap_off = tc_start + FcpTime::from_frames(cursor, seq.frame_rate);
                let gap_dur = FcpTime::from_frames(clip.start_frame - cursor, seq.frame_rate);
                xml.push_str(&format!(
                    "          <gap name=\"Gap\" offset=\"{}\" duration=\"{}\"/>\n",
                    gap_off.to_fcpxml_string(),
                    gap_dur.to_fcpxml_string()
                ));
            }
            let off = tc_start + FcpTime::from_frames(clip.start_frame.max(0), seq.frame_rate);
            write_clip_element(
                clip,
                off,
                None,
                false,
                0,
                true,
                &[],
                seq,
                res,
                options,
                &[],
                &[],
                &[],
                10,
                xml,
                stats,
            );
            cursor = clip.end_frame.max(cursor);
        }
        xml.push_str("        </mc-angle>\n");
    }

    xml.push_str("      </multicam>\n");
    xml.push_str("    </media>\n");
}

pub(super) fn write_sequence_element(
    seq: &Sequence,
    res: &ResourceRegistry<'_>,
    options: &ConversionOptions,
    indent: usize,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let pad = " ".repeat(indent);
    let fmt_id = res.format_id_for(seq.width, seq.height, seq.frame_rate);
    let total_dur = seq.computed_duration_frames().max(1);
    let dur_str = FcpTime::from_frames(total_dur, seq.frame_rate).to_fcpxml_string();
    let tc_start = FcpTime::from_frames(seq.start_tc_frame.max(0), seq.frame_rate);
    let tc_start_str = tc_start.to_fcpxml_string();
    let tc_format = fcpxml_tc_format(seq.frame_rate);

    xml.push_str(&format!(
        "{pad}<sequence format=\"{fmt_id}\" duration=\"{dur_str}\" tcStart=\"{tc_start_str}\" tcFormat=\"{tc_format}\" audioLayout=\"stereo\" audioRate=\"48k\">\n"
    ));
    xml.push_str(&format!("{pad}  <spine>\n"));

    // Match video clips to paired in-sync audio clips so embedded audio stays natively attached
    // to the video <asset-clip> on the magnetic timeline (using audioStart/audioDuration +
    // per-channel <audio-channel-source> for J/L-cuts, disabled channels, and per-channel
    // volume/fades) instead of detaching onto separate <audio> lanes.
    let mut embedded_audio_ids: HashSet<(usize, usize)> = HashSet::new();
    let mut video_embedded_audio: HashMap<(usize, usize), Vec<EmbeddedAudioChannel<'_>>> =
        HashMap::new();

    for (vt_idx, vtrack) in seq.video_tracks.iter().enumerate() {
        for (vc_idx, vclip) in vtrack.clips.iter().enumerate() {
            if !matches!(
                vclip.source_kind,
                ClipSourceKind::Media
                    | ClipSourceKind::CompoundClip
                    | ClipSourceKind::MulticamClip
                    | ClipSourceKind::NestedSequence
            ) {
                continue;
            }
            type MatchedAudioClip<'a> = (usize, usize, &'a Clip, u32, &'a str, Option<&'a str>);
            let mut matching_audio: Vec<MatchedAudioClip<'_>> = Vec::new();
            let mut claimed_channels: HashSet<u32> = HashSet::new();
            let speed = if vclip.speed_percent.abs() > 1e-3 {
                vclip.speed_percent / 100.0
            } else {
                1.0
            };
            let sync_tol_sec = (2.0 / seq.frame_rate.as_f64().max(1.0))
                .max(2.0 / vclip.source_fps.as_f64().max(1.0));
            let bus_names: HashMap<&str, &str> = seq
                .audio_buses
                .iter()
                .map(|b| (b.id.as_str(), b.name.as_str()))
                .collect();

            for (at_idx, atrack) in seq.audio_tracks.iter().enumerate() {
                let tr_bus_name = atrack
                    .output_bus_id
                    .as_deref()
                    .and_then(|id| bus_names.get(id).copied());
                for (ac_idx, aclip) in atrack.clips.iter().enumerate() {
                    if embedded_audio_ids.contains(&(at_idx, ac_idx)) {
                        continue;
                    }
                    let same_link =
                        vclip.link_group_id.is_some() && vclip.link_group_id == aclip.link_group_id;
                    let same_media = vclip.source_kind == aclip.source_kind
                        && ((vclip.source_kind == ClipSourceKind::Media
                            && asset_key(&vclip.media_path, &vclip.name)
                                == asset_key(&aclip.media_path, &aclip.name))
                            || (vclip.source_kind.is_nested_container()
                                && vclip.media_id == aclip.media_id));
                    if !same_media {
                        continue;
                    }
                    let same_speed = (vclip.speed_percent - aclip.speed_percent).abs() < 0.01
                        && vclip.reversed == aclip.reversed
                        && vclip.speed_keyframes.len() == aclip.speed_keyframes.len();
                    if !same_speed {
                        continue;
                    }

                    let can_attach = if vclip.source_kind == ClipSourceKind::Media {
                        let overlaps_video = aclip.start_frame < vclip.end_frame
                            && aclip.end_frame > vclip.start_frame;
                        if !same_link && !overlaps_video {
                            false
                        } else {
                            let tl_delta_sec = (aclip.start_frame - vclip.start_frame) as f64
                                / seq.frame_rate.as_f64().max(1.0);
                            let v_src_sec =
                                vclip.source_in_frame as f64 / vclip.source_fps.as_f64().max(1.0);
                            let a_src_sec =
                                aclip.source_in_frame as f64 / aclip.source_fps.as_f64().max(1.0);
                            let in_sync =
                                ((a_src_sec - v_src_sec) - tl_delta_sec * speed).abs() <= sync_tol_sec;
                            in_sync
                                && (same_link
                                    || vclip.link_group_id.is_none()
                                    || aclip.link_group_id.is_none())
                        }
                    } else {
                        // Nested containers (<ref-clip>/<mc-clip>): require matching clip bounds
                        vclip.start_frame == aclip.start_frame
                            && vclip.end_frame == aclip.end_frame
                            && vclip.source_in_frame == aclip.source_in_frame
                            && (same_link || vclip.link_group_id.is_none())
                    };

                    if can_attach {
                        let ch = aclip.audio_channel.max(1);
                        if claimed_channels.insert(ch) {
                            matching_audio.push((
                                at_idx,
                                ac_idx,
                                aclip,
                                atrack.audio_channels.max(1),
                                atrack.name.as_str(),
                                tr_bus_name,
                            ));
                        }
                    }
                }
            }
            if !matching_audio.is_empty() {
                matching_audio.sort_by_key(|(_, _, c, _, _, _)| c.audio_channel.max(1));
                let mut channels = Vec::with_capacity(matching_audio.len());
                for (at_idx, ac_idx, aclip, track_channels, track_name, bus_name) in matching_audio
                {
                    embedded_audio_ids.insert((at_idx, ac_idx));
                    stats.audio_clips_converted += 1;
                    channels.push(EmbeddedAudioChannel {
                        clip: aclip,
                        track_channels,
                        track_name,
                        bus_name,
                    });
                }
                video_embedded_audio.insert((vt_idx, vc_idx), channels);
            }
        }
    }

    // Build primary spine slots from V1 + gaps covering [0, total_dur]
    let mut slots: Vec<SpineSlot<'_>> = Vec::new();
    let mut cursor = 0i64;
    if let Some(v1) = seq.video_tracks.first() {
        let mut indexed: Vec<(usize, &Clip)> = v1.clips.iter().enumerate().collect();
        indexed.sort_by_key(|(_, c)| c.start_frame);

        for (vc_idx, clip) in indexed {
            let clip_start = clip.start_frame.max(0);
            let clip_end = clip.end_frame.max(clip_start + 1);
            if clip_start > cursor {
                slots.push(SpineSlot {
                    start_frame: cursor,
                    end_frame: clip_start,
                    local_start: FcpTime::ZERO,
                    kind: SpineSlotKind::Gap,
                    connected: Vec::new(),
                    captions: Vec::new(),
                    markers: Vec::new(),
                });
            }
            let local_start = clip_local_start_time(clip, res);
            let emb_audio = video_embedded_audio
                .remove(&(0, vc_idx))
                .unwrap_or_default();
            slots.push(SpineSlot {
                start_frame: clip_start,
                end_frame: clip_end,
                local_start,
                kind: SpineSlotKind::Clip {
                    clip,
                    has_embedded_audio: !emb_audio.is_empty(),
                    embedded_audio: emb_audio,
                },
                connected: Vec::new(),
                captions: Vec::new(),
                markers: Vec::new(),
            });
            cursor = clip_end.max(cursor);
            stats.video_clips_converted += 1;
        }
    }
    if cursor < total_dur || slots.is_empty() {
        slots.push(SpineSlot {
            start_frame: cursor,
            end_frame: total_dur.max(cursor + 1),
            local_start: FcpTime::ZERO,
            kind: SpineSlotKind::Gap,
            connected: Vec::new(),
            captions: Vec::new(),
            markers: Vec::new(),
        });
    }

    // Anchor V2+ clips onto positive lanes (lane = vt_idx)
    for (vt_idx, vtrack) in seq.video_tracks.iter().enumerate().skip(1) {
        let lane = vt_idx as i32;
        for (vc_idx, clip) in vtrack.clips.iter().enumerate() {
            let slot_idx = find_anchor_slot(&slots, clip.start_frame.max(0));
            let emb_audio = video_embedded_audio
                .remove(&(vt_idx, vc_idx))
                .unwrap_or_default();
            slots[slot_idx].connected.push(ConnectedItem {
                lane,
                clip,
                is_audio_only: false,
                audio_track_channels: 0,
                has_embedded_audio: !emb_audio.is_empty(),
                embedded_audio: emb_audio,
            });
            stats.video_clips_converted += 1;
        }
    }

    // Anchor remaining (non-embedded) audio clips onto negative lanes (lane = -(at_idx + 1))
    for (at_idx, atrack) in seq.audio_tracks.iter().enumerate() {
        let lane = -((at_idx as i32) + 1);
        for (ac_idx, clip) in atrack.clips.iter().enumerate() {
            if embedded_audio_ids.contains(&(at_idx, ac_idx)) {
                continue;
            }
            let slot_idx = find_anchor_slot(&slots, clip.start_frame.max(0));
            slots[slot_idx].connected.push(ConnectedItem {
                lane,
                clip,
                is_audio_only: true,
                audio_track_channels: atrack.audio_channels,
                has_embedded_audio: true,
                embedded_audio: Vec::new(),
            });
            stats.audio_clips_converted += 1;
        }
    }

    // Anchor subtitle / caption cues onto high positive lanes above video tracks
    let caption_base_lane = (seq.video_tracks.len().max(1) as i32) + 1;
    for (st_idx, strack) in seq.subtitle_tracks.iter().enumerate() {
        let lane = caption_base_lane + (st_idx as i32);
        for cue in &strack.cues {
            if cue.duration_frames() <= 0 || cue.text.trim().is_empty() {
                continue;
            }
            let slot_idx = find_anchor_slot(&slots, cue.start_frame.max(0));
            slots[slot_idx].captions.push(ConnectedCaption {
                lane,
                track: strack,
                cue,
            });
        }
    }

    // Anchor sequence markers onto overlapping primary spine slots
    if options.include_markers {
        for m in &seq.markers {
            let slot_idx = find_anchor_slot(&slots, m.frame.max(0));
            slots[slot_idx].markers.push(m);
        }
    }

    // Drop an empty trailing gap when connected clips/audio extend past V1's last clip —
    // in Final Cut Pro connected items can overhang the end of the primary spine without
    // a trailing <gap> (and an extraneous gap after a tail transition triggers FCP warnings).
    if slots.len() > 1
        && let Some(last) = slots.last()
        && matches!(last.kind, SpineSlotKind::Gap)
        && last.connected.is_empty()
        && last.captions.is_empty()
        && last.markers.is_empty()
    {
        slots.pop();
    }

    // Index V1 and A1 transitions by cut point (including head fade-ins at s_idx == 0 and tail fade-outs!)
    let v1_transitions: &[Transition] = seq
        .video_tracks
        .first()
        .map(|t| t.transitions.as_slice())
        .unwrap_or(&[]);
    let a1_transitions: &[Transition] = seq
        .audio_tracks
        .first()
        .map(|t| t.transitions.as_slice())
        .unwrap_or(&[]);
    let mut emitted_v_tr: HashSet<usize> = HashSet::new();
    let mut emitted_a_tr: HashSet<usize> = HashSet::new();

    for (s_idx, slot) in slots.iter().enumerate() {
        let cut_frame = slot.start_frame;
        for (tr_idx, tr) in v1_transitions.iter().enumerate() {
            if emitted_v_tr.contains(&tr_idx) {
                continue;
            }
            let matches_head = s_idx == 0 && tr.start_frame <= cut_frame && tr.alignment == "start";
            let matches_cut = s_idx > 0 && tr.start_frame <= cut_frame && tr.end_frame >= cut_frame;
            if matches_head || matches_cut {
                let paired_audio = a1_transitions.iter().enumerate().find_map(|(a_idx, atr)| {
                    if emitted_a_tr.contains(&a_idx) {
                        return None;
                    }
                    let a_head =
                        s_idx == 0 && atr.start_frame <= cut_frame && atr.alignment == "start";
                    let a_cut =
                        s_idx > 0 && atr.start_frame <= cut_frame && atr.end_frame >= cut_frame;
                    if (matches_head && a_head) || (matches_cut && a_cut) {
                        Some((a_idx, atr))
                    } else {
                        None
                    }
                });
                let include_audio = if let Some((a_idx, _)) = paired_audio {
                    emitted_a_tr.insert(a_idx);
                    true
                } else {
                    false
                };
                let channels = if include_audio {
                    TransitionChannels::VideoAndAudio(tr)
                } else {
                    TransitionChannels::VideoOnly(tr)
                };
                write_transition_element(channels, tc_start, seq.frame_rate, res, indent + 4, xml);
                emitted_v_tr.insert(tr_idx);
            }
        }
        // Emit any standalone A1 audio transition at this cut that didn't pair with a V1 transition
        for (a_idx, atr) in a1_transitions.iter().enumerate() {
            if emitted_a_tr.contains(&a_idx) {
                continue;
            }
            let a_head = s_idx == 0 && atr.start_frame <= cut_frame && atr.alignment == "start";
            let a_cut = s_idx > 0 && atr.start_frame <= cut_frame && atr.end_frame >= cut_frame;
            if a_head || a_cut {
                write_transition_element(
                    TransitionChannels::AudioOnly(atr),
                    tc_start,
                    seq.frame_rate,
                    res,
                    indent + 4,
                    xml,
                );
                emitted_a_tr.insert(a_idx);
            }
        }

        let slot_offset = tc_start + FcpTime::from_frames(slot.start_frame, seq.frame_rate);
        match &slot.kind {
            SpineSlotKind::Gap => {
                let dur = FcpTime::from_frames(
                    (slot.end_frame - slot.start_frame).max(1),
                    seq.frame_rate,
                );
                if slot.connected.is_empty() && slot.captions.is_empty() && slot.markers.is_empty()
                {
                    xml.push_str(&format!(
                        "{pad}    <gap name=\"Gap\" offset=\"{}\" start=\"0s\" duration=\"{}\"/>\n",
                        slot_offset.to_fcpxml_string(),
                        dur.to_fcpxml_string()
                    ));
                } else {
                    xml.push_str(&format!(
                        "{pad}    <gap name=\"Gap\" offset=\"{}\" start=\"0s\" duration=\"{}\">\n",
                        slot_offset.to_fcpxml_string(),
                        dur.to_fcpxml_string()
                    ));
                    for conn in &slot.connected {
                        let rel_off = slot.local_start
                            + FcpTime::from_frames(
                                conn.clip.start_frame - slot.start_frame,
                                seq.frame_rate,
                            );
                        write_clip_element(
                            conn.clip,
                            rel_off,
                            Some(conn.lane),
                            conn.is_audio_only,
                            conn.audio_track_channels,
                            conn.has_embedded_audio,
                            &conn.embedded_audio,
                            seq,
                            res,
                            options,
                            &[],
                            &[],
                            &[],
                            indent + 6,
                            xml,
                            stats,
                        );
                    }
                    for cap in &slot.captions {
                        let rel_off = slot.local_start
                            + FcpTime::from_frames(
                                cap.cue.start_frame - slot.start_frame,
                                seq.frame_rate,
                            );
                        write_caption_element(cap, rel_off, seq.frame_rate, indent + 6, xml, stats);
                    }
                    for m in &slot.markers {
                        let m_start = slot.local_start
                            + FcpTime::from_frames(m.frame - slot.start_frame, seq.frame_rate);
                        write_marker_element(m, m_start, seq.frame_rate, indent + 6, xml);
                        stats.markers_written += 1;
                    }
                    xml.push_str(&format!("{pad}    </gap>\n"));
                }
            }
            SpineSlotKind::Clip {
                clip,
                has_embedded_audio,
                embedded_audio,
            } => {
                write_clip_element(
                    clip,
                    slot_offset,
                    None,
                    false,
                    0,
                    *has_embedded_audio,
                    embedded_audio,
                    seq,
                    res,
                    options,
                    &slot.connected,
                    &slot.captions,
                    &slot.markers,
                    indent + 4,
                    xml,
                    stats,
                );
            }
        }
    }

    // Emit any trailing V1/A1 fade-out transitions at the end of the spine
    // (only transitions touching the spine tail; mid-clip unmatched transitions would be out-of-order).
    let last_end = slots.last().map(|s| s.end_frame).unwrap_or(0);
    for (tr_idx, tr) in v1_transitions.iter().enumerate() {
        if !emitted_v_tr.contains(&tr_idx)
            && last_end > 0
            && tr.start_frame <= last_end
            && tr.end_frame >= last_end.saturating_sub(1)
        {
            let paired_audio = a1_transitions.iter().enumerate().find(|(a_idx, atr)| {
                !emitted_a_tr.contains(a_idx)
                    && ((atr.end_frame - tr.end_frame).abs() <= 1
                        || (atr.start_frame < tr.end_frame && tr.start_frame < atr.end_frame))
            });
            let include_audio = if let Some((a_idx, _)) = paired_audio {
                emitted_a_tr.insert(a_idx);
                true
            } else {
                false
            };
            let channels = if include_audio {
                TransitionChannels::VideoAndAudio(tr)
            } else {
                TransitionChannels::VideoOnly(tr)
            };
            write_transition_element(channels, tc_start, seq.frame_rate, res, indent + 4, xml);
            emitted_v_tr.insert(tr_idx);
        }
    }
    for (a_idx, atr) in a1_transitions.iter().enumerate() {
        if !emitted_a_tr.contains(&a_idx)
            && last_end > 0
            && atr.start_frame <= last_end
            && atr.end_frame >= last_end.saturating_sub(1)
        {
            write_transition_element(
                TransitionChannels::AudioOnly(atr),
                tc_start,
                seq.frame_rate,
                res,
                indent + 4,
                xml,
            );
            emitted_a_tr.insert(a_idx);
        }
    }

    xml.push_str(&format!("{pad}  </spine>\n"));
    xml.push_str(&format!("{pad}</sequence>\n"));
}

/// Resolve an IR multicam `active_angle` string (e.g. `"Camera 2"`, `"Angle 2"`, `"V2"`,
/// `"angle-2"`, or exact track name) against the registered `(angle_name, angle_id)` list.
pub(super) fn resolve_fcpxml_angle_id<'a>(angles: &'a [(String, String)], wanted: &str) -> Option<&'a str> {
    let trimmed = wanted.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((_, id)) = angles
        .iter()
        .find(|(name, id)| name.eq_ignore_ascii_case(trimmed) || id.eq_ignore_ascii_case(trimmed))
    {
        return Some(id.as_str());
    }
    let lower = trimmed.to_ascii_lowercase();
    let num_str = lower
        .strip_prefix("camera ")
        .or_else(|| lower.strip_prefix("angle "))
        .or_else(|| lower.strip_prefix("angle-"))
        .or_else(|| lower.strip_prefix("cam "))
        .or_else(|| lower.strip_prefix("camera"))
        .or_else(|| lower.strip_prefix("angle"))
        .or_else(|| lower.strip_prefix('v'))
        .or_else(|| lower.strip_prefix('a'))
        .unwrap_or(lower.as_str())
        .trim();
    if let Ok(one_based) = num_str.parse::<usize>()
        && one_based >= 1
    {
        return angles.get(one_based - 1).map(|(_, id)| id.as_str());
    }
    None
}


pub(super) fn clip_local_start_time(clip: &Clip, res: &ResourceRegistry<'_>) -> FcpTime {
    let base_tc = if clip.source_kind == ClipSourceKind::Media {
        res.lookup_asset_for_clip(clip)
            .map(|a| FcpTime::from_frames(a.start_tc_frame, a.fps))
            .unwrap_or(FcpTime::ZERO)
    } else if clip.source_kind.is_nested_container() {
        res.media_seq_start_tc
            .get(&clip.media_id)
            .copied()
            .unwrap_or(FcpTime::ZERO)
    } else {
        FcpTime::ZERO
    };
    base_tc + FcpTime::from_frames(clip.source_in_frame.max(0), clip.source_fps)
}

pub(super) fn find_anchor_slot(slots: &[SpineSlot<'_>], frame: i64) -> usize {
    for (idx, slot) in slots.iter().enumerate() {
        if frame >= slot.start_frame && frame < slot.end_frame {
            return idx;
        }
    }
    slots.len().saturating_sub(1)
}

