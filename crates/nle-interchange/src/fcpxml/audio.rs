use nle_core::{AUDIO_SILENCE_DB, AudioBus, Clip, Rational, ScalarKeyframe, Track, TrackKind, Transition};
use std::collections::{HashMap, HashSet};

const MAX_AUDIO_TRACKS: usize = 256;

/// Evaluate a piecewise-linear scalar keyframe curve at `t` (clamped at endpoints).
/// Returns `default_val` when `kfs` is empty.
pub fn eval_scalar_curve(default_val: f64, kfs: &[ScalarKeyframe], t: f64) -> f64 {
    if kfs.is_empty() {
        return default_val;
    }
    if kfs.len() == 1 || t <= kfs[0].time_sec {
        return kfs[0].value;
    }
    let last = kfs[kfs.len() - 1];
    if t >= last.time_sec {
        return last.value;
    }
    for w in kfs.windows(2) {
        let a = w[0];
        let b = w[1];
        if t >= a.time_sec && t <= b.time_sec {
            let dt = b.time_sec - a.time_sec;
            if dt <= 1e-9 {
                return b.value;
            }
            let frac = ((t - a.time_sec) / dt).clamp(0.0, 1.0);
            return a.value + (b.value - a.value) * frac;
        }
    }
    last.value
}

/// Slice a piecewise-linear dB curve onto `[0.0, dur_sec]` by interpolating boundary
/// values whenever keyframes lie before `0.0` or after `dur_sec`, and collapsing
/// collinear / constant segments.
pub fn slice_db_curve(
    default_db: f64,
    kfs: &[ScalarKeyframe],
    dur_sec: f64,
) -> (f64, Vec<ScalarKeyframe>) {
    if kfs.is_empty() {
        return (default_db.clamp(AUDIO_SILENCE_DB, 24.0), Vec::new());
    }
    let mut sorted = kfs.to_vec();
    sorted.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    if sorted.len() == 1 {
        return (sorted[0].value.clamp(AUDIO_SILENCE_DB, 24.0), Vec::new());
    }
    let dur = dur_sec.max(0.0);
    if dur <= 1e-6 {
        let v = eval_scalar_curve(default_db, &sorted, 0.0).clamp(AUDIO_SILENCE_DB, 24.0);
        return (v, Vec::new());
    }

    let mut times: Vec<f64> = Vec::with_capacity(sorted.len() + 2);
    let has_before_zero = sorted[0].time_sec < -1e-4;
    let has_after_dur = sorted[sorted.len() - 1].time_sec > dur + 1e-4;
    if has_before_zero {
        times.push(0.0);
    }
    for kf in &sorted {
        if kf.time_sec >= -1e-4 && kf.time_sec <= dur + 1e-4 {
            times.push(kf.time_sec.clamp(0.0, dur));
        }
    }
    if has_after_dur {
        times.push(dur);
    }
    if times.is_empty() {
        let v = eval_scalar_curve(default_db, &sorted, 0.0).clamp(AUDIO_SILENCE_DB, 24.0);
        return (v, Vec::new());
    }
    dedup_sorted_times(&mut times);

    let raw: Vec<ScalarKeyframe> = times
        .into_iter()
        .map(|t| ScalarKeyframe {
            time_sec: t,
            value: eval_scalar_curve(default_db, &sorted, t).clamp(AUDIO_SILENCE_DB, 24.0),
            interpolation: Default::default(),
        })
        .collect();
    simplify_db_curve(raw)
}

/// Compose a clip-level FCP `<adjust-volume>` curve & fade handles with a per-component
/// (`<audio-channel-source>` / `FFMutableAudioClipComponentsLayoutItem`) volume curve & fades.
///
/// In Final Cut Pro, clip-level gain and per-component gain sum in decibels (multiply in
/// linear amplitude). Both curves are evaluated over the component's visible window
/// `[0.0, comp_dur_sec]` so keyframes outside the trimmed component range are interpolated
/// cleanly at the boundary instead of producing negative timestamps or losing parent automation.
#[allow(clippy::too_many_arguments)]
pub fn compose_fcp_volume_curves(
    parent_db: f64,
    parent_kfs: &[ScalarKeyframe],
    parent_fade_in: i64,
    parent_fade_out: i64,
    env_start_sec: f64,
    env_dur_sec: f64,
    comp_db: f64,
    comp_kfs: &[ScalarKeyframe],
    comp_fade_in: i64,
    comp_fade_out: i64,
    comp_start_sec: f64,
    comp_dur_sec: f64,
    seq_fps: Rational,
) -> (f64, Vec<ScalarKeyframe>, i64, i64) {
    let fps_f = seq_fps.as_f64().max(1.0);
    let dur = comp_dur_sec.max(0.0);

    // Shift parent keyframes into component-local time (`t = 0` at `comp_start_sec`)
    let parent_shift = env_start_sec - comp_start_sec;
    let mut parent_shifted: Vec<ScalarKeyframe> = parent_kfs
        .iter()
        .map(|kf| ScalarKeyframe {
            time_sec: kf.time_sec + parent_shift,
            value: kf.value,
            interpolation: Default::default(),
        })
        .collect();
    parent_shifted.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    let mut comp_sorted = comp_kfs.to_vec();
    comp_sorted.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    let parent_has_curve = parent_shifted.len() >= 2;
    let comp_has_curve = comp_sorted.len() >= 2;
    let parent_base = if parent_shifted.len() == 1 {
        parent_shifted[0].value
    } else {
        parent_db
    };
    let comp_base = if comp_sorted.len() == 1 {
        comp_sorted[0].value
    } else {
        comp_db
    };

    let (vol_db, vol_kfs) = if !parent_has_curve && !comp_has_curve {
        let sum = sum_db(parent_base, comp_base);
        (sum, Vec::new())
    } else if !parent_has_curve {
        let (v, mut kfs) = slice_db_curve(comp_base, &comp_sorted, dur);
        if parent_base.abs() > 1e-6 {
            for kf in &mut kfs {
                kf.value = sum_db(parent_base, kf.value);
            }
            (sum_db(parent_base, v), kfs)
        } else {
            (v, kfs)
        }
    } else if !comp_has_curve {
        let (v, mut kfs) = slice_db_curve(parent_base, &parent_shifted, dur);
        if comp_base.abs() > 1e-6 {
            for kf in &mut kfs {
                kf.value = sum_db(kf.value, comp_base);
            }
            (sum_db(v, comp_base), kfs)
        } else {
            (v, kfs)
        }
    } else {
        // Both parent and component have multi-keyframe curves: evaluate exact piecewise-linear sum
        // at the union of all knot timestamps within [0.0, dur], plus boundaries when crossed.
        let mut times: Vec<f64> = Vec::with_capacity(parent_shifted.len() + comp_sorted.len() + 2);
        let need_zero = parent_shifted[0].time_sec < -1e-4 || comp_sorted[0].time_sec < -1e-4;
        let need_dur = parent_shifted[parent_shifted.len() - 1].time_sec > dur + 1e-4
            || comp_sorted[comp_sorted.len() - 1].time_sec > dur + 1e-4;
        if need_zero {
            times.push(0.0);
        }
        for kf in parent_shifted.iter().chain(comp_sorted.iter()) {
            if kf.time_sec >= -1e-4 && kf.time_sec <= dur + 1e-4 {
                times.push(kf.time_sec.clamp(0.0, dur));
            }
        }
        if need_dur {
            times.push(dur);
        }
        if times.is_empty() {
            times.push(0.0);
        }
        dedup_sorted_times(&mut times);

        let raw: Vec<ScalarKeyframe> = times
            .into_iter()
            .map(|t| {
                let p = eval_scalar_curve(parent_base, &parent_shifted, t);
                let c = eval_scalar_curve(comp_base, &comp_sorted, t);
                ScalarKeyframe {
                    time_sec: t,
                    value: sum_db(p, c),
                    interpolation: Default::default(),
                }
            })
            .collect();
        simplify_db_curve(raw)
    };

    // Compose parent fade-in / fade-out handles with component-local fade handles,
    // adjusting for any component head/tail trim relative to the parent audio envelope.
    let head_trim_frames = ((comp_start_sec - env_start_sec).max(0.0) * fps_f).round() as i64;
    let eff_parent_fi = (parent_fade_in - head_trim_frames).max(0);
    let fade_in = comp_fade_in.max(eff_parent_fi);

    let env_end_sec = env_start_sec + env_dur_sec.max(0.0);
    let comp_end_sec = comp_start_sec + dur;
    let tail_trim_frames = ((env_end_sec - comp_end_sec).max(0.0) * fps_f).round() as i64;
    let eff_parent_fo = (parent_fade_out - tail_trim_frames).max(0);
    let fade_out = comp_fade_out.max(eff_parent_fo);

    (vol_db, vol_kfs, fade_in, fade_out)
}

fn sum_db(a: f64, b: f64) -> f64 {
    if a <= AUDIO_SILENCE_DB + 1e-3 || b <= AUDIO_SILENCE_DB + 1e-3 {
        AUDIO_SILENCE_DB
    } else {
        (a + b).clamp(AUDIO_SILENCE_DB, 24.0)
    }
}

fn dedup_sorted_times(times: &mut Vec<f64>) {
    times.sort_by(|a, b| a.total_cmp(b));
    let mut out: Vec<f64> = Vec::with_capacity(times.len());
    for t in times.drain(..) {
        if let Some(&prev) = out.last()
            && (t - prev).abs() < 1e-4
        {
            continue;
        }
        out.push(t);
    }
    *times = out;
}

fn simplify_db_curve(raw: Vec<ScalarKeyframe>) -> (f64, Vec<ScalarKeyframe>) {
    if raw.is_empty() {
        return (0.0, Vec::new());
    }
    if raw.len() == 1 {
        return (raw[0].value, Vec::new());
    }
    // Check if all points have identical value
    let v0 = raw[0].value;
    if raw.iter().all(|k| (k.value - v0).abs() < 1e-4) {
        return (v0, Vec::new());
    }
    // Drop strictly collinear interior points
    let mut out: Vec<ScalarKeyframe> = Vec::with_capacity(raw.len());
    for i in 0..raw.len() {
        if i > 0 && i + 1 < raw.len() {
            let prev = *out.last().unwrap();
            let cur = raw[i];
            let next = raw[i + 1];
            let dt = next.time_sec - prev.time_sec;
            if dt > 1e-6 {
                let frac = (cur.time_sec - prev.time_sec) / dt;
                let interp = prev.value + (next.value - prev.value) * frac;
                if (cur.value - interp).abs() < 1e-4 {
                    continue;
                }
            }
        }
        out.push(raw[i]);
    }
    if out.len() <= 1 {
        (out.first().map(|k| k.value).unwrap_or(0.0), Vec::new())
    } else {
        (out[0].value, out)
    }
}

/// Map 1-based flat FCP audio channel indices (e.g. `[3, 4]` from `srcCh="3, 4"` or
/// `[3]` from `channelMap=[2]`) to 1-based `(stream_idx, channel_in_stream)` pairs
/// using the asset's `audio_stream_channels` layout (e.g. `[2, 2, 2, 2]` or `[1, 1, 1, 1]`).
pub fn map_fcp_src_channels(
    src_channels_1based: &[u32],
    stream_channels: &[u32],
) -> Vec<(u32, u32)> {
    if src_channels_1based.is_empty() {
        return Vec::new();
    }
    if stream_channels.is_empty() {
        return src_channels_1based.iter().map(|&c| (1, c.max(1))).collect();
    }
    let mut out = Vec::with_capacity(src_channels_1based.len());
    for &flat_ch in src_channels_1based {
        let mut remaining = flat_ch.max(1);
        let mut mapped = None;
        for (s_idx, &s_width) in stream_channels.iter().enumerate() {
            let w = s_width.max(1);
            if remaining <= w {
                mapped = Some(((s_idx as u32) + 1, remaining));
                break;
            }
            remaining -= w;
        }
        out.push(mapped.unwrap_or((1, flat_ch.max(1))));
    }
    out
}

/// Parsed representation of a Final Cut Pro audio role string such as
/// `"dialogue"`, `"dialogue.dialogue-2"`, `"music.music-4"`, `"effects.effects-1"`,
/// or `"Custom Sound Role.New Subrole"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcpAudioRole {
    /// Canonical lowercase main role key (e.g. `"dialogue"`, `"music"`, `"effects"`).
    pub main_key: String,
    /// Human-readable main role name (e.g. `"Dialogue"`, `"Music"`, `"Effects"`).
    pub main_display: String,
    /// Full normalized role key including subrole if present (e.g. `"music.music-1"`).
    pub full_key: String,
    /// Optional subrole display label (e.g. `"Dialogue 2"`, `"Music 4"`, `"New Subrole"`).
    pub subrole_display: Option<String>,
    /// Optional numeric subrole suffix for clean sorting (e.g. `Some(4)` for `music.music-4`).
    pub subrole_index: Option<u32>,
}

pub fn parse_fcp_audio_role(raw: &str) -> Option<FcpAudioRole> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (main_raw, sub_raw) = match trimmed.split_once('.') {
        Some((m, s)) => (m.trim(), Some(s.trim()).filter(|s| !s.is_empty())),
        None => (trimmed, None),
    };
    if main_raw.is_empty() {
        return None;
    }
    let main_key = main_raw.to_ascii_lowercase();
    let main_display = title_case_role_name(main_raw);

    let (full_key, subrole_display, subrole_index) = if let Some(sub) = sub_raw {
        let sub_lower = sub.to_ascii_lowercase();
        let full = format!("{main_key}.{sub_lower}");
        // Check for FCP system-generated subrole naming: `<main>-<N>` (e.g. `music-4`, `dialogue-1`)
        let prefix = format!("{main_key}-");
        if let Some(num_str) = sub_lower.strip_prefix(&prefix)
            && let Ok(num) = num_str.parse::<u32>()
        {
            (full, Some(format!("{main_display} {num}")), Some(num))
        } else {
            (full, Some(title_case_role_name(sub)), None)
        }
    } else {
        (main_key.clone(), None, None)
    };

    Some(FcpAudioRole {
        main_key,
        main_display,
        full_key,
        subrole_display,
        subrole_index,
    })
}

fn title_case_role_name(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "dialogue" => "Dialogue".to_string(),
        "music" => "Music".to_string(),
        "effects" => "Effects".to_string(),
        "titles" => "Titles".to_string(),
        "video" => "Video".to_string(),
        _ => {
            // Preserve user capitalization if mixed-case, otherwise capitalize first char
            if s.chars().any(|c| c.is_ascii_uppercase()) {
                s.to_string()
            } else {
                let mut chars = s.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            }
        }
    }
}

/// Role-aware & channel-width-aware audio track accumulator shared by both
/// `FcpXmlReader` and `FcpBundleReader`.
///
/// Guarantees:
/// - Mono and stereo (or surround) clips are NEVER mixed on the same audio track.
/// - Clips with different FCP main roles (`dialogue`, `music`, `effects`, custom roles)
///   are placed on separate tracks.
/// - Clips with distinct subroles (`music.music-1`, `music.music-2`, `music.music-4`)
///   receive their own cleanly named tracks.
/// - When a sequence uses multiple main roles (or any non-dialogue role), generates
///   `Main` + per-role submix `AudioBus`es and routes each track via `output_bus_id`.
#[derive(Debug, Default)]
pub struct FcpAudioTrackPool {
    slots: Vec<AudioSlot>,
    /// Deferred transitions targeting a lane/cut, matched to the appropriate audio track at finish().
    pending_transitions: Vec<PendingAudioTransition>,
}

#[derive(Debug)]
struct AudioSlot {
    /// Preferred legacy lane/slot index when no role metadata is present.
    preferred_idx: usize,
    channels: u32,
    role: Option<FcpAudioRole>,
    /// Discovery order of the main role for deterministic sorting.
    role_order: usize,
    clips: Vec<Clip>,
    transitions: Vec<Transition>,
    markers: Vec<nle_core::Marker>,
}

#[derive(Debug)]
struct PendingAudioTransition {
    preferred_idx: usize,
    transition: Transition,
}

impl FcpAudioTrackPool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Place an audio clip onto a compatible track (matching `channels` and FCP `role`),
    /// avoiding any timeline range overlap.
    pub fn place_clip(
        &mut self,
        preferred_idx: usize,
        clip: Clip,
        channels: u32,
        role_raw: Option<&str>,
    ) {
        let ch = channels.max(1);
        let role = role_raw.and_then(parse_fcp_audio_role);

        // 1. Try exact match: same channel width AND same full role key (or both None & same preferred_idx)
        let exact_match = self.slots.iter().position(|slot| {
            if slot.channels != ch {
                return false;
            }
            let role_ok = match (&slot.role, &role) {
                (Some(sr), Some(r)) => sr.full_key == r.full_key,
                (None, None) => slot.preferred_idx == preferred_idx,
                _ => false,
            };
            role_ok && !slot_overlaps(slot, clip.start_frame, clip.end_frame)
        });
        if let Some(idx) = exact_match {
            self.slots[idx].clips.push(clip);
            return;
        }

        // 2. If the incoming clip has a bare main role (no subrole, e.g. `dialogue`), it can share
        //    an existing non-overlapping track of the same main role & channel width (e.g. `dialogue.dialogue-1`
        //    or another bare `dialogue` track). Conversely, if a clip has subrole `dialogue.dialogue-1`
        //    and there's a bare `dialogue` track of the same channel width, share & specialize it!
        if let Some(ref r) = role {
            if r.subrole_display.is_none() {
                if let Some(idx) = self.slots.iter().position(|slot| {
                    slot.channels == ch
                        && slot
                            .role
                            .as_ref()
                            .is_some_and(|sr| sr.main_key == r.main_key)
                        && !slot_overlaps(slot, clip.start_frame, clip.end_frame)
                }) {
                    self.slots[idx].clips.push(clip);
                    return;
                }
            } else if r.subrole_index == Some(1) {
                // `dialogue.dialogue-1` can share a bare `dialogue` track of the same channel width
                if let Some(idx) = self.slots.iter().position(|slot| {
                    slot.channels == ch
                        && slot.role.as_ref().is_some_and(|sr| {
                            sr.main_key == r.main_key && sr.subrole_display.is_none()
                        })
                        && !slot_overlaps(slot, clip.start_frame, clip.end_frame)
                }) {
                    self.slots[idx].role = Some(r.clone());
                    self.slots[idx].clips.push(clip);
                    return;
                }
            }
        } else {
            // No role: fall back to any non-overlapping roleless slot at >= preferred_idx with matching channels
            if let Some(idx) = self.slots.iter().position(|slot| {
                slot.channels == ch
                    && slot.role.is_none()
                    && slot.preferred_idx >= preferred_idx
                    && !slot_overlaps(slot, clip.start_frame, clip.end_frame)
            }) {
                self.slots[idx].clips.push(clip);
                return;
            }
        }

        // 3. Enforce hard track cap to avoid unbounded slot growth on pathological inputs
        if self.slots.len() >= MAX_AUDIO_TRACKS {
            let target = self
                .slots
                .iter()
                .position(|slot| {
                    slot.channels == ch
                        && match (&slot.role, &role) {
                            (Some(sr), Some(r)) => sr.main_key == r.main_key,
                            (None, None) => true,
                            _ => false,
                        }
                })
                .or_else(|| self.slots.iter().position(|slot| slot.channels == ch))
                .unwrap_or(self.slots.len() - 1);
            self.slots[target].clips.push(clip);
            return;
        }

        // 4. Allocate a new audio track slot
        let role_order = match &role {
            Some(r) => self
                .slots
                .iter()
                .find(|s| s.role.as_ref().is_some_and(|sr| sr.main_key == r.main_key))
                .map(|s| s.role_order)
                .unwrap_or_else(|| main_role_priority(&r.main_key, self.slots.len())),
            None => 0,
        };
        self.slots.push(AudioSlot {
            preferred_idx,
            channels: ch,
            role,
            role_order,
            clips: vec![clip],
            transitions: Vec::new(),
            markers: Vec::new(),
        });
    }

    /// Queue an audio transition to be attached to the matching audio track(s) at `finish()`.
    pub fn add_transition(&mut self, preferred_idx: usize, tr: Transition) {
        self.pending_transitions.push(PendingAudioTransition {
            preferred_idx,
            transition: tr,
        });
    }

    /// Check whether placed audio clips actually participate in an audio crossfade at `tr`
    /// (used by `.fcpbundle` where CoreData initializes a default `FFAudioTransitionEffect`
    /// on every `FFAnchoredTransition` even when adjacent clips are J/L-cut or use fade handles).
    pub fn has_audio_crossfade_match(&self, tr: &Transition) -> bool {
        let cut_mid = (tr.start_frame + tr.end_frame) / 2;
        match tr.alignment.as_str() {
            "start" => self.slots.iter().any(|slot| {
                slot.clips.iter().any(|c| {
                    (c.start_frame - tr.start_frame).abs() <= 2 && c.fade_in_frames == 0
                })
            }),
            "end" => self.slots.iter().any(|slot| {
                slot.clips.iter().any(|c| {
                    (c.end_frame - tr.end_frame).abs() <= 2 && c.fade_out_frames == 0
                })
            }),
            _ => {
                // Center cut: require an outgoing clip ending near cut_mid/tr.end AND an incoming
                // clip starting near tr.start/cut_mid without an explicit fade-in handle.
                let has_out = self.slots.iter().any(|slot| {
                    slot.clips.iter().any(|c| {
                        ((c.end_frame - cut_mid).abs() <= 2 || (c.end_frame - tr.end_frame).abs() <= 2)
                            && c.fade_out_frames == 0
                    })
                });
                let has_in = self.slots.iter().any(|slot| {
                    slot.clips.iter().any(|c| {
                        ((c.start_frame - tr.start_frame).abs() <= 2
                            || (c.start_frame - cut_mid).abs() <= 2)
                            && c.fade_in_frames == 0
                    })
                });
                has_out && has_in
            }
        }
    }

    /// Finalize into ordered `Vec<Track>` and `Vec<AudioBus>`.
    pub fn finish(mut self) -> (Vec<Track>, Vec<AudioBus>) {
        // Attach pending audio transitions to the slot(s) whose clips actually touch the transition.
        let pending = std::mem::take(&mut self.pending_transitions);
        for pt in pending {
            let tr = pt.transition;
            let mut matched_slots: Vec<usize> = self
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| {
                    slot.clips
                        .iter()
                        .any(|c| c.start_frame < tr.end_frame && tr.start_frame < c.end_frame)
                })
                .map(|(i, _)| i)
                .collect();

            if matched_slots.is_empty() {
                // Fallback to slot with closest preferred_idx (or create a stereo slot if empty)
                if self.slots.is_empty() {
                    self.slots.push(AudioSlot {
                        preferred_idx: pt.preferred_idx,
                        channels: 2,
                        role: None,
                        role_order: 0,
                        clips: Vec::new(),
                        transitions: vec![tr],
                        markers: Vec::new(),
                    });
                } else {
                    let target = pt.preferred_idx.min(self.slots.len() - 1);
                    self.slots[target].transitions.push(tr);
                }
            } else {
                // For a primary-spine Audio Crossfade between two clips on the same role,
                // attach only to the primary/dialogue tracks involved (avoid duplicating onto
                // an unrelated background music track that happens to span the same frame!).
                let primary_slots: Vec<usize> = matched_slots
                    .iter()
                    .copied()
                    .filter(|&i| {
                        self.slots[i].clips.iter().any(|c| {
                            (c.start_frame - tr.start_frame).abs() <= 2
                                || (c.end_frame - tr.end_frame).abs() <= 2
                                || (c.start_frame - (tr.start_frame + tr.end_frame) / 2).abs() <= 2
                                || (c.end_frame - (tr.start_frame + tr.end_frame) / 2).abs() <= 2
                        })
                    })
                    .collect();
                if !primary_slots.is_empty() {
                    matched_slots = primary_slots;
                }
                let cut_mid = (tr.start_frame + tr.end_frame) / 2;
                for slot_idx in matched_slots {
                    let mut adj_tr = tr.clone();
                    if adj_tr.alignment == "center" {
                        // When an FCP J/L-cut audio crossfade splits across two tracks (outgoing clip
                        // ends at cut on track A, incoming clip starts at tr.start on track B), convert
                        // each track's copy to a clean head fade-in or tail fade-out instead of leaving
                        // a center transition overhanging past the clip boundary.
                        let out_clip = self.slots[slot_idx].clips.iter().find(|c| {
                            (c.end_frame - cut_mid).abs() <= 2
                                || (c.end_frame - tr.end_frame).abs() <= 2
                        });
                        let in_clip = self.slots[slot_idx].clips.iter().find(|c| {
                            (c.start_frame - tr.start_frame).abs() <= 2
                                || (c.start_frame - cut_mid).abs() <= 2
                        });
                        if let (Some(c), None) = (out_clip, in_clip) {
                            adj_tr.end_frame = c.end_frame.max(adj_tr.start_frame + 1);
                            adj_tr.alignment = "end".to_string();
                        } else if let (None, Some(c)) = (out_clip, in_clip) {
                            adj_tr.start_frame = c.start_frame.min(adj_tr.end_frame - 1);
                            adj_tr.alignment = "start".to_string();
                        }
                    }
                    self.slots[slot_idx].transitions.push(adj_tr);
                }
            }
        }

        // Determine whether this sequence uses distinct/non-default FCP roles worth naming & bussing.
        let mut distinct_main_roles: Vec<(String, String, usize)> = Vec::new();
        for slot in &self.slots {
            if let Some(ref r) = slot.role
                && !distinct_main_roles.iter().any(|(k, _, _)| k == &r.main_key)
            {
                distinct_main_roles.push((
                    r.main_key.clone(),
                    r.main_display.clone(),
                    slot.role_order,
                ));
            }
        }
        let has_rich_roles = distinct_main_roles.len() > 1
            || distinct_main_roles
                .iter()
                .any(|(k, _, _)| k != "dialogue")
            || self
                .slots
                .iter()
                .any(|s| s.role.as_ref().is_some_and(|r| r.subrole_display.is_some()));

        // Sort slots deterministically:
        // - When rich roles exist: group by (role_order, channel_width desc, subrole_index, full_key, preferred_idx)
        // - Otherwise: preserve preferred_idx, then channel_width desc
        if has_rich_roles {
            self.slots.sort_by(|a, b| {
                a.role_order
                    .cmp(&b.role_order)
                    .then_with(|| {
                        let am = a.role.as_ref().map(|r| r.main_key.as_str()).unwrap_or("");
                        let bm = b.role.as_ref().map(|r| r.main_key.as_str()).unwrap_or("");
                        am.cmp(bm)
                    })
                    .then_with(|| b.channels.cmp(&a.channels))
                    .then_with(|| {
                        // Sort explicit subroles (1, 2, 3, ...) before bare overflow tracks of the same role
                        let ai = a.role.as_ref().and_then(|r| r.subrole_index).unwrap_or(u32::MAX);
                        let bi = b.role.as_ref().and_then(|r| r.subrole_index).unwrap_or(u32::MAX);
                        ai.cmp(&bi)
                    })
                    .then_with(|| {
                        let af = a.role.as_ref().map(|r| r.full_key.as_str()).unwrap_or("");
                        let bf = b.role.as_ref().map(|r| r.full_key.as_str()).unwrap_or("");
                        af.cmp(bf)
                    })
                    .then_with(|| a.preferred_idx.cmp(&b.preferred_idx))
            });
        } else {
            self.slots.sort_by(|a, b| {
                a.preferred_idx
                    .cmp(&b.preferred_idx)
                    .then_with(|| b.channels.cmp(&a.channels))
            });
        }

        // Build role submix AudioBuses when >1 main role OR any non-dialogue role is present.
        let use_role_buses = distinct_main_roles.len() > 1
            || distinct_main_roles.iter().any(|(k, _, _)| k != "dialogue");
        let mut audio_buses: Vec<AudioBus> = Vec::new();
        let mut bus_id_by_role: HashMap<String, String> = HashMap::new();
        let mut used_bus_ids: HashSet<String> = HashSet::new();
        if use_role_buses {
            used_bus_ids.insert("bus-main".to_string());
            audio_buses.push(AudioBus {
                id: "bus-main".to_string(),
                name: "Main".to_string(),
                channels: 2,
                is_main: true,
                parent_bus_id: None,
            });
            distinct_main_roles.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
            for (main_key, main_display, _) in &distinct_main_roles {
                let slug: String = main_key
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect();
                let base_bid = format!("bus-role-{slug}");
                let mut bid = base_bid.clone();
                let mut suffix = 2usize;
                while !used_bus_ids.insert(bid.clone()) {
                    bid = format!("{base_bid}-{suffix}");
                    suffix += 1;
                }
                bus_id_by_role.insert(main_key.clone(), bid.clone());
                audio_buses.push(AudioBus {
                    id: bid,
                    name: main_display.clone(),
                    channels: 2,
                    is_main: false,
                    parent_bus_id: Some("bus-main".to_string()),
                });
            }
        }

        // Generate clean, unique track names
        let mut name_counts: HashMap<String, usize> = HashMap::new();
        let mut used_track_names: HashSet<String> = HashSet::new();
        let mut tracks: Vec<Track> = Vec::with_capacity(self.slots.len());
        for (i, mut slot) in self.slots.into_iter().enumerate() {
            slot.clips.sort_by_key(|c| c.start_frame);
            slot.transitions.sort_by_key(|tr| tr.start_frame);

            let name = if has_rich_roles {
                if let Some(ref r) = slot.role {
                    let base = r
                        .subrole_display
                        .clone()
                        .unwrap_or_else(|| r.main_display.clone());
                    let count = name_counts.entry(base.clone()).or_insert(0);
                    *count += 1;
                    let candidate = if *count == 1 {
                        base.clone()
                    } else if slot.channels == 1 {
                        let mono_name = format!("{base} (Mono)");
                        if !used_track_names.contains(&mono_name) {
                            mono_name
                        } else {
                            let mut n = 2usize;
                            while used_track_names.contains(&format!("{base} (Mono {n})")) {
                                n += 1;
                            }
                            format!("{base} (Mono {n})")
                        }
                    } else {
                        let mut n = *count;
                        while used_track_names.contains(&format!("{base} ({n})")) {
                            n += 1;
                        }
                        format!("{base} ({n})")
                    };
                    if used_track_names.insert(candidate.clone()) {
                        candidate
                    } else {
                        let mut n = 2usize;
                        let mut alt = format!("{base} ({n})");
                        while !used_track_names.insert(alt.clone()) {
                            n += 1;
                            alt = format!("{base} ({n})");
                        }
                        alt
                    }
                } else {
                    format!("A{}", i + 1)
                }
            } else {
                format!("A{}", i + 1)
            };

            let output_bus_id = slot
                .role
                .as_ref()
                .and_then(|r| bus_id_by_role.get(&r.main_key).cloned());

            tracks.push(Track {
                index: i + 1,
                kind: TrackKind::Audio,
                name,
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: slot.channels.max(1),
                output_bus_id,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: slot.clips,
                transitions: slot.transitions,
                markers: slot.markers,
            });
        }

        (tracks, audio_buses)
    }
}

fn slot_overlaps(slot: &AudioSlot, start: i64, end: i64) -> bool {
    slot.clips
        .iter()
        .any(|c| c.start_frame < end && start < c.end_frame)
}

fn main_role_priority(main_key: &str, fallback_order: usize) -> usize {
    match main_key {
        "dialogue" => 0,
        "effects" => 1,
        "music" => 2,
        _ => 10 + fallback_order,
    }
}

fn sanitize_fcp_role_component(s: &str) -> String {
    s.replace('.', "-").trim_matches(['-', ' ']).to_string()
}

/// Infer an FCPXML `role="..."` string from an IR track's name and optional parent bus name
/// (e.g. track `"Music 2"` -> `"music.music-2"`, track `"Effects 1"` -> `"effects.effects-1"`,
/// track `"Dialogue 3"` -> `"dialogue.dialogue-3"`), falling back to `"dialogue"` / `"dialogue.dialogue-{ch}"`.
pub fn infer_fcp_role_from_track(
    track_name: &str,
    bus_name: Option<&str>,
    ch_index: u32,
    multi_channel: bool,
) -> String {
    let tn = track_name.trim();
    // Strip trailing "(Mono)" / "(2)" disambiguators
    let cleaned = tn
        .split('(')
        .next()
        .unwrap_or(tn)
        .trim();
    let lower = cleaned.to_ascii_lowercase();

    // Match `"<role> <N>"` (e.g. `"music 4"`, `"dialogue 2"`, `"effects 1"`, `"ambience 1"`)
    if let Some((head, tail)) = lower.rsplit_once(' ')
        && let Ok(n) = tail.parse::<u32>()
        && !head.is_empty()
        && !matches!(head, "a" | "audio" | "track" | "aud")
    {
        let clean_head = sanitize_fcp_role_component(head);
        if !clean_head.is_empty() {
            return format!("{clean_head}.{clean_head}-{n}");
        }
    }
    if matches!(lower.as_str(), "dialogue" | "music" | "effects") {
        return if multi_channel {
            format!("{lower}.{lower}-{ch_index}")
        } else {
            lower
        };
    }
    if let Some(bus) = bus_name.map(str::trim).filter(|s| !s.is_empty()) {
        let bl = bus.to_ascii_lowercase();
        if !matches!(bl.as_str(), "main" | "master" | "main mix" | "bus 1") {
            let clean_bl = sanitize_fcp_role_component(&bl);
            if !clean_bl.is_empty() {
                return if multi_channel {
                    format!("{clean_bl}.{clean_bl}-{ch_index}")
                } else {
                    clean_bl
                };
            }
        }
    }
    if multi_channel {
        format!("dialogue.dialogue-{ch_index}")
    } else {
        "dialogue".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_clip(id: &str, start: i64, end: i64) -> Clip {
        Clip {
            id: id.to_string(),
            name: id.to_string(),
            start_frame: start,
            end_frame: end,
            ..Default::default()
        }
    }

    #[test]
    fn infer_fcp_role_preserves_custom_a_roles_and_sanitizes_dots() {
        assert_eq!(
            infer_fcp_role_from_track("Ambience 1", None, 1, true),
            "ambience.ambience-1"
        );
        assert_eq!(
            infer_fcp_role_from_track("Atmos 2", None, 2, true),
            "atmos.atmos-2"
        );
        assert_eq!(
            infer_fcp_role_from_track("ADR 1", None, 1, false),
            "adr.adr-1"
        );
        // Generic audio track names still fall back to dialogue
        assert_eq!(
            infer_fcp_role_from_track("Audio 1", None, 1, false),
            "dialogue"
        );
        assert_eq!(
            infer_fcp_role_from_track("A 2", None, 2, true),
            "dialogue.dialogue-2"
        );
        assert_eq!(
            infer_fcp_role_from_track("Track 1", None, 1, false),
            "dialogue"
        );
        assert_eq!(
            infer_fcp_role_from_track("Aud 3", None, 3, true),
            "dialogue.dialogue-3"
        );
        // Dots inside track/bus names must not produce multi-dot FCPXML roles
        assert_eq!(
            infer_fcp_role_from_track("FX.Foley 2", None, 1, true),
            "fx-foley.fx-foley-2"
        );
        assert_eq!(
            infer_fcp_role_from_track("A1", Some("Mix.SFX"), 2, true),
            "mix-sfx.mix-sfx-2"
        );
    }

    #[test]
    fn audio_track_pool_caps_slots_and_deduplicates_buses_and_mono_names() {
        let mut pool = FcpAudioTrackPool::new();
        // Overlapping clips exceeding MAX_AUDIO_TRACKS must not grow beyond the cap
        for i in 0..(MAX_AUDIO_TRACKS + 20) {
            pool.place_clip(0, dummy_clip(&format!("c{i}"), 0, 100), 1, Some("dialogue"));
        }
        let (tracks, _) = pool.finish();
        assert_eq!(tracks.len(), MAX_AUDIO_TRACKS);

        // Deduplicate colliding AudioBus.id slugs and 3+ mono track names
        let mut pool2 = FcpAudioTrackPool::new();
        pool2.place_clip(0, dummy_clip("m1", 0, 100), 1, Some("fx/1"));
        pool2.place_clip(0, dummy_clip("m2", 0, 100), 1, Some("fx/1"));
        pool2.place_clip(0, dummy_clip("m3", 0, 100), 1, Some("fx/1"));
        pool2.place_clip(0, dummy_clip("m4", 0, 100), 1, Some("fx_1"));
        let (tracks2, buses2) = pool2.finish();

        let bus_ids: HashSet<&str> = buses2.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(bus_ids.len(), buses2.len(), "AudioBus ids must be unique: {buses2:?}");
        assert!(bus_ids.contains("bus-role-fx-1"));
        assert!(bus_ids.contains("bus-role-fx-1-2"));

        let track_names: HashSet<&str> = tracks2.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            track_names.len(),
            tracks2.len(),
            "Audio track names must be unique: {tracks2:?}"
        );
    }

    #[test]
    fn audio_track_pool_split_center_transition_clamps_matching_boundary_clip() {
        let mut pool = FcpAudioTrackPool::new();
        // Place the later clip first so naive overlap search would pick `later` (end=200)
        // instead of the actual outgoing boundary clip `out` (end=100 = cut_mid).
        pool.place_clip(0, dummy_clip("later", 105, 200), 2, Some("dialogue"));
        pool.place_clip(0, dummy_clip("out", 0, 100), 2, Some("dialogue"));
        pool.add_transition(
            0,
            Transition {
                name: "Audio Crossfade".into(),
                effect_id: "FFAudioTransition".into(),
                start_frame: 90,
                end_frame: 110,
                alignment: "center".into(),
                ..Default::default()
            },
        );
        let (tracks, _) = pool.finish();
        assert_eq!(tracks[0].transitions.len(), 1);
        let tr = &tracks[0].transitions[0];
        assert_eq!(tr.alignment, "end");
        assert_eq!(tr.end_frame, 100);
    }
}
