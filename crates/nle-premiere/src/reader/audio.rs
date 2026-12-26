use super::keyframes::{PremiereKeyframeCtx, parse_premiere_scalar_keyframes};
use super::media::extract_audio_stream_channels;
use super::resolve_node;
use crate::lumetri::{child_text, find_descendant, parse_keyframe_bool, parse_keyframe_scalar};
use nle_core::{AUDIO_SILENCE_DB, ScalarKeyframe, linear_to_db};
use roxmltree::Node;
use std::collections::HashMap;

/// Read Premiere Pro track mixer state from `<AudioTrack>`:
/// - `<ComponentOwner><Components>` → `<AudioFader>`: `Mute` (`bool`) and `Volume` (linear → dB)
/// - `<Panner>` → `*PanProcessor`: `Balance`/`Pan` (`0.0..=1.0` → `-100.0..=100.0`)
pub(super) fn parse_audio_track_mixer_state(
    audio_track: Option<Node<'_, '_>>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
) -> (bool, f64, f64) {
    let Some(at) = audio_track else {
        return (false, 0.0, 0.0);
    };
    let mut muted = false;
    let mut volume_db = 0.0_f64;
    let mut pan = 0.0_f64;

    if let Some(cc) = at
        .children()
        .find(|n| n.has_tag_name("ComponentOwner"))
        .and_then(|co| co.children().find(|n| n.has_tag_name("Components")))
        .and_then(|r| resolve_node(r, by_id, by_uid))
        && let Some(comps) = cc
            .children()
            .find(|n| n.has_tag_name("ComponentChain"))
            .and_then(|c| c.children().find(|n| n.has_tag_name("Components")))
    {
        for comp_ref in comps.children().filter(|n| n.has_tag_name("Component")) {
            let Some(comp) = resolve_node(comp_ref, by_id, by_uid) else {
                continue;
            };
            if !comp.has_tag_name("AudioFader") {
                continue;
            }
            let Some(params) = find_descendant(comp, "Params") else {
                continue;
            };
            for pref in params.children().filter(|n| n.has_tag_name("Param")) {
                let Some(p) = resolve_node(pref, by_id, by_uid) else {
                    continue;
                };
                let pname = child_text(p, "Name").unwrap_or_default();
                if pname == "Mute"
                    && let Some(sk) = child_text(p, "StartKeyframe")
                    && sk
                        .split(',')
                        .nth(1)
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
                {
                    muted = true;
                } else if pname.eq_ignore_ascii_case("Volume") {
                    let lin = child_text(p, "Keyframes")
                        .as_deref()
                        .and_then(parse_first_keyframe_list_scalar)
                        .or_else(|| {
                            child_text(p, "StartKeyframe")
                                .and_then(|sk| parse_keyframe_scalar(&sk))
                        })
                        .or_else(|| {
                            child_text(p, "CurrentValue")
                                .and_then(|s| s.trim().parse::<f64>().ok())
                        });
                    if let Some(v) = lin.filter(|v| v.is_finite() && *v >= 0.0) {
                        let db = linear_to_db(v);
                        if db.is_finite() && db.abs() > 1e-3 {
                            volume_db = db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
                        }
                    }
                }
            }
        }
    }

    if let Some(panner_node) = at
        .children()
        .find(|n| n.has_tag_name("Panner"))
        .and_then(|r| resolve_node(r, by_id, by_uid))
        && let Some(params) = find_descendant(panner_node, "Params")
    {
        let is_pan_processor = panner_node.tag_name().name().ends_with("PanProcessor");
        for pref in params.children().filter(|n| n.has_tag_name("Param")) {
            let Some(p) = resolve_node(pref, by_id, by_uid) else {
                continue;
            };
            let pid = child_text(p, "ParameterID").unwrap_or_default();
            let pname = child_text(p, "Name").unwrap_or_default().to_ascii_lowercase();
            let is_pan_param = pid == "1"
                || pname == "balance"
                || pname == "pan"
                || pname.contains("balance")
                || pname.contains("pan")
                || pname.is_empty();
            if is_pan_param {
                let raw = child_text(p, "Keyframes")
                    .as_deref()
                    .and_then(parse_first_keyframe_list_scalar)
                    .or_else(|| {
                        child_text(p, "StartKeyframe").and_then(|sk| parse_keyframe_scalar(&sk))
                    })
                    .or_else(|| {
                        child_text(p, "CurrentValue").and_then(|s| s.trim().parse::<f64>().ok())
                    });
                if let Some(v) = raw.filter(|v| v.is_finite()) {
                    let pval = premiere_pan_decoder(p, is_pan_processor)(v);
                    if pval.abs() > 1e-3 {
                        pan = pval;
                    }
                    break;
                }
            }
        }
    }

    (muted, volume_db, pan)
}

#[derive(Default)]
pub(super) struct PremiereAudioLayoutIndex {
    /// Maps secondary audio-stream `Media` UIDs (e.g. Streams 2..4 of a 4× mono `.mov`) to the
    /// `MasterClip`'s primary `Media` UID so all streams unify onto one `MediaAsset`.
    pub(super) secondary_media_uid_to_primary: HashMap<String, String>,
    /// Maps an `AudioMediaSource` `ObjectID` to its 1-based physical audio stream index.
    pub(super) source_id_to_stream_idx: HashMap<String, u32>,
    /// Maps a `Media` `ObjectUID` to its 1-based physical audio stream index.
    pub(super) media_uid_to_stream_idx: HashMap<String, u32>,
    /// Maps a primary `Media` `ObjectUID` to its ordered physical audio stream channel widths
    /// (e.g. `[1, 1, 1, 1]` for 4× mono PCM, `[2]` for stereo, `[1]` for mono WAV).
    pub(super) primary_uid_to_stream_channels: HashMap<String, Vec<u32>>,
}

pub(super) fn build_premiere_audio_layout_index(
    root: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    by_uid: &HashMap<&str, Node<'_, '_>>,
) -> PremiereAudioLayoutIndex {
    let mut index = PremiereAudioLayoutIndex::default();

    for mc in root.children().filter(|n| n.has_tag_name("MasterClip")) {
        let Some(clips_node) = mc.children().find(|n| n.has_tag_name("Clips")) else {
            continue;
        };
        let mut video_media_uid: Option<(String, String)> = None;
        let mut audio_streams: Vec<(String, String, String, u32)> = Vec::new(); // (src_id, media_uid, norm_path, ch)

        for clip_ref in clips_node.children().filter(|n| n.has_tag_name("Clip")) {
            let Some(clip_el) = resolve_node(clip_ref, by_id, by_uid) else {
                continue;
            };
            let Some(inner) = clip_el.children().find(|n| n.has_tag_name("Clip")) else {
                continue;
            };
            let Some(src_ref) = inner.children().find(|n| n.has_tag_name("Source")) else {
                continue;
            };
            let Some(src_el) = resolve_node(src_ref, by_id, by_uid) else {
                continue;
            };
            let src_id = src_el
                .attribute("ObjectID")
                .or_else(|| src_ref.attribute("ObjectRef"))
                .unwrap_or("")
                .to_string();
            let Some(ms) = src_el.children().find(|n| n.has_tag_name("MediaSource")) else {
                continue;
            };
            let Some(media_ref) = ms.children().find(|n| n.has_tag_name("Media")) else {
                continue;
            };
            let Some(media_el) = resolve_node(media_ref, by_id, by_uid) else {
                continue;
            };
            let m_uid = media_el
                .attribute("ObjectUID")
                .or_else(|| media_el.attribute("ObjectID"))
                .unwrap_or("")
                .to_string();
            if m_uid.is_empty() {
                continue;
            }
            let norm_path = child_text(media_el, "FilePath")
                .filter(|s| !s.is_empty())
                .or_else(|| child_text(media_el, "ActualMediaFilePath").filter(|s| !s.is_empty()))
                .unwrap_or_default()
                .replace('\\', "/");

            if clip_el.has_tag_name("VideoClip") {
                if video_media_uid.is_none() {
                    video_media_uid = Some((m_uid, norm_path));
                }
            } else if clip_el.has_tag_name("AudioClip") {
                let ch = media_el
                    .children()
                    .find(|n| n.has_tag_name("AudioStream"))
                    .and_then(|r| resolve_node(r, by_id, by_uid))
                    .and_then(extract_audio_stream_channels)
                    .or_else(|| extract_audio_stream_channels(clip_el))
                    .unwrap_or(1);
                audio_streams.push((src_id, m_uid, norm_path, ch));
            }
        }

        if audio_streams.is_empty() {
            continue;
        }
        let (primary_uid, primary_path) = video_media_uid
            .unwrap_or_else(|| (audio_streams[0].1.clone(), audio_streams[0].2.clone()));

        let mut stream_channels = Vec::with_capacity(audio_streams.len());
        for (i, (src_id, m_uid, norm_path, ch)) in audio_streams.into_iter().enumerate() {
            let stream_1based = (i as u32) + 1;
            if !src_id.is_empty() {
                index.source_id_to_stream_idx.insert(src_id, stream_1based);
            }
            index
                .media_uid_to_stream_idx
                .entry(m_uid.clone())
                .or_insert(stream_1based);
            if m_uid != primary_uid && !primary_path.is_empty() && norm_path == primary_path {
                index
                    .secondary_media_uid_to_primary
                    .insert(m_uid, primary_uid.clone());
            }
            stream_channels.push(ch);
        }
        let existing_total: u32 = index
            .primary_uid_to_stream_channels
            .get(&primary_uid)
            .map(|v| v.iter().sum())
            .unwrap_or(0);
        let new_total: u32 = stream_channels.iter().sum();
        if new_total > existing_total || !index.primary_uid_to_stream_channels.contains_key(&primary_uid)
        {
            index
                .primary_uid_to_stream_channels
                .insert(primary_uid, stream_channels);
        }
    }

    index
}

/// Convert Premiere Pro clip `AudioComponentParam` (`Internal Volume Stereo` / `Mono` `Level`)
/// normalized amplitude into canonical dB.
///
/// Verified against live Premiere Pro 2026 (`Keyframe_Test.prproj`) and Adobe ExtendScript:
/// Premiere's clip `Level` maps `0.0 dB` to `10^(-15/20) ≈ 0.177827941` and `+15.0 dB` to `1.0`.
pub(super) fn premiere_clip_level_to_db(amp: f64) -> f64 {
    if !amp.is_finite() || amp <= 1e-6 {
        AUDIO_SILENCE_DB
    } else {
        (20.0 * amp.log10() + 15.0).max(AUDIO_SILENCE_DB)
    }
}

pub(super) fn parse_volume_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    volume_db: &mut f64,
    volume_keyframes: &mut Vec<ScalarKeyframe>,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let is_track_fader = component.tag_name().name() == "AudioFader";
    let mut muted = false;
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if pname == "mute" {
            let is_muted = child_text(p, "StartKeyframe")
                .and_then(|s| parse_keyframe_bool(&s))
                .or_else(|| {
                    child_text(p, "CurrentValue").map(|s| s.trim().eq_ignore_ascii_case("true"))
                })
                .unwrap_or(false);
            if is_muted {
                muted = true;
            }
            continue;
        }
        let is_level = pid == "1" || pname == "level" || pname == "volume";
        if !is_level {
            continue;
        }
        // Track `AudioFader` sets `<UpperBound>5.623413</UpperBound>` (`1.0 = 0 dB`).
        // Clip `Internal Volume Stereo/Mono` omits `UpperBound` (`1.0 = +15 dB`, `0.177828 = 0 dB`).
        let uses_unity_one = is_track_fader
            || child_text(p, "UpperBound")
                .and_then(|s| s.trim().parse::<f64>().ok())
                .is_some_and(|ub| ub > 2.0);
        let to_db = |amp: f64| -> f64 {
            if uses_unity_one {
                linear_to_db(amp)
            } else {
                premiere_clip_level_to_db(amp)
            }
        };

        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        if !raw_kf.trim().is_empty() {
            let kfs: Vec<ScalarKeyframe> = parse_premiere_scalar_keyframes(&raw_kf, ctx)
                .into_iter()
                .map(|kf| ScalarKeyframe {
                    time_sec: kf.time_sec,
                    value: to_db(kf.value),
                    interpolation: kf.interpolation,
                })
                .collect();
            if let Some(first) = kfs.first() {
                *volume_db = first.value;
                if kfs.len() > 1 {
                    *volume_keyframes = kfs;
                }
                continue;
            }
        }
        if let Some(start_raw) = child_text(p, "StartKeyframe")
            && let Some(amp) = parse_keyframe_scalar(&start_raw)
        {
            *volume_db = to_db(amp);
        } else if let Some(cur_raw) = child_text(p, "CurrentValue")
            && let Ok(amp) = cur_raw.trim().parse::<f64>()
        {
            *volume_db = to_db(amp);
        }
    }
    if muted {
        *volume_db = AUDIO_SILENCE_DB;
        volume_keyframes.clear();
    }
}

pub(super) fn parse_first_keyframe_list_scalar(raw_kf: &str) -> Option<f64> {
    let mut best: Option<(i64, f64)> = None;
    for entry in raw_kf.split(';') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split(',');
        let Some(t_str) = parts.next() else { continue };
        let Some(v_str) = parts.next() else { continue };
        let Ok(t_ticks) = t_str.trim().parse::<i64>() else {
            continue;
        };
        let Ok(val) = v_str.trim().parse::<f64>() else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        if best.is_none_or(|(bt, _)| t_ticks < bt) {
            best = Some((t_ticks, val));
        }
    }
    best.map(|(_, v)| v)
}

pub(super) fn premiere_pan_decoder(p: Node<'_, '_>, is_pan_processor: bool) -> impl Fn(f64) -> f64 {
    let is_percent = child_text(p, "UnitsString")
        .as_deref()
        .is_some_and(|u| u.contains('%'));
    let lower_bound = child_text(p, "LowerBound").and_then(|s| s.trim().parse::<f64>().ok());
    let upper_bound = child_text(p, "UpperBound").and_then(|s| s.trim().parse::<f64>().ok());
    let is_inverted = child_text(p, "IsInverted")
        .map(|s| s.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    move |raw: f64| -> f64 {
        let pct = if is_percent
            || upper_bound.is_some_and(|u| u >= 50.0)
            || lower_bound.is_some_and(|l| l <= -50.0)
        {
            raw
        } else if lower_bound.is_some_and(|l| l < -0.5) && upper_bound.is_some_and(|u| u > 0.5) {
            raw * 100.0
        } else if is_pan_processor
            || (lower_bound.is_some_and(|l| l >= -1e-6)
                && upper_bound.is_some_and(|u| (u - 1.0).abs() < 1e-3))
        {
            if is_inverted {
                (0.5 - raw) * 200.0
            } else {
                (raw - 0.5) * 200.0
            }
        } else if raw.abs() > 1.5 {
            raw
        } else {
            raw * 100.0
        };
        pct.clamp(-100.0, 100.0)
    }
}

pub(super) fn parse_panner_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    ctx: &PremiereKeyframeCtx,
    pan: &mut f64,
    pan_keyframes: &mut Vec<ScalarKeyframe>,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let is_pan_processor = component.tag_name().name().ends_with("PanProcessor");
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_pan_param = pid == "1"
            || pname == "balance"
            || pname == "pan"
            || pname.contains("balance")
            || pname.contains("pan");
        if !is_pan_param {
            continue;
        }
        let to_canonical_pan = premiere_pan_decoder(p, is_pan_processor);

        let raw_kf = child_text(p, "Keyframes").unwrap_or_default();
        if !raw_kf.trim().is_empty() {
            let kfs: Vec<ScalarKeyframe> = parse_premiere_scalar_keyframes(&raw_kf, ctx)
                .into_iter()
                .map(|kf| ScalarKeyframe {
                    time_sec: kf.time_sec,
                    value: to_canonical_pan(kf.value),
                    interpolation: kf.interpolation,
                })
                .collect();
            if let Some(first) = kfs.first() {
                *pan = first.value;
                if kfs.len() > 1 {
                    *pan_keyframes = kfs;
                }
                return;
            }
        }
        if let Some(start_raw) = child_text(p, "StartKeyframe")
            && let Some(val) = parse_keyframe_scalar(&start_raw)
        {
            *pan = to_canonical_pan(val);
            return;
        }
        if let Some(cur_raw) = child_text(p, "CurrentValue")
            && let Ok(val) = cur_raw.trim().parse::<f64>()
            && val.is_finite()
        {
            *pan = to_canonical_pan(val);
            return;
        }
    }
}

pub(super) fn parse_pitch_shifter_component(
    component: Node<'_, '_>,
    by_id: &HashMap<&str, Node<'_, '_>>,
    pitch_semitones: &mut f64,
) {
    let Some(params_sec) = find_descendant(component, "Params") else {
        return;
    };
    let mut semi: Option<f64> = None;
    let mut cents: f64 = 0.0;
    for p_ref in params_sec.children().filter(|n| n.has_tag_name("Param")) {
        let Some(oid) = p_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(p) = by_id.get(oid).copied() else {
            continue;
        };
        let pid = child_text(p, "ParameterID").unwrap_or_default();
        let pname = child_text(p, "Name")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let val = child_text(p, "StartKeyframe")
            .and_then(|s| parse_keyframe_scalar(&s))
            .or_else(|| {
                child_text(p, "CurrentValue")
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite())
            });
        let Some(val) = val else {
            continue;
        };
        if pname.contains("cent") || pid == "2" && pname.is_empty() {
            cents = val;
        } else if pname.contains("semi")
            || pname.contains("transpose")
            || pname.contains("pitch")
            || pid == "1"
        {
            semi = Some(val);
        }
    }
    if let Some(s) = semi {
        *pitch_semitones = (s + cents / 100.0).clamp(-24.0, 24.0);
    } else if cents.abs() > 1e-4 {
        *pitch_semitones = (cents / 100.0).clamp(-24.0, 24.0);
    }
}
