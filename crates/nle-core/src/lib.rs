pub mod error;
pub mod flatten;
pub mod mask;
pub mod model;
pub mod report;
pub mod time;

pub use error::{NleError, NleResult};
pub use flatten::{FlattenSummary, flatten_nested_and_multicam_clips};
pub use mask::*;
pub use model::*;
pub use report::*;
pub use time::{ADOBE_TICKS_PER_SECOND, Rational, frames_to_timecode, timecode_to_frames};

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Single-pass XML 1.0 text/attribute escaping that avoids allocation when the input
/// contains no special characters and strips invalid XML 1.0 control characters (`< 0x20`
/// other than `\t`, `\n`, `\r`).
pub fn xml_escape(input: &str) -> Cow<'_, str> {
    let needs_escape = input.bytes().any(|b| {
        matches!(b, b'&' | b'<' | b'>' | b'"' | b'\'')
            || (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r'))
    });
    if !needs_escape {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// Collect the selected sequences from `project` together with the full transitive closure of
/// any nested sequences, compound clips, or multicam clips referenced by them, preserving their
/// original order in `project.sequences`.
///
/// When `selected_ids` is empty, all sequences in `project` are returned.
pub fn collect_target_sequences<'a>(
    project: &'a Project,
    selected_ids: &[String],
) -> Vec<&'a Sequence> {
    if selected_ids.is_empty() {
        return project.sequences.iter().collect();
    }
    let by_id: HashMap<&str, &Sequence> = project
        .sequences
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();
    let mut needed: HashSet<&str> = HashSet::with_capacity(selected_ids.len());
    let mut queue: Vec<&str> = Vec::with_capacity(selected_ids.len());
    for id in selected_ids {
        if by_id.contains_key(id.as_str()) && needed.insert(id.as_str()) {
            queue.push(id.as_str());
        }
    }
    while let Some(seq_id) = queue.pop() {
        let Some(seq) = by_id.get(seq_id) else {
            continue;
        };
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                if clip.source_kind.is_nested_container()
                    && !clip.media_id.is_empty()
                    && by_id.contains_key(clip.media_id.as_str())
                    && needed.insert(clip.media_id.as_str())
                {
                    queue.push(clip.media_id.as_str());
                }
            }
        }
    }
    project
        .sequences
        .iter()
        .filter(|s| needed.contains(s.id.as_str()))
        .collect()
}

/// Trait implemented by every NLE project reader (Premiere `.prproj`, Resolve `.drp`, FCPXML, Kdenlive, ...).
pub trait ProjectReader {
    fn format(&self) -> NleFormat;
    fn read_file(&self, path: &Path) -> NleResult<Project>;
}

/// Trait implemented by every NLE project writer.
pub trait ProjectWriter {
    fn format(&self) -> NleFormat;
    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_borrows_clean_and_strips_invalid_control_chars() {
        let clean = xml_escape("Clip_01-Final.mov");
        assert!(matches!(clean, Cow::Borrowed(_)));
        assert_eq!(clean, "Clip_01-Final.mov");

        let dirty = xml_escape("A & B <\"C\">\x01\t\n");
        assert!(matches!(dirty, Cow::Owned(_)));
        assert_eq!(dirty, "A &amp; B &lt;&quot;C&quot;&gt;\t\n");
    }

    #[test]
    fn collect_target_sequences_includes_transitive_nested_dependencies() {
        let mk_seq = |id: &str, kind: SequenceKind, nested_ref: Option<(&str, ClipSourceKind)>| {
            let mut video_tracks = Vec::new();
            if let Some((target_id, sk)) = nested_ref {
                video_tracks.push(Track {
                    index: 0,
                    kind: TrackKind::Video,
                    name: "V1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 0,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    clips: vec![Clip {
                        source_kind: sk,
                        media_id: target_id.into(),
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                });
            }
            Sequence {
                id: id.into(),
                name: id.into(),
                kind,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks,
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: std::collections::BTreeMap::new(),
            }
        };

        let project = Project {
            sequences: vec![
                mk_seq("main", SequenceKind::Timeline, Some(("mid", ClipSourceKind::NestedSequence))),
                mk_seq("mid", SequenceKind::CompoundClip, Some(("leaf", ClipSourceKind::MulticamClip))),
                mk_seq("leaf", SequenceKind::MulticamClip, None),
                mk_seq("unused", SequenceKind::Timeline, None),
            ],
            ..Default::default()
        };

        let collected = collect_target_sequences(&project, &["main".into()]);
        let ids: Vec<&str> = collected.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["main", "mid", "leaf"]);
    }
}
