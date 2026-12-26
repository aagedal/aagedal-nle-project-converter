use crate::error::Diagnostic;
use crate::spec::TitleSpec;
use crate::time::{Anchor, ResolvedSpan, TimeValue};
use nle_core::{Clip, ClipSourceKind, MediaKind, Rational, SequenceKind, TitleData, convert_frames};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use super::assets::lookup_asset_index;
use super::{AssetRecord, CompiledContainer};

#[derive(Debug, Clone)]
pub(super) enum ResolvedSource {
    Media(usize),
    Container(String),
}

impl ResolvedSource {
    pub(super) fn timing_info(
        &self,
        records: &[AssetRecord],
        containers: &HashMap<String, CompiledContainer>,
    ) -> (Rational, i64, i64) {
        match self {
            Self::Media(i) => {
                let a = &records[*i].asset;
                (a.frame_rate, a.source_tc_frame, a.duration_frames.max(1))
            }
            Self::Container(id) => {
                let c = &containers[id];
                (c.fps, 0, c.duration_frames.max(1))
            }
        }
    }

    pub(super) fn label<'a>(
        &'a self,
        records: &'a [AssetRecord],
        containers: &'a HashMap<String, CompiledContainer>,
    ) -> &'a str {
        match self {
            Self::Media(i) => &records[*i].rel_path,
            Self::Container(id) => &containers[id].name,
        }
    }

    pub(super) fn has_video(
        &self,
        records: &[AssetRecord],
        containers: &HashMap<String, CompiledContainer>,
    ) -> bool {
        match self {
            Self::Media(i) => records[*i].asset.media_kind != MediaKind::Audio,
            Self::Container(id) => containers[id].has_video,
        }
    }

    pub(super) fn has_audio(
        &self,
        records: &[AssetRecord],
        containers: &HashMap<String, CompiledContainer>,
    ) -> bool {
        match self {
            Self::Media(i) => records[*i].asset.audio_channels > 0,
            Self::Container(id) => containers[id].has_audio,
        }
    }

    pub(super) fn transcript_path<'a>(
        &'a self,
        records: &'a [AssetRecord],
        containers: &'a HashMap<String, CompiledContainer>,
    ) -> Option<&'a Path> {
        match self {
            Self::Media(i) => records[*i].transcript_path.as_deref(),
            Self::Container(id) => containers[id].transcript_path.as_deref(),
        }
    }

    pub(super) fn transcript_offset_sec(&self, containers: &HashMap<String, CompiledContainer>) -> f64 {
        match self {
            Self::Media(_) => 0.0,
            Self::Container(id) => containers[id].transcript_offset_sec,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_clip_source(
    media: Option<&str>,
    multicam: Option<&str>,
    compound: Option<&str>,
    c_path: &str,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    containers: &HashMap<String, CompiledContainer>,
    used_assets: &mut BTreeSet<usize>,
    diags: &mut Vec<Diagnostic>,
) -> Option<ResolvedSource> {
    let count =
        usize::from(media.is_some()) + usize::from(multicam.is_some()) + usize::from(compound.is_some());
    if count == 0 {
        diags.push(Diagnostic::error(
            "MISSING_CLIP_SOURCE",
            Some(c_path.into()),
            "Clip must specify one of 'media', 'multicam', or 'compound'",
        ));
        return None;
    }
    if count > 1 {
        diags.push(Diagnostic::error(
            "AMBIGUOUS_CLIP_SOURCE",
            Some(c_path.into()),
            "Clip cannot specify more than one of 'media', 'multicam', and 'compound'",
        ));
        return None;
    }
    if let Some(m) = media {
        match lookup_asset_index(records, rel_to_idx, m) {
            Some(idx) => {
                used_assets.insert(idx);
                Some(ResolvedSource::Media(idx))
            }
            None => {
                diags.push(Diagnostic::error(
                    "MEDIA_NOT_FOUND",
                    Some(format!("{c_path}.media")),
                    format!("Media file '{m}' was not found in scanned manifest"),
                ));
                None
            }
        }
    } else if let Some(mc) = multicam {
        match containers.get(mc) {
            Some(c) if c.kind == SequenceKind::MulticamClip => {
                Some(ResolvedSource::Container(mc.to_string()))
            }
            _ => {
                diags.push(Diagnostic::error(
                    "MULTICAM_NOT_FOUND",
                    Some(format!("{c_path}.multicam")),
                    format!("Multicam container '{mc}' is not defined in 'multicams'"),
                ));
                None
            }
        }
    } else if let Some(cp) = compound {
        match containers.get(cp) {
            Some(c) if c.kind == SequenceKind::CompoundClip => {
                Some(ResolvedSource::Container(cp.to_string()))
            }
            _ => {
                diags.push(Diagnostic::error(
                    "COMPOUND_NOT_FOUND",
                    Some(format!("{c_path}.compound")),
                    format!("Compound container '{cp}' is not defined in 'compounds'"),
                ));
                None
            }
        }
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_source_and_end(
    start_frame: i64,
    source_in: Option<&TimeValue>,
    source_out: Option<&TimeValue>,
    duration: Option<&TimeValue>,
    end_anchor: Option<&Anchor>,
    is_still: bool,
    default_still_frames: i64,
    speed_percent: f64,
    speed_abs: f64,
    src_fps: Rational,
    src_tc_frame: i64,
    src_dur_frames: i64,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    anchors: &BTreeMap<String, ResolvedSpan>,
    label: &str,
    c_path: &str,
    clamp: bool,
    diags: &mut Vec<Diagnostic>,
) -> (i64, i64, i64) {
    let explicit_end_tl = end_anchor.and_then(|ea| match ea.resolve(seq_fps, seq_start_tc_frame, anchors) {
        Ok(f) => Some(f),
        Err(e) => {
            diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.end")), e));
            None
        }
    });

    if is_still {
        let end_frame = explicit_end_tl
            .or_else(|| {
                duration.and_then(|d| {
                    d.to_relative_frames(seq_fps)
                        .map(|f| start_frame + f)
                        .map_err(|e| {
                            diags.push(Diagnostic::error(
                                "INVALID_TIME",
                                Some(format!("{c_path}.duration")),
                                e,
                            ));
                        })
                        .ok()
                })
            })
            .unwrap_or(start_frame + default_still_frames);
        let dur = (end_frame - start_frame).max(0);
        if dur == 0 {
            diags.push(Diagnostic::error(
                "INVALID_CLIP_DURATION",
                Some(c_path.into()),
                format!("Clip '{label}' resolved to zero/negative duration"),
            ));
        }
        return (0, dur, end_frame);
    }

    let s_in = match source_in {
        Some(tv) => match tv.to_source_frames(src_fps, src_tc_frame) {
            Ok(f) => f,
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.in")), e));
                return (0, 0, start_frame);
            }
        },
        None => 0,
    };

    // Determine source_out & timeline end
    let (raw_out, explicit_tl_dur) = if let Some(tv) = source_out {
        match tv.to_source_frames(src_fps, src_tc_frame) {
            Ok(f) => (f, None),
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.out")), e));
                return (0, 0, start_frame);
            }
        }
    } else if let Some(tl_end) = explicit_end_tl {
        let tl_dur = tl_end.saturating_sub(start_frame);
        if tl_dur <= 0 {
            diags.push(Diagnostic::error(
                "INVALID_CLIP_RANGE",
                Some(format!("{c_path}.end")),
                format!("Clip '{label}' end ({tl_end}) must be after start ({start_frame})"),
            ));
            return (0, 0, start_frame);
        }
        let src_span = if speed_percent.abs() < 1e-6 {
            1
        } else {
            (convert_frames(tl_dur, seq_fps, src_fps) as f64 * speed_abs)
                .round()
                .clamp(1.0, (i64::MAX / 2) as f64) as i64
        };
        (s_in.saturating_add(src_span), Some(tl_dur))
    } else if let Some(dur_tv) = duration {
        match dur_tv.to_relative_frames(seq_fps) {
            Ok(tl_dur) if tl_dur > 0 => {
                let src_span = if speed_percent.abs() < 1e-6 {
                    1
                } else {
                    (convert_frames(tl_dur, seq_fps, src_fps) as f64 * speed_abs)
                        .round()
                        .clamp(1.0, (i64::MAX / 2) as f64) as i64
                };
                (s_in.saturating_add(src_span), Some(tl_dur))
            }
            Ok(_) => {
                diags.push(Diagnostic::error(
                    "INVALID_CLIP_DURATION",
                    Some(format!("{c_path}.duration")),
                    "Clip duration must be > 0",
                ));
                return (0, 0, start_frame);
            }
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.duration")), e));
                return (0, 0, start_frame);
            }
        }
    } else {
        (src_dur_frames, None)
    };

    let (ci, co) = validate_source_range(
        s_in,
        raw_out,
        src_dur_frames,
        false,
        label,
        c_path,
        clamp,
        diags,
    );
    if co <= ci {
        return (0, 0, start_frame);
    }

    let tl_dur = if speed_percent.abs() < 1e-6 {
        explicit_tl_dur.unwrap_or(default_still_frames).max(1)
    } else if let Some(ed) = explicit_tl_dur
        && ci == s_in
        && co == raw_out
    {
        ed.max(1)
    } else {
        let src_span_seq = convert_frames(co.saturating_sub(ci), src_fps, seq_fps) as f64;
        (src_span_seq / speed_abs)
            .round()
            .clamp(1.0, (i64::MAX / 2) as f64) as i64
    };

    (ci, co, start_frame.saturating_add(tl_dur))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn validate_source_range(
    src_in: i64,
    src_out: i64,
    src_dur: i64,
    is_still: bool,
    label: &str,
    diag_path: &str,
    clamp: bool,
    diags: &mut Vec<Diagnostic>,
) -> (i64, i64) {
    if is_still {
        return (0, src_out.max(1));
    }
    let mut ci = src_in;
    let mut co = src_out;

    if ci < 0 {
        let msg = format!("Source in-point ({ci}f) for '{label}' is negative");
        if clamp {
            diags.push(Diagnostic::warning("SOURCE_IN_CLAMPED", Some(format!("{diag_path}.in")), msg));
            ci = 0;
        } else {
            diags.push(Diagnostic::error("SOURCE_OUT_OF_BOUNDS", Some(format!("{diag_path}.in")), msg));
            return (0, 0);
        }
    }
    if co > src_dur {
        let msg = format!(
            "Source out-point ({co}f) for '{label}' exceeds asset duration ({src_dur}f)"
        );
        if clamp {
            diags.push(Diagnostic::warning("SOURCE_OUT_CLAMPED", Some(format!("{diag_path}.out")), msg));
            co = src_dur;
        } else {
            diags.push(Diagnostic::error("SOURCE_OUT_OF_BOUNDS", Some(format!("{diag_path}.out")), msg));
            return (0, 0);
        }
    }
    if co <= ci {
        diags.push(Diagnostic::error(
            "INVALID_SOURCE_RANGE",
            Some(diag_path.into()),
            format!("Source out ({co}f) must be greater than source in ({ci}f) for '{label}'"),
        ));
        return (0, 0);
    }
    (ci, co)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_synthetic_end(
    start_frame: i64,
    end: Option<&Anchor>,
    duration: Option<&TimeValue>,
    default_frames: i64,
    seq_fps: Rational,
    seq_start_tc_frame: i64,
    anchors: &BTreeMap<String, ResolvedSpan>,
    c_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> i64 {
    if let Some(ea) = end {
        match ea.resolve(seq_fps, seq_start_tc_frame, anchors) {
            Ok(f) if f > start_frame => return f,
            Ok(f) => {
                diags.push(Diagnostic::error(
                    "INVALID_CLIP_RANGE",
                    Some(format!("{c_path}.end")),
                    format!("Clip end ({f}) must be after start ({start_frame})"),
                ));
                return start_frame;
            }
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.end")), e));
                return start_frame;
            }
        }
    }
    if let Some(dur) = duration {
        match dur.to_relative_frames(seq_fps) {
            Ok(f) if f > 0 => return start_frame + f,
            Ok(_) => {
                diags.push(Diagnostic::error(
                    "INVALID_CLIP_DURATION",
                    Some(format!("{c_path}.duration")),
                    "Clip duration must be > 0",
                ));
                return start_frame;
            }
            Err(e) => {
                diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.duration")), e));
                return start_frame;
            }
        }
    }
    start_frame + default_frames
}

pub(super) fn make_base_media_clip(
    id: String,
    rec: &AssetRecord,
    start_frame: i64,
    end_frame: i64,
    src_in: i64,
    src_out: i64,
) -> Clip {
    Clip {
        id,
        name: rec.asset.name.clone(),
        media_id: rec.asset.id.clone(),
        media_path: rec.asset.path.clone(),
        media_kind: rec.asset.media_kind,
        source_kind: ClipSourceKind::Media,
        start_frame,
        end_frame,
        source_in_frame: src_in,
        source_out_frame: src_out,
        source_fps: rec.asset.frame_rate,
        source_width: rec.asset.width,
        source_height: rec.asset.height,
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn make_source_clip(
    id: String,
    source: &ResolvedSource,
    records: &[AssetRecord],
    containers: &HashMap<String, CompiledContainer>,
    start_frame: i64,
    end_frame: i64,
    src_in: i64,
    src_out: i64,
    is_audio: bool,
) -> Clip {
    match source {
        ResolvedSource::Media(idx) => {
            let mut c = make_base_media_clip(id, &records[*idx], start_frame, end_frame, src_in, src_out);
            if is_audio {
                c.media_kind = MediaKind::Audio;
            }
            c
        }
        ResolvedSource::Container(cid) => {
            let cont = &containers[cid];
            Clip {
                id,
                name: cont.name.clone(),
                media_id: cont.seq_id.clone(),
                media_path: String::new(),
                media_kind: if is_audio {
                    MediaKind::Audio
                } else {
                    MediaKind::Video
                },
                source_kind: match cont.kind {
                    SequenceKind::MulticamClip => ClipSourceKind::MulticamClip,
                    SequenceKind::CompoundClip => ClipSourceKind::CompoundClip,
                    SequenceKind::Timeline => ClipSourceKind::NestedSequence,
                },
                start_frame,
                end_frame,
                source_in_frame: src_in,
                source_out_frame: src_out,
                source_fps: cont.fps,
                source_width: cont.width,
                source_height: cont.height,
                ..Default::default()
            }
        }
    }
}

pub(super) fn make_title_clip(
    id: String,
    name: Option<String>,
    title: &TitleSpec,
    start_frame: i64,
    end_frame: i64,
    seq_fps: Rational,
) -> Clip {
    let first_line = title.text.lines().next().unwrap_or("Title").trim();
    let clip_name = name.unwrap_or_else(|| {
        if first_line.is_empty() {
            "Title".to_string()
        } else {
            first_line.chars().take(40).collect()
        }
    });
    Clip {
        id,
        name: clip_name,
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::Title,
        start_frame,
        end_frame,
        source_in_frame: 0,
        source_out_frame: end_frame - start_frame,
        source_fps: seq_fps,
        title_data: Some(TitleData {
            text: title.text.clone(),
            kind: title.kind,
            style: title.resolved_style(),
        }),
        ..Default::default()
    }
}
