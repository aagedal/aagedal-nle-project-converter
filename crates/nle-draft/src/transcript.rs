use crate::error::{DraftError, DraftResult};
use crate::time::parse_hms_seconds;
use nle_core::{Rational, SubtitleCue};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptWord {
    pub start_sec: f64,
    pub end_sec: f64,
    pub word: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<TranscriptWord>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub segments: Vec<TranscriptSegment>,
}

/// A compiled cut segment referencing a source transcript, used to deterministically
/// slice and re-time transcript cues onto the output timeline.
#[derive(Debug, Clone)]
pub struct CutTranscriptSpan {
    pub timeline_start_frame: i64,
    pub timeline_end_frame: i64,
    pub source_in_sec: f64,
    pub source_out_sec: f64,
    pub speed_factor: f64,
    pub transcript: Transcript,
}

#[derive(Debug, Clone, Copy)]
pub struct SubtitleRemapConfig {
    pub max_chars_per_line: usize,
    pub max_lines: usize,
    pub min_cue_sec: f64,
    pub max_cue_sec: f64,
}

impl Default for SubtitleRemapConfig {
    fn default() -> Self {
        Self {
            max_chars_per_line: 42,
            max_lines: 2,
            min_cue_sec: 0.25,
            max_cue_sec: 6.0,
        }
    }
}

/// Load a `.srt` or Whisper `.json` transcript file from disk (bounded to 64 MiB).
pub fn load_transcript_file(path: &Path) -> DraftResult<Transcript> {
    const MAX_TRANSCRIPT_BYTES: usize = 64 * 1024 * 1024;
    let mut file = std::fs::File::open(path)?;
    let raw = nle_core::read_to_string_bounded(&mut file, MAX_TRANSCRIPT_BYTES, "transcript file")
        .map_err(|e| DraftError::Transcript {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let path_str = path.display().to_string();
    match ext.as_str() {
        "srt" => parse_srt(&raw).map_err(|message| DraftError::Transcript {
            path: path_str,
            message,
        }),
        "json" => parse_whisper_json(&raw).map_err(|message| DraftError::Transcript {
            path: path_str,
            message,
        }),
        _ => {
            // Auto-detect JSON vs SRT
            let trimmed = raw.trim_start();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                parse_whisper_json(&raw).map_err(|message| DraftError::Transcript {
                    path: path_str,
                    message,
                })
            } else {
                parse_srt(&raw).map_err(|message| DraftError::Transcript {
                    path: path_str,
                    message,
                })
            }
        }
    }
}

/// Parse SubRip (`.srt`) content into a canonical `Transcript`.
pub fn parse_srt(input: &str) -> Result<Transcript, String> {
    let cleaned = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut segments = Vec::new();

    // Split on any blank/whitespace-only line (handles trailing spaces on blank separators).
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in cleaned.split('\n') {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line.trim_end());
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    for lines in blocks {
        if lines.is_empty() {
            continue;
        }
        // Find the timestamp line (`00:00:01,000 --> 00:00:04,200`)
        let Some((ts_idx, ts_line)) = lines
            .iter()
            .enumerate()
            .find(|(_, l)| l.contains("-->"))
        else {
            continue;
        };
        let Some((left, right)) = ts_line.split_once("-->") else {
            continue;
        };
        let start_str = left.trim();
        // SRT/VTT lines can carry trailing styling/position tags after the end timestamp
        let end_str = right.split_whitespace().next().unwrap_or("").trim();
        let start_sec = parse_hms_seconds(start_str)
            .ok_or_else(|| format!("Invalid SRT start timestamp '{start_str}'"))?;
        let end_sec = parse_hms_seconds(end_str)
            .ok_or_else(|| format!("Invalid SRT end timestamp '{end_str}'"))?;
        if start_sec < 0.0 || end_sec <= start_sec {
            continue;
        }
        let text = lines[ts_idx + 1..].join("\n").trim().to_string();
        if text.is_empty() {
            continue;
        }
        segments.push(TranscriptSegment {
            start_sec,
            end_sec,
            text,
            words: Vec::new(),
        });
    }

    Ok(Transcript {
        language: None,
        segments,
    })
}

/// Parse Whisper JSON output:
/// - OpenAI Whisper / `faster-whisper` / WhisperX: `{ "language": "en", "segments": [{ "start", "end", "text", "words": [{ "start", "end", "word" }] }] }`
/// - `whisper.cpp` JSON: `{ "result": { "language": "en" }, "transcription": [{ "offsets": { "from": ms, "to": ms }, "timestamps": { "from": "00:00:00,000", "to": "..." }, "text": "..." }] }`
/// - Flat word array or `{ "words": [...] }`
pub fn parse_whisper_json(input: &str) -> Result<Transcript, String> {
    let val: serde_json::Value =
        serde_json::from_str(input.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("Invalid Whisper JSON: {e}"))?;

    let language = val
        .get("language")
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("result")
                .and_then(|r| r.get("language"))
                .and_then(|v| v.as_str())
        })
        .map(str::to_string);

    let mut segments = Vec::new();

    if let Some(arr) = val.get("segments").and_then(|v| v.as_array()) {
        parse_whisper_segments(arr, &mut segments);
    } else if let Some(arr) = val.get("transcription").and_then(|v| v.as_array()) {
        // whisper.cpp JSON format
        for item in arr {
            let text = item
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let times = item.get("offsets").and_then(|o| {
                let from = o.get("from").and_then(json_num)?;
                let to = o.get("to").and_then(json_num)?;
                Some((from / 1000.0, to / 1000.0))
            }).or_else(|| {
                let ts = item.get("timestamps")?;
                let from = ts.get("from").and_then(|v| v.as_str()).and_then(parse_hms_seconds)?;
                let to = ts.get("to").and_then(|v| v.as_str()).and_then(parse_hms_seconds)?;
                Some((from, to))
            });
            if let Some((start_sec, end_sec)) = times
                && end_sec > start_sec
            {
                let mut words: Vec<TranscriptWord> = Vec::new();
                if let Some(tokens) = item.get("tokens").and_then(|v| v.as_array()) {
                    // whisper.cpp full JSON (`-ojf`) emits BPE subword pieces where word
                    // boundaries are encoded by a leading ASCII space (e.g. `" trans"`, `"cript"`,
                    // `"ion"`, `"."`). Rejoin continuation pieces onto the preceding word.
                    let uses_bpe_spaces = tokens.iter().any(|tok| {
                        tok.get("text")
                            .and_then(|v| v.as_str())
                            .is_some_and(|s| s.starts_with(' ') && !s.trim().is_empty())
                    });
                    for tok in tokens {
                        let tok_text = tok.get("text").and_then(|v| v.as_str()).unwrap_or("");
                        let trimmed = tok_text.trim();
                        if trimmed.is_empty() || trimmed.starts_with('[') {
                            continue;
                        }
                        if let Some(off) = tok.get("offsets")
                            && let (Some(f), Some(t)) = (
                                off.get("from").and_then(json_num),
                                off.get("to").and_then(json_num),
                            )
                            && t >= f
                        {
                            let start_s = f / 1000.0;
                            let end_s = t / 1000.0;
                            if uses_bpe_spaces
                                && !tok_text.starts_with(' ')
                                && let Some(prev) = words.last_mut()
                            {
                                prev.word.push_str(trimmed);
                                prev.end_sec = prev.end_sec.max(end_s);
                            } else {
                                words.push(TranscriptWord {
                                    start_sec: start_s,
                                    end_sec: end_s,
                                    word: trimmed.to_string(),
                                });
                            }
                        }
                    }
                }
                segments.push(TranscriptSegment {
                    start_sec,
                    end_sec,
                    text,
                    words,
                });
            }
        }
    } else if let Some(arr) = val.get("words").and_then(|v| v.as_array()) {
        let words: Vec<TranscriptWord> = arr.iter().filter_map(parse_word_obj).collect();
        if let (Some(first), Some(last)) = (words.first(), words.last()) {
            segments.push(TranscriptSegment {
                start_sec: first.start_sec,
                end_sec: last.end_sec,
                text: join_words(&words),
                words,
            });
        }
    } else if let Some(arr) = val.as_array() {
        let looks_like_words = arr.iter().any(|item| item.get("word").is_some())
            && !arr.iter().any(|item| item.get("words").is_some());
        if looks_like_words {
            let words: Vec<TranscriptWord> = arr.iter().filter_map(parse_word_obj).collect();
            if let (Some(first), Some(last)) = (words.first(), words.last()) {
                segments.push(TranscriptSegment {
                    start_sec: first.start_sec,
                    end_sec: last.end_sec,
                    text: join_words(&words),
                    words,
                });
            }
        } else {
            parse_whisper_segments(arr, &mut segments);
        }
    } else {
        return Err(
            "Unrecognized Whisper JSON structure (expected 'segments', 'transcription', 'words', or top-level array)"
                .into(),
        );
    }

    Ok(Transcript { language, segments })
}

fn parse_whisper_segments(arr: &[serde_json::Value], segments: &mut Vec<TranscriptSegment>) {
    for seg in arr {
        let Some(start) = seg.get("start").and_then(json_num) else {
            continue;
        };
        let Some(end) = seg.get("end").and_then(json_num) else {
            continue;
        };
        let text = seg
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let mut words = Vec::new();
        if let Some(w_arr) = seg.get("words").and_then(|v| v.as_array()) {
            for w in w_arr {
                if let Some(parsed) = parse_word_obj(w) {
                    words.push(parsed);
                }
            }
        }
        if start >= 0.0 && end > start && (!text.is_empty() || !words.is_empty()) {
            let effective_text = if text.is_empty() {
                join_words(&words)
            } else {
                text
            };
            segments.push(TranscriptSegment {
                start_sec: start,
                end_sec: end,
                text: effective_text,
                words,
            });
        }
    }
}

fn parse_word_obj(w: &serde_json::Value) -> Option<TranscriptWord> {
    let start_sec = w.get("start").and_then(json_num)?;
    let end_sec = w.get("end").and_then(json_num)?;
    if start_sec < 0.0 || end_sec < 0.0 {
        return None;
    }
    let raw = w
        .get("word")
        .or_else(|| w.get("text"))
        .and_then(|v| v.as_str())?
        .trim();
    if raw.is_empty() {
        return None;
    }
    Some(TranscriptWord {
        start_sec,
        end_sec: end_sec.max(start_sec),
        word: raw.to_string(),
    })
}

fn json_num(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn join_words(words: &[TranscriptWord]) -> String {
    let mut out = String::new();
    for w in words {
        let t = w.word.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty()
            && !t.starts_with([',', '.', '!', '?', ';', ':', ')', ']', '\'', '’'])
        {
            out.push(' ');
        }
        out.push_str(t);
    }
    out
}

/// Deterministically slice and re-time transcript cues from compiled spine/multicam cuts
/// into `nle_core::SubtitleCue` entries on the output timeline.
pub fn remap_transcripts_to_cues(
    spans: &[CutTranscriptSpan],
    seq_fps: Rational,
    cfg: SubtitleRemapConfig,
) -> Vec<SubtitleCue> {
    let fps_f = seq_fps.as_f64();
    let mut cues: Vec<SubtitleCue> = Vec::new();
    let mut next_idx = 1usize;

    for span in spans {
        if span.timeline_end_frame <= span.timeline_start_frame
            || !span.speed_factor.is_finite()
            || span.speed_factor <= 0.0
        {
            continue;
        }
        let speed = span.speed_factor.clamp(0.01, 1000.0);

        // Collect word-level items when available for the cut; otherwise fall back to segments.
        let mut cut_words: Vec<TranscriptWord> = Vec::new();
        let mut fallback_segments: Vec<TranscriptSegment> = Vec::new();

        for seg in &span.transcript.segments {
            if seg.end_sec <= span.source_in_sec || seg.start_sec >= span.source_out_sec {
                continue;
            }
            if !seg.words.is_empty() {
                for w in &seg.words {
                    let mid = 0.5 * (w.start_sec + w.end_sec);
                    if mid >= span.source_in_sec && mid <= span.source_out_sec {
                        let s = w.start_sec.max(span.source_in_sec);
                        let e = w.end_sec.min(span.source_out_sec).max(s);
                        cut_words.push(TranscriptWord {
                            start_sec: (s - span.source_in_sec) / speed,
                            end_sec: (e - span.source_in_sec) / speed,
                            word: w.word.clone(),
                        });
                    }
                }
            } else {
                let s = seg.start_sec.max(span.source_in_sec);
                let e = seg.end_sec.min(span.source_out_sec);
                if e > s {
                    fallback_segments.push(TranscriptSegment {
                        start_sec: (s - span.source_in_sec) / speed,
                        end_sec: (e - span.source_in_sec) / speed,
                        text: seg.text.clone(),
                        words: Vec::new(),
                    });
                }
            }
        }

        if !cut_words.is_empty() {
            let grouped = group_words_into_cues(&cut_words, cfg);
            for (rel_start, rel_end, text) in grouped {
                let start_off = (rel_start * fps_f)
                    .round()
                    .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                    as i64;
                let end_off = (rel_end * fps_f)
                    .round()
                    .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                    as i64;
                let start_f = span
                    .timeline_start_frame
                    .saturating_add(start_off)
                    .clamp(span.timeline_start_frame, span.timeline_end_frame);
                if start_f >= span.timeline_end_frame {
                    continue;
                }
                let mut end_f = span
                    .timeline_start_frame
                    .saturating_add(end_off)
                    .clamp(start_f, span.timeline_end_frame);
                if end_f <= start_f {
                    end_f = start_f.saturating_add(1).min(span.timeline_end_frame);
                }
                if end_f > start_f && !text.trim().is_empty() {
                    cues.push(SubtitleCue {
                        id: format!("sub-{next_idx:04}"),
                        start_frame: start_f,
                        end_frame: end_f,
                        text,
                        enabled: true,
                        style_override: None,
                    });
                    next_idx += 1;
                }
            }
        }

        for seg in fallback_segments {
            let start_off = (seg.start_sec * fps_f)
                .round()
                .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                as i64;
            let end_off = (seg.end_sec * fps_f)
                .round()
                .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64)
                as i64;
            let start_f = span
                .timeline_start_frame
                .saturating_add(start_off)
                .clamp(span.timeline_start_frame, span.timeline_end_frame);
            let end_f = span
                .timeline_start_frame
                .saturating_add(end_off)
                .clamp(start_f, span.timeline_end_frame);
            if end_f > start_f && !seg.text.trim().is_empty() {
                cues.push(SubtitleCue {
                    id: format!("sub-{next_idx:04}"),
                    start_frame: start_f,
                    end_frame: end_f,
                    text: wrap_text(&seg.text, cfg.max_chars_per_line, cfg.max_lines),
                    enabled: true,
                    style_override: None,
                });
                next_idx += 1;
            }
        }
    }

    // Sort and ensure cues never overlap each other
    cues.sort_by_key(|c| (c.start_frame, c.end_frame));
    for i in 1..cues.len() {
        if cues[i].start_frame < cues[i - 1].end_frame {
            cues[i - 1].end_frame = cues[i].start_frame;
        }
    }
    cues.retain(|c| c.end_frame > c.start_frame);
    cues
}

fn group_words_into_cues(
    words: &[TranscriptWord],
    cfg: SubtitleRemapConfig,
) -> Vec<(f64, f64, String)> {
    let max_chars = cfg.max_chars_per_line.clamp(10, 10_000);
    let max_lines = cfg.max_lines.clamp(1, 100);
    let max_total_chars = max_chars.saturating_mul(max_lines);
    let mut out = Vec::new();
    let mut cur: Vec<&TranscriptWord> = Vec::new();
    let mut cur_len = 0usize;

    for w in words {
        let w_len = w.word.chars().count();
        let pause_gap = cur
            .last()
            .map(|prev| w.start_sec - prev.end_sec)
            .unwrap_or(0.0);
        let cur_dur = cur
            .first()
            .map(|first| w.end_sec - first.start_sec)
            .unwrap_or(0.0);
        let prev_sentence_end = cur
            .last()
            .is_some_and(|p| p.word.ends_with(['.', '!', '?']));

        let should_flush = !cur.is_empty()
            && (cur_len.saturating_add(1).saturating_add(w_len) > max_total_chars
                || pause_gap > 0.75
                || cur_dur > cfg.max_cue_sec
                || (prev_sentence_end && cur_len >= max_chars / 2));

        if should_flush {
            flush_word_group(&cur, cfg, &mut out);
            cur.clear();
            cur_len = 0;
        }

        if cur_len > 0 {
            cur_len = cur_len.saturating_add(1);
        }
        cur_len = cur_len.saturating_add(w_len);
        cur.push(w);
    }

    if !cur.is_empty() {
        flush_word_group(&cur, cfg, &mut out);
    }
    out
}

fn flush_word_group(
    cur: &[&TranscriptWord],
    cfg: SubtitleRemapConfig,
    out: &mut Vec<(f64, f64, String)>,
) {
    let owned: Vec<TranscriptWord> = cur.iter().map(|w| (*w).clone()).collect();
    let start = owned.first().map(|w| w.start_sec).unwrap_or(0.0);
    let end = owned
        .last()
        .map(|w| w.end_sec)
        .unwrap_or(start)
        .max(start + cfg.min_cue_sec);
    let text = wrap_text(&join_words(&owned), cfg.max_chars_per_line, cfg.max_lines);
    if !text.is_empty() {
        out.push((start, end, text));
    }
}

pub(crate) fn wrap_text(raw: &str, max_chars: usize, max_lines: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() || max_chars == 0 || max_lines <= 1 {
        return collapsed;
    }
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in collapsed.split_whitespace() {
        let cur_len = cur.chars().count();
        let w_len = word.chars().count();
        if !cur.is_empty()
            && cur_len.saturating_add(1).saturating_add(w_len) > max_chars
            && lines.len().saturating_add(1) < max_lines
        {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_and_remaps_to_cut_timeline() {
        let srt = "\
1
00:00:01,000 --> 00:00:03,500
Welcome to the show.

2
00:00:10,000 --> 00:00:14,000
This part gets selected
for the rough cut.
";
        let tr = parse_srt(srt).unwrap();
        assert_eq!(tr.segments.len(), 2);
        assert!((tr.segments[0].start_sec - 1.0).abs() < 1e-6);
        assert!((tr.segments[1].end_sec - 14.0).abs() < 1e-6);

        // Select only 10.0s..14.0s placed at timeline frame 50..150 @ 25fps
        let cues = remap_transcripts_to_cues(
            &[CutTranscriptSpan {
                timeline_start_frame: 50,
                timeline_end_frame: 150,
                source_in_sec: 10.0,
                source_out_sec: 14.0,
                speed_factor: 1.0,
                transcript: tr,
            }],
            Rational::FPS_25,
            SubtitleRemapConfig::default(),
        );
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].start_frame, 50);
        assert_eq!(cues[0].end_frame, 150);
        assert!(cues[0].text.contains("This part gets selected"));
    }

    #[test]
    fn parses_openai_whisper_json_with_word_timestamps() {
        let json = r#"{
            "language": "en",
            "segments": [
                {
                    "start": 5.0,
                    "end": 9.0,
                    "text": "Hello world this is a great take.",
                    "words": [
                        { "start": 5.0, "end": 5.4, "word": "Hello" },
                        { "start": 5.4, "end": 5.9, "word": "world" },
                        { "start": 6.0, "end": 6.3, "word": "this" },
                        { "start": 6.3, "end": 6.6, "word": "is" },
                        { "start": 6.6, "end": 6.8, "word": "a" },
                        { "start": 6.8, "end": 7.3, "word": "great" },
                        { "start": 7.3, "end": 8.0, "word": "take." }
                    ]
                }
            ]
        }"#;
        let tr = parse_whisper_json(json).unwrap();
        assert_eq!(tr.language.as_deref(), Some("en"));
        assert_eq!(tr.segments.len(), 1);
        assert_eq!(tr.segments[0].words.len(), 7);

        // Trim into the middle of the sentence (6.0s..8.5s) -> only "this is a great take."
        let cues = remap_transcripts_to_cues(
            &[CutTranscriptSpan {
                timeline_start_frame: 0,
                timeline_end_frame: 63,
                source_in_sec: 6.0,
                source_out_sec: 8.5,
                speed_factor: 1.0,
                transcript: tr,
            }],
            Rational::FPS_25,
            SubtitleRemapConfig::default(),
        );
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "this is a great take.");
        assert_eq!(cues[0].start_frame, 0);
        assert_eq!(cues[0].end_frame, 50);
    }

    #[test]
    fn parses_whisper_cpp_json_format() {
        let json = r#"{
            "result": { "language": "nb" },
            "transcription": [
                {
                    "timestamps": { "from": "00:00:01,500", "to": "00:00:04,000" },
                    "offsets": { "from": 1500, "to": 4000 },
                    "text": "Hei verden"
                }
            ]
        }"#;
        let tr = parse_whisper_json(json).unwrap();
        assert_eq!(tr.language.as_deref(), Some("nb"));
        assert_eq!(tr.segments.len(), 1);
        assert!((tr.segments[0].start_sec - 1.5).abs() < 1e-6);
        assert_eq!(tr.segments[0].text, "Hei verden");

        // whisper.cpp -ojf BPE subword pieces rejoin on leading-space word boundaries
        let ojf_json = r#"{
            "transcription": [
                {
                    "offsets": { "from": 0, "to": 2000 },
                    "text": " transcription works.",
                    "tokens": [
                        { "text": " trans", "offsets": { "from": 0, "to": 300 } },
                        { "text": "cript", "offsets": { "from": 300, "to": 600 } },
                        { "text": "ion", "offsets": { "from": 600, "to": 900 } },
                        { "text": " works", "offsets": { "from": 1000, "to": 1600 } },
                        { "text": ".", "offsets": { "from": 1600, "to": 1800 } }
                    ]
                }
            ]
        }"#;
        let ojf_tr = parse_whisper_json(ojf_json).unwrap();
        assert_eq!(ojf_tr.segments.len(), 1);
        let words: Vec<&str> = ojf_tr.segments[0]
            .words
            .iter()
            .map(|w| w.word.as_str())
            .collect();
        assert_eq!(words, vec!["transcription", "works."]);
        assert!((ojf_tr.segments[0].words[0].end_sec - 0.9).abs() < 1e-6);
        assert!((ojf_tr.segments[0].words[1].end_sec - 1.8).abs() < 1e-6);
    }

    #[test]
    fn remap_transcripts_handles_word_on_cut_out_boundary_without_panicking() {
        let json = r#"{
            "language": "en",
            "segments": [
                {
                    "id": 0,
                    "start": 0.0,
                    "end": 1.0,
                    "text": "edge",
                    "words": [
                        { "word": "edge", "start": 0.99, "end": 1.0 }
                    ]
                }
            ]
        }"#;
        let tr = parse_whisper_json(json).unwrap();
        let cues = remap_transcripts_to_cues(
            &[CutTranscriptSpan {
                timeline_start_frame: 0,
                timeline_end_frame: 25,
                source_in_sec: 0.0,
                source_out_sec: 1.0,
                speed_factor: 1.0,
                transcript: tr,
            }],
            Rational::FPS_25,
            SubtitleRemapConfig::default(),
        );
        // Word rounds right onto timeline_end_frame=25; must not panic on clamp(26, 25).
        assert!(cues.is_empty());
    }

    #[test]
    fn parses_srt_with_space_blank_lines_and_whisper_top_level_arrays() {
        // Blank separator line containing spaces + bare CR line endings
        let srt = "1\r00:00:01,000 --> 00:00:02,500\rFirst cue\r   \r2\r00:00:03,000 --> 00:00:04,500\rSecond cue\r";
        let tr = parse_srt(srt).unwrap();
        assert_eq!(tr.segments.len(), 2);
        assert_eq!(tr.segments[0].text, "First cue");
        assert_eq!(tr.segments[1].text, "Second cue");

        // Top-level word array
        let word_arr = r#"[
            { "start": 0.0, "end": 0.5, "word": "Hello" },
            { "start": 0.5, "end": 1.0, "word": "world" }
        ]"#;
        let tr_w = parse_whisper_json(word_arr).unwrap();
        assert_eq!(tr_w.segments.len(), 1);
        assert_eq!(tr_w.segments[0].text, "Hello world");
        assert_eq!(tr_w.segments[0].words.len(), 2);

        // Top-level segment array
        let seg_arr = r#"[
            { "start": 0.0, "end": 2.0, "text": "Part one" },
            { "start": 2.5, "end": 4.0, "text": "Part two" }
        ]"#;
        let tr_s = parse_whisper_json(seg_arr).unwrap();
        assert_eq!(tr_s.segments.len(), 2);
        assert_eq!(tr_s.segments[1].text, "Part two");
    }
}
