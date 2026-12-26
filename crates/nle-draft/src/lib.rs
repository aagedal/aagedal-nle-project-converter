pub mod compile;
pub mod error;
pub mod init;
pub mod manifest;
pub mod native_probe;
pub mod patch;
pub mod schema;
pub mod spec;
pub mod time;
pub mod transcript;

pub use compile::{
    AnchorSummary, CompileOptions, CompiledDraft, DraftReport, SequenceSummary, compile_draft,
    fail_if_invalid,
};
pub use error::{Diagnostic, DiagnosticSeverity, DraftError, DraftResult};
pub use init::{InitDraftOptions, InitSortOrder, init_draft_from_manifest};
pub use manifest::{
    AssetEntry, FfprobeProber, MediaManifest, MediaProber, ScanOptions, TimecodeSyncGroup,
    detect_timecode_sync_groups, parse_ffprobe_json, scan_media_folder,
};
pub use native_probe::{
    FallbackProber, NativeProber, ProberMode, probe_isobmff_reader, probe_jpeg_reader,
    probe_png_reader, probe_wav_reader,
};
pub use patch::{
    PatchOptions, PatchReport, PatchSpec, PatchSubtitleTrackSpec, SequencePatchSpec,
    SubtitleCueUpdate, SubtitleRetimeSpec, apply_patch_to_project,
};
pub use schema::{draft_spec_json_schema, media_manifest_json_schema, patch_spec_json_schema};
pub use spec::*;
pub use time::{Anchor, AnchorEdge, AnchorRef, ExplicitTime, FpsSpec, ResolutionSpec, TimeValue};
pub use transcript::{
    CutTranscriptSpan, SubtitleRemapConfig, Transcript, TranscriptSegment, TranscriptWord,
    load_transcript_file, parse_srt, parse_whisper_json, remap_transcripts_to_cues,
};

#[cfg(test)]
mod tests;
