use crate::error::Diagnostic;
use crate::spec::SubtitleTrackSpec;
use crate::time::{ResolvedSpan, seconds_to_frames};
use crate::transcript::{CutTranscriptSpan, SubtitleRemapConfig, remap_transcripts_to_cues};
use nle_core::{Rational, SubtitleCue, SubtitleTrack};
use std::collections::BTreeMap;

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_subtitle_tracks(
    subtitles: &[SubtitleTrackSpec],
    diag_prefix: &str,
    seq_fps: Rational,
    start_tc_frame: i64,
    anchors: &BTreeMap<String, ResolvedSpan>,
    transcript_spans: &[CutTranscriptSpan],
    diags: &mut Vec<Diagnostic>,
) -> Vec<SubtitleTrack> {
    let mut subtitle_tracks: Vec<SubtitleTrack> = Vec::new();
    for (st_pos, st_spec) in subtitles.iter().enumerate() {
        let st_path = format!("{diag_prefix}.subtitles[{st_pos}]");
        let mut cues: Vec<SubtitleCue> = Vec::new();
        if st_spec.auto_from_transcripts {
            let cfg = SubtitleRemapConfig {
                max_chars_per_line: st_spec.max_chars_per_line.max(10),
                max_lines: st_spec.max_lines.max(1),
                ..Default::default()
            };
            cues.extend(remap_transcripts_to_cues(transcript_spans, seq_fps, cfg));
        }
        let mut used_cue_ids: std::collections::HashSet<String> =
            cues.iter().map(|c| c.id.clone()).collect();
        let mut next_cue_num = cues.len() + 1;
        for (c_pos, cs) in st_spec.cues.iter().enumerate() {
            let c_path = format!("{st_path}.cues[{c_pos}]");
            let start_f = match cs.at.resolve(seq_fps, start_tc_frame, anchors) {
                Ok(f) => f.max(0),
                Err(e) => {
                    diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.at")), e));
                    continue;
                }
            };
            let end_f = if let Some(end_a) = &cs.end {
                match end_a.resolve(seq_fps, start_tc_frame, anchors) {
                    Ok(f) => f,
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_ANCHOR", Some(format!("{c_path}.end")), e));
                        continue;
                    }
                }
            } else if let Some(dur_tv) = &cs.duration {
                match dur_tv.to_relative_frames(seq_fps) {
                    Ok(d) => start_f.saturating_add(d),
                    Err(e) => {
                        diags.push(Diagnostic::error("INVALID_TIME", Some(format!("{c_path}.duration")), e));
                        continue;
                    }
                }
            } else {
                start_f.saturating_add(seconds_to_frames(3.0, seq_fps).unwrap_or(75))
            };
            if end_f <= start_f {
                diags.push(Diagnostic::error(
                    "INVALID_SUBTITLE_RANGE",
                    Some(c_path),
                    "Subtitle cue end must be after start",
                ));
                continue;
            }
            let cue_id = loop {
                let candidate = format!("sub-{next_cue_num:04}");
                next_cue_num += 1;
                if used_cue_ids.insert(candidate.clone()) {
                    break candidate;
                }
            };
            cues.push(SubtitleCue {
                id: cue_id,
                start_frame: start_f,
                end_frame: end_f,
                text: cs.text.clone(),
                enabled: cs.enabled,
                style_override: None,
            });
        }
        cues.sort_by_key(|c| (c.start_frame, c.end_frame));
        let inferred_lang = st_spec.language.clone().or_else(|| {
            transcript_spans
                .iter()
                .find_map(|s| s.transcript.language.clone())
        });
        subtitle_tracks.push(SubtitleTrack {
            index: st_pos + 1,
            name: st_spec
                .name
                .clone()
                .unwrap_or_else(|| format!("Subtitle {}", st_pos + 1)),
            language: inferred_lang,
            enabled: st_spec.enabled,
            locked: false,
            style: st_spec.style.clone(),
            cues,
        });
    }
    subtitle_tracks
}
