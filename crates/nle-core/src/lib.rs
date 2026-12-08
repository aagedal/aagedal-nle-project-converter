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
pub use time::{
    ADOBE_TICKS_PER_SECOND, Rational, convert_frames, frames_to_timecode,
    frames_to_timecode_with_df, timecode_to_frames,
};

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

thread_local! {
    /// Optional thread-scoped allowlist of canonical root directories for opportunistic local media
    /// probing (`probe_mov_mp4_rotation`, Resolve MXF header sniffing, `.nleproject` auto-relink).
    /// `None` means unrestricted (CLI / GUI default); `Some(roots)` restricts opportunistic probes
    /// strictly to canonicalized paths inside one of `roots` (used by sandboxed `nle-mcp`).
    static LOCAL_MEDIA_PROBE_ROOTS: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
}

/// Execute `f` with opportunistic local media probing restricted to `roots` on the current thread.
/// Restores the previous scope even if `f` panics.
pub fn with_local_media_probe_roots<R>(roots: Vec<PathBuf>, f: impl FnOnce() -> R) -> R {
    struct ResetGuard(Option<Vec<PathBuf>>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            LOCAL_MEDIA_PROBE_ROOTS.with(|cell| {
                *cell.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = LOCAL_MEDIA_PROBE_ROOTS.with(|cell| cell.borrow_mut().replace(roots));
    let _guard = ResetGuard(prev);
    f()
}

/// Returns `true` if opportunistic local filesystem probing/auto-relinking of `path` is permitted
/// in the current thread's probe-root scope.
pub fn local_media_probe_allowed(path: &Path) -> bool {
    LOCAL_MEDIA_PROBE_ROOTS.with(|cell| {
        let borrow = cell.borrow();
        let Some(roots) = borrow.as_ref() else {
            return true;
        };
        if roots.is_empty() {
            return false;
        }
        let Ok(canon) = std::fs::canonicalize(path) else {
            return false;
        };
        roots.iter().any(|root| canon.starts_with(root))
    })
}

/// Read all bytes from `reader` up to `limit` bytes, failing with `NleError::Archive` if the
/// stream produces more than `limit` bytes (defending against decompression bombs).
pub fn read_to_end_bounded<R: Read>(
    reader: &mut R,
    limit: usize,
    context: &str,
) -> NleResult<Vec<u8>> {
    let mut out = Vec::new();
    let take_cap = (limit as u64).saturating_add(1);
    reader.take(take_cap).read_to_end(&mut out)?;
    if out.len() > limit {
        return Err(NleError::Archive(format!(
            "{context} exceeded maximum allowed decompressed size of {limit} bytes"
        )));
    }
    Ok(out)
}

/// Read UTF-8 text from `reader` up to `limit` bytes, failing with `NleError::Archive` if the
/// stream produces more than `limit` bytes.
pub fn read_to_string_bounded<R: Read>(
    reader: &mut R,
    limit: usize,
    context: &str,
) -> NleResult<String> {
    let bytes = read_to_end_bounded(reader, limit, context)?;
    String::from_utf8(bytes)
        .map_err(|e| NleError::Archive(format!("{context} is not valid UTF-8: {e}")))
}

/// Copy at most `limit` bytes from `reader` into `writer`, returning `NleError::Archive` if
/// `reader` yields more than `limit` bytes.
pub fn copy_bounded<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    limit: u64,
    context: &str,
) -> NleResult<u64> {
    let mut limited = reader.take(limit.saturating_add(1));
    let copied = std::io::copy(&mut limited, writer)?;
    if copied > limit {
        return Err(NleError::Archive(format!(
            "{context} exceeded maximum allowed extracted size of {limit} bytes"
        )));
    }
    Ok(copied)
}

/// Atomically write to `path` by creating a unique sibling temporary file, passing it to
/// `writer_fn`, syncing to disk, and renaming it into place. Removes the temp file on any error
/// so existing output files are never truncated or corrupted mid-write.
pub fn atomic_write_with<T, E, F>(path: &Path, writer_fn: F) -> Result<T, E>
where
    E: From<std::io::Error>,
    F: FnOnce(&mut std::fs::File) -> Result<T, E>,
{
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let raw_stem = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("tmp");
    let stem = if raw_stem.len() > 180 {
        let mut end = 180;
        while end > 0 && !raw_stem.is_char_boundary(end) {
            end -= 1;
        }
        if end == 0 { "tmp" } else { &raw_stem[..end] }
    } else {
        raw_stem
    };
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(
        ".{stem}.{}.{nonce}.{seq}.tmp",
        std::process::id()
    ));
    let write_res = (|| -> Result<T, E> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        let out = writer_fn(&mut f)?;
        f.sync_all()?;
        Ok(out)
    })();
    match write_res {
        Ok(val) => {
            if let Err(e) = std::fs::rename(&tmp_path, path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(e.into());
            }
            Ok(val)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            Err(e)
        }
    }
}

/// Atomically write `data` to `path` via a unique sibling temporary file followed by `rename`.
/// Prevents corrupting existing files (including `settings.json` or in-place project overwrites)
/// if a write fails mid-way.
pub fn atomic_write_bytes(path: &Path, data: &[u8]) -> std::io::Result<()> {
    atomic_write_with(path, |f| f.write_all(data))
}

/// Inspect an XML document's prolog and reject any internal DTD subset (`<!DOCTYPE ... [...]>`),
/// which would otherwise enable XML entity-expansion ("Billion Laughs") memory amplification if
/// parsed with `allow_dtd: true`.
///
/// Bare/external `<!DOCTYPE name ...>` headers (such as `<!DOCTYPE fcpxml>`, `<!DOCTYPE xmeml>`,
/// `<!DOCTYPE plist PUBLIC ...>`, `<!DOCTYPE ozxmlscene>`) are stripped so callers can safely
/// parse the returned slice with `roxmltree::ParsingOptions { allow_dtd: false, .. }`.
/// Returns `Cow::Borrowed(xml)` with zero allocation when no `<!DOCTYPE` is present.
pub fn strip_safe_xml_doctype(xml: &str) -> NleResult<Cow<'_, str>> {
    let bytes = xml.as_bytes();
    let mut i = if xml.starts_with('\u{FEFF}') { 3 } else { 0 };
    let mut doctype_span: Option<(usize, usize)> = None;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'<' {
            break;
        }
        if bytes[i..].starts_with(b"<?") {
            let Some(rel_end) = xml[i + 2..].find("?>") else {
                break;
            };
            i += 2 + rel_end + 2;
        } else if bytes[i..].starts_with(b"<!--") {
            let Some(rel_end) = xml[i + 4..].find("-->") else {
                break;
            };
            i += 4 + rel_end + 3;
        } else if bytes[i..].starts_with(b"<!DOCTYPE")
            && bytes
                .get(i + 9)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
        {
            if doctype_span.is_some() {
                return Err(NleError::Xml(
                    "XML document contains multiple DOCTYPE declarations".into(),
                ));
            }
            let start = i;
            let mut j = i + 9;
            let mut quote: Option<u8> = None;
            let mut end = None;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else {
                    match b {
                        b'"' | b'\'' => quote = Some(b),
                        b'[' => {
                            return Err(NleError::Xml(
                                "XML internal DTD subset / ENTITY declarations are not permitted"
                                    .into(),
                            ));
                        }
                        b'>' => {
                            end = Some(j + 1);
                            break;
                        }
                        _ => {}
                    }
                }
                j += 1;
            }
            let Some(dt_end) = end else {
                return Err(NleError::Xml("Unterminated XML DOCTYPE declaration".into()));
            };
            doctype_span = Some((start, dt_end));
            i = dt_end;
        } else {
            // Reached the root start tag (or other prolog terminator)
            break;
        }
    }

    let res = match doctype_span {
        None => Cow::Borrowed(xml),
        Some((start, end)) => {
            let mut out = String::with_capacity(xml.len() - (end - start));
            out.push_str(&xml[..start]);
            out.push_str(&xml[end..]);
            Cow::Owned(out)
        }
    };
    check_xml_nesting_depth(&res, MAX_XML_NESTING_DEPTH)?;
    Ok(res)
}

const MAX_XML_NESTING_DEPTH: usize = 256;

/// O(N) iterative scan that rejects XML with element nesting deeper than `max_depth` before
/// handing it to `roxmltree` (protecting against parser and DOM-walker stack overflows).
fn check_xml_nesting_depth(xml: &str, max_depth: usize) -> NleResult<()> {
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < bytes.len() {
        let Some(rel_lt) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        i += rel_lt;
        if bytes[i..].starts_with(b"<!--") {
            let Some(rel_end) = xml[i + 4..].find("-->") else {
                break;
            };
            i += 4 + rel_end + 3;
        } else if bytes[i..].starts_with(b"<![CDATA[") {
            let Some(rel_end) = xml[i + 9..].find("]]>") else {
                break;
            };
            i += 9 + rel_end + 3;
        } else if bytes[i..].starts_with(b"<?") {
            let Some(rel_end) = xml[i + 2..].find("?>") else {
                break;
            };
            i += 2 + rel_end + 2;
        } else if bytes[i..].starts_with(b"<!") {
            let mut j = i + 2;
            let mut quote: Option<u8> = None;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    j += 1;
                    break;
                }
                j += 1;
            }
            i = j;
        } else if bytes[i..].starts_with(b"</") {
            let Some(rel_gt) = bytes[i + 2..].iter().position(|&b| b == b'>') else {
                break;
            };
            depth = depth.saturating_sub(1);
            i += 2 + rel_gt + 1;
        } else {
            // Opening or self-closing tag
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            let mut prev_non_ws = 0u8;
            let mut closed = false;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    closed = true;
                    j += 1;
                    break;
                } else if !b.is_ascii_whitespace() {
                    prev_non_ws = b;
                }
                j += 1;
            }
            if !closed {
                break;
            }
            if prev_non_ws != b'/' {
                depth += 1;
                if depth > max_depth {
                    return Err(NleError::Xml(format!(
                        "XML element nesting depth exceeded maximum allowed depth ({max_depth})"
                    )));
                }
            }
            i = j;
        }
    }
    Ok(())
}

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

/// Normalize a rotation angle in degrees to a canonical right-angle value (`0`, `90`, `180`, `270`).
pub fn normalize_rotation_deg(deg: i32) -> u16 {
    let q = ((deg as f64 / 90.0).round() as i32).rem_euclid(4);
    (q * 90) as u16
}

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

/// Physical audio stream layout probed directly from a local media container header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerAudioProbe {
    /// Channel count of each physical audio stream in container order (e.g. `[1, 1, 1, 1]` for
    /// 4 discrete mono tracks in a QuickTime `.mov`, `[2]` for stereo `.mp4`, `[1]` for mono `.wav`).
    pub stream_channels: Vec<u32>,
    /// Sample rate in Hz (e.g. `48000`), if detected.
    pub sample_rate: Option<u32>,
    /// Canonical audio codec label (`"Linear PCM"`, `"AAC"`, `"AC3"`, `"MP3"`, `"FLAC"`), if detected.
    pub codec_name: Option<String>,
    /// Bits per sample (e.g. `16`, `24`, `32`), if detected.
    pub bit_depth: Option<u32>,
}

fn normalize_local_probe_path(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut fs_path = if let Some(rest) = trimmed.strip_prefix("file://localhost") {
        percent_decode_path(rest)
    } else if let Some(rest) = trimmed.strip_prefix("file://") {
        percent_decode_path(rest)
    } else {
        trimmed.to_string()
    };
    // Strip leading `/` before a Windows drive letter (`file:///C:/...` -> `C:/...`).
    if fs_path.len() >= 3
        && fs_path.as_bytes()[0] == b'/'
        && fs_path.as_bytes()[1].is_ascii_alphabetic()
        && fs_path.as_bytes()[2] == b':'
    {
        fs_path.remove(0);
    }
    // Avoid opening FIFOs, device nodes, or UNC shares (`\\server\share`) from untrusted project metadata.
    if fs_path.starts_with("\\\\") || fs_path.starts_with("//") {
        return None;
    }
    if !local_media_probe_allowed(Path::new(&fs_path)) {
        return None;
    }
    let meta = std::fs::metadata(&fs_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(fs_path)
}

/// Best-effort pure-Rust probe of a local media file's physical audio stream layout, sample rate,
/// and codec (`MOV`/`MP4`/`M4A`, `WAV`/`RF64`, `AIFF`/`AIFC`, `FLAC`).
///
/// Uses `Seek` to skip `mdat` payloads so multi-gigabyte media files are inspected in microseconds
/// without spawning external binaries.
pub fn probe_local_audio_layout(path: &str) -> Option<ContainerAudioProbe> {
    let fs_path = normalize_local_probe_path(path)?;
    let ext = Path::new(&fs_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let mut file = std::fs::File::open(&fs_path).ok()?;
    match ext.as_str() {
        "mov" | "mp4" | "m4v" | "m4a" | "qt" | "3gp" | "3g2" => {
            parse_mov_mp4_audio_from_reader(&mut file)
        }
        "wav" | "bwf" | "rf64" => parse_wav_audio_from_reader(&mut file),
        "aif" | "aiff" | "aifc" => parse_aiff_audio_from_reader(&mut file),
        "flac" => parse_flac_audio_from_reader(&mut file),
        _ => None,
    }
}

fn read_isobmff_moov<R: std::io::Read + std::io::Seek>(reader: &mut R) -> Option<Vec<u8>> {
    use std::io::SeekFrom;
    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;

    let mut pos = 0u64;
    let mut hdr = [0u8; 8];
    let mut ext_buf = [0u8; 8];
    let mut safety = 0u32;
    while pos + 8 <= file_len && safety < 4096 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        reader.read_exact(&mut hdr).ok()?;
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let kind = &hdr[4..8];
        let (box_size, header_len) = if size32 == 1 {
            if pos + 16 > file_len {
                break;
            }
            reader.read_exact(&mut ext_buf).ok()?;
            (u64::from_be_bytes(ext_buf), 16u64)
        } else if size32 == 0 {
            (file_len - pos, 8u64)
        } else {
            (size32, 8u64)
        };
        if box_size < header_len || pos.saturating_add(box_size) > file_len {
            break;
        }
        if kind == b"moov" {
            let payload_len_u64 = box_size - header_len;
            if payload_len_u64 > 64 * 1024 * 1024 {
                return None;
            }
            let payload_len = usize::try_from(payload_len_u64).ok()?;
            let mut buf = vec![0u8; payload_len];
            reader.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        pos += box_size;
    }
    None
}

/// Parse physical audio stream channel counts, sample rate, and codec from any seekable
/// QuickTime / MP4 stream.
pub fn parse_mov_mp4_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    let moov = read_isobmff_moov(reader)?;
    let mut stream_channels = Vec::new();
    let mut sample_rate: Option<u32> = None;
    let mut codec_name: Option<String> = None;
    let mut bit_depth: Option<u32> = None;

    for (kind, trak) in iter_isobmff_children(&moov) {
        if &kind != b"trak" {
            continue;
        }
        let Some((_, mdia)) = iter_isobmff_children(trak).find(|(k, _)| k == b"mdia") else {
            continue;
        };
        let is_sound = iter_isobmff_children(mdia)
            .any(|(k, d)| &k == b"hdlr" && d.len() >= 12 && &d[8..12] == b"soun");
        if !is_sound {
            continue;
        }
        let Some((_, minf)) = iter_isobmff_children(mdia).find(|(k, _)| k == b"minf") else {
            continue;
        };
        let Some((_, stbl)) = iter_isobmff_children(minf).find(|(k, _)| k == b"stbl") else {
            continue;
        };
        let Some((_, stsd)) = iter_isobmff_children(stbl).find(|(k, _)| k == b"stsd") else {
            continue;
        };
        // stsd FullBox: [ver+flags: 4][entry_count: 4][entries...]
        if stsd.len() < 16 {
            continue;
        }
        if let Some((fourcc, entry)) = iter_isobmff_children(&stsd[8..]).next() {
            // AudioSampleEntry body (after 8-byte box header):
            // [reserved: 6][data_ref_idx: 2][version: 2][rev: 2][vendor: 4] = 16 bytes
            // v0/v1: [channelcount: u16 @16][samplesize: u16 @18][comp: 2][pkt: 2][samplerate 16.16: u32 @24]
            // v2:    [always3: 2 @16][always16: 2 @18][...-2: 2][0: 2][0x10000: 4][sizeOfStruct: 4 @28]
            //        [audioSampleRate: f64be @32][numAudioChannels: u32be @40][7f000000: 4 @44][bitsPerChannel: u32be @48]
            if entry.len() < 28 {
                continue;
            }
            let version = u16::from_be_bytes([entry[8], entry[9]]);
            let (ch, sr, bd) = if version == 2 && entry.len() >= 52 {
                let sr_f = f64::from_be_bytes(entry[32..40].try_into().ok()?);
                let sr_u = if sr_f.is_finite() && (8000.0..=384_000.0).contains(&sr_f) {
                    Some(sr_f.round() as u32)
                } else {
                    None
                };
                let ch_u = u32::from_be_bytes(entry[40..44].try_into().ok()?).clamp(1, 32);
                let bd_u = u32::from_be_bytes(entry[48..52].try_into().ok()?);
                (ch_u, sr_u, (bd_u > 0 && bd_u <= 64).then_some(bd_u))
            } else {
                let ch_u = u16::from_be_bytes([entry[16], entry[17]]) as u32;
                let bd_u = u16::from_be_bytes([entry[18], entry[19]]) as u32;
                let sr_fixed = u32::from_be_bytes([entry[24], entry[25], entry[26], entry[27]]);
                let sr_u = sr_fixed >> 16;
                (
                    ch_u.clamp(1, 32),
                    (8000..=384_000).contains(&sr_u).then_some(sr_u),
                    (bd_u > 0 && bd_u <= 64).then_some(bd_u),
                )
            };
            stream_channels.push(ch);
            if sample_rate.is_none() {
                sample_rate = sr;
            }
            if bit_depth.is_none() {
                bit_depth = bd;
            }
            if codec_name.is_none() {
                codec_name = match &fourcc {
                    b"lpcm" | b"sowt" | b"twos" | b"in24" | b"in32" | b"fl32" | b"fl64"
                    | b"raw " => Some("Linear PCM".to_string()),
                    b"mp4a" => Some("AAC".to_string()),
                    b"ac-3" | b"ec-3" => Some("AC3".to_string()),
                    b".mp3" => Some("MP3".to_string()),
                    b"fLaC" => Some("FLAC".to_string()),
                    _ => None,
                };
            }
        }
    }

    if stream_channels.is_empty() {
        return None;
    }
    Some(ContainerAudioProbe {
        stream_channels,
        sample_rate,
        codec_name,
        bit_depth,
    })
}

/// Parse channel count, sample rate, and bit depth from any seekable WAV / BWF / RF64 stream.
pub fn parse_wav_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    use std::io::SeekFrom;
    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut riff = [0u8; 12];
    reader.read_exact(&mut riff).ok()?;
    if (&riff[0..4] != b"RIFF" && &riff[0..4] != b"RF64") || &riff[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12u64;
    let mut hdr = [0u8; 8];
    let mut safety = 0u32;
    while pos + 8 <= file_len && safety < 256 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        reader.read_exact(&mut hdr).ok()?;
        let cid = &hdr[0..4];
        let csize = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        if cid == b"fmt " && csize >= 16 {
            let mut fmt = [0u8; 16];
            reader.read_exact(&mut fmt).ok()?;
            let fmt_tag = u16::from_le_bytes([fmt[0], fmt[1]]);
            let ch = u16::from_le_bytes([fmt[2], fmt[3]]) as u32;
            let sr = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            let bps = u16::from_le_bytes([fmt[14], fmt[15]]) as u32;
            if ch == 0 || ch > 32 {
                return None;
            }
            let codec = match fmt_tag {
                1 | 3 | 0xFFFE => Some("Linear PCM".to_string()),
                _ => None,
            };
            return Some(ContainerAudioProbe {
                stream_channels: vec![ch],
                sample_rate: (8000..=384_000).contains(&sr).then_some(sr),
                codec_name: codec,
                bit_depth: (bps > 0 && bps <= 64).then_some(bps),
            });
        }
        // RIFF chunks are word-aligned (padded to even byte boundary).
        pos = pos.checked_add(8)?.checked_add(csize + (csize & 1))?;
    }
    None
}

fn parse_aiff_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    use std::io::SeekFrom;
    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut form = [0u8; 12];
    reader.read_exact(&mut form).ok()?;
    if &form[0..4] != b"FORM" || (&form[8..12] != b"AIFF" && &form[8..12] != b"AIFC") {
        return None;
    }
    let mut pos = 12u64;
    let mut hdr = [0u8; 8];
    let mut safety = 0u32;
    while pos + 8 <= file_len && safety < 256 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        reader.read_exact(&mut hdr).ok()?;
        let cid = &hdr[0..4];
        let csize = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        if cid == b"COMM" && csize >= 18 {
            let mut comm = [0u8; 18];
            reader.read_exact(&mut comm).ok()?;
            let ch = u16::from_be_bytes([comm[0], comm[1]]) as u32;
            let bps = u16::from_be_bytes([comm[6], comm[7]]) as u32;
            // Decode 80-bit IEEE 754 extended sample rate (bytes 8..18).
            let exp = (u16::from_be_bytes([comm[8], comm[9]]) & 0x7FFF) as i32 - 16383;
            let mant = u64::from_be_bytes(comm[10..18].try_into().ok()?);
            let sr = if (0..=30).contains(&exp) && mant != 0 {
                let val = (mant >> (63 - exp)) as u32;
                (8000..=384_000).contains(&val).then_some(val)
            } else {
                None
            };
            if ch == 0 || ch > 32 {
                return None;
            }
            return Some(ContainerAudioProbe {
                stream_channels: vec![ch],
                sample_rate: sr,
                codec_name: Some("Linear PCM".to_string()),
                bit_depth: (bps > 0 && bps <= 64).then_some(bps),
            });
        }
        pos = pos.checked_add(8)?.checked_add(csize + (csize & 1))?;
    }
    None
}

fn parse_flac_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    use std::io::SeekFrom;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = [0u8; 42];
    reader.read_exact(&mut buf).ok()?;
    if &buf[0..4] != b"fLaC" || (buf[4] & 0x7F) != 0 {
        return None;
    }
    // STREAMINFO bytes 18..22 (offset +8 -> buf[18..22]):
    // 20-bit sample rate | 3-bit (channels - 1) | 5-bit (bps - 1) | 4-bit total_samples_hi
    let packed = u32::from_be_bytes([buf[18], buf[19], buf[20], buf[21]]);
    let sr = packed >> 12;
    let ch = ((packed >> 9) & 0x7) + 1;
    let bps = ((packed >> 4) & 0x1F) + 1;
    Some(ContainerAudioProbe {
        stream_channels: vec![ch],
        sample_rate: (8000..=384_000).contains(&sr).then_some(sr),
        codec_name: Some("FLAC".to_string()),
        bit_depth: Some(bps),
    })
}

/// Best-effort probe of a QuickTime / MP4 / ISOBMFF file's video track `tkhd` display matrix
/// rotation in clockwise degrees (`0`, `90`, `180`, `270`).
///
/// Uses `Seek` to skip `mdat` payloads so multi-gigabyte media files are inspected in microseconds.
/// Returns `None` if the path is not a QuickTime/MP4 container, does not exist on disk, cannot be
/// opened, or contains no video `tkhd` matrix.
pub fn probe_mov_mp4_rotation(path: &str) -> Option<u16> {
    let fs_path = normalize_local_probe_path(path)?;
    let ext = Path::new(&fs_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    if !matches!(ext.as_str(), "mov" | "mp4" | "m4v" | "qt" | "3gp" | "3g2") {
        return None;
    }
    let mut file = std::fs::File::open(&fs_path).ok()?;
    parse_mov_mp4_rotation_from_reader(&mut file)
}

/// Parse the primary video track's `tkhd` display rotation (`0`, `90`, `180`, `270` degrees CW)
/// from any seekable QuickTime / MP4 stream.
pub fn parse_mov_mp4_rotation_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<u16> {
    let moov = read_isobmff_moov(reader)?;
    parse_moov_video_rotation(&moov)
}

fn iter_isobmff_children(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        if pos + 8 > data.len() {
            return None;
        }
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().ok()?;
        let (box_size, header_len) = if size32 == 1 {
            if pos + 16 > data.len() {
                return None;
            }
            let s64 = u64::from_be_bytes(data[pos + 8..pos + 16].try_into().ok()?);
            (usize::try_from(s64).ok()?, 16usize)
        } else if size32 == 0 {
            (data.len() - pos, 8usize)
        } else {
            (size32, 8usize)
        };
        if box_size < header_len || pos.checked_add(box_size)? > data.len() {
            return None;
        }
        let payload = &data[pos + header_len..pos + box_size];
        pos += box_size;
        Some((kind, payload))
    })
}

fn parse_moov_video_rotation(moov: &[u8]) -> Option<u16> {
    for (kind, trak) in iter_isobmff_children(moov) {
        if &kind != b"trak" {
            continue;
        }
        let mut is_video = false;
        let mut tkhd_payload: Option<&[u8]> = None;
        for (ckind, cdata) in iter_isobmff_children(trak) {
            if &ckind == b"tkhd" {
                tkhd_payload = Some(cdata);
            } else if &ckind == b"mdia" {
                for (mkind, mdata) in iter_isobmff_children(cdata) {
                    // FullBox hdlr: [ver+flags: 4][pre_defined: 4][handler_type: 4]
                    if &mkind == b"hdlr" && mdata.len() >= 12 && &mdata[8..12] == b"vide" {
                        is_video = true;
                    }
                }
            }
        }
        if !is_video {
            continue;
        }
        if let Some(tkhd) = tkhd_payload {
            let Some(&version) = tkhd.first() else {
                continue;
            };
            let matrix_off = match version {
                0 => 40usize,
                1 => 52usize,
                _ => continue,
            };
            if tkhd.len() < matrix_off + 36 {
                continue;
            }
            let a = i32::from_be_bytes(tkhd[matrix_off..matrix_off + 4].try_into().ok()?) as f64;
            let b =
                i32::from_be_bytes(tkhd[matrix_off + 4..matrix_off + 8].try_into().ok()?) as f64;
            if a.abs() < 1.0 && b.abs() < 1.0 {
                continue;
            }
            let deg = b.atan2(a).to_degrees().rem_euclid(360.0);
            let snapped = ((deg / 90.0).round() as i32).rem_euclid(4) * 90;
            return Some(snapped as u16);
        }
    }
    None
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
                    volume_db: 0.0,
                    pan: 0.0,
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

    #[test]
    fn parses_isobmff_tkhd_rotation_matrices_across_all_right_angles() {
        fn box_bytes(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + payload.len());
            out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out
        }

        fn make_mov(version: u8, a: i32, b: i32, c: i32, d: i32) -> Vec<u8> {
            let mut tkhd = vec![0u8; if version == 0 { 84 } else { 96 }];
            tkhd[0] = version;
            let moff = if version == 0 { 40 } else { 52 };
            tkhd[moff..moff + 4].copy_from_slice(&a.to_be_bytes());
            tkhd[moff + 4..moff + 8].copy_from_slice(&b.to_be_bytes());
            tkhd[moff + 12..moff + 16].copy_from_slice(&c.to_be_bytes());
            tkhd[moff + 16..moff + 20].copy_from_slice(&d.to_be_bytes());
            let mut hdlr = vec![0u8; 16];
            hdlr[8..12].copy_from_slice(b"vide");
            let mdia = box_bytes(b"mdia", &box_bytes(b"hdlr", &hdlr));
            let mut trak_payload = box_bytes(b"tkhd", &tkhd);
            trak_payload.extend_from_slice(&mdia);
            let moov = box_bytes(b"moov", &box_bytes(b"trak", &trak_payload));
            let mut file = box_bytes(b"ftyp", b"qt  \x00\x00\x00\x00");
            file.extend_from_slice(&box_bytes(b"mdat", &[0u8; 128]));
            file.extend_from_slice(&moov);
            file
        }

        const ONE: i32 = 1 << 16;
        for (ver, a, b, c, d, expected) in [
            (0u8, ONE, 0, 0, ONE, 0u16),
            (0, 0, ONE, -ONE, 0, 90),
            (0, -ONE, 0, 0, -ONE, 180),
            (0, 0, -ONE, ONE, 0, 270),
            (1, 0, ONE, -ONE, 0, 90),
            (1, -ONE, 0, 0, -ONE, 180),
        ] {
            let bytes = make_mov(ver, a, b, c, d);
            let mut cursor = std::io::Cursor::new(bytes);
            assert_eq!(
                parse_mov_mp4_rotation_from_reader(&mut cursor),
                Some(expected),
                "version={ver} expected {expected}°"
            );
        }
    }

    #[test]
    fn strip_safe_xml_doctype_strips_bare_headers_and_rejects_entity_subsets() {
        let plain = "<fcpxml version=\"1.11\"/>";
        assert!(matches!(strip_safe_xml_doctype(plain).unwrap(), Cow::Borrowed(_)));

        let bare = "<?xml version=\"1.0\"?>\n<!DOCTYPE fcpxml>\n<fcpxml version=\"1.11\"/>";
        let stripped = strip_safe_xml_doctype(bare).unwrap();
        assert!(!stripped.contains("DOCTYPE"));
        assert!(stripped.contains("<fcpxml"));

        let plist = "<?xml version=\"1.0\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist/>";
        let stripped_plist = strip_safe_xml_doctype(plist).unwrap();
        assert!(!stripped_plist.contains("DOCTYPE"));
        assert!(stripped_plist.contains("<plist/>"));

        let bomb = "<?xml version=\"1.0\"?>\n<!DOCTYPE fcpxml [\n<!ENTITY a \"AAAA\">\n<!ENTITY b \"&a;&a;\">\n]>\n<fcpxml>&b;</fcpxml>";
        assert!(strip_safe_xml_doctype(bomb).is_err());
    }

    #[test]
    fn atomic_write_with_preserves_existing_file_on_error() {
        let path = std::env::temp_dir().join(format!(
            "nle_core_atomic_preserve_{}.txt",
            std::process::id()
        ));
        std::fs::write(&path, b"original content").unwrap();
        let res: Result<(), std::io::Error> = atomic_write_with(&path, |f| {
            f.write_all(b"partial corrupt")?;
            Err(std::io::Error::other("simulated disk failure"))
        });
        assert!(res.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original content");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn probes_multi_mono_mov_and_mono_wav_audio_layouts() {
        fn box_bytes(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + payload.len());
            out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out
        }

        // Build a synthetic 4x mono PCM .mov (4 `soun` tracks with `sowt` 1ch 48kHz 16-bit)
        let mut moov_payload = Vec::new();
        for _ in 0..4 {
            let mut hdlr = vec![0u8; 16];
            hdlr[8..12].copy_from_slice(b"soun");
            let mut entry = vec![0u8; 28];
            entry[16..18].copy_from_slice(&1u16.to_be_bytes()); // 1 channel
            entry[18..20].copy_from_slice(&16u16.to_be_bytes()); // 16-bit
            entry[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes()); // 48000 Hz 16.16
            let mut stsd = vec![0u8; 8];
            stsd[4..8].copy_from_slice(&1u32.to_be_bytes()); // 1 entry
            stsd.extend_from_slice(&box_bytes(b"sowt", &entry));
            let stbl = box_bytes(b"stbl", &box_bytes(b"stsd", &stsd));
            let minf = box_bytes(b"minf", &stbl);
            let mut mdia_payload = box_bytes(b"hdlr", &hdlr);
            mdia_payload.extend_from_slice(&minf);
            let trak = box_bytes(b"trak", &box_bytes(b"mdia", &mdia_payload));
            moov_payload.extend_from_slice(&trak);
        }
        let mut mov = box_bytes(b"ftyp", b"qt  \x00\x00\x00\x00");
        mov.extend_from_slice(&box_bytes(b"mdat", &[0u8; 64]));
        mov.extend_from_slice(&box_bytes(b"moov", &moov_payload));

        let mov_probe =
            parse_mov_mp4_audio_from_reader(&mut std::io::Cursor::new(mov)).expect("probe mov");
        assert_eq!(mov_probe.stream_channels, vec![1, 1, 1, 1]);
        assert_eq!(mov_probe.sample_rate, Some(48_000));
        assert_eq!(mov_probe.codec_name.as_deref(), Some("Linear PCM"));
        assert_eq!(mov_probe.bit_depth, Some(16));

        // Build a synthetic mono 32-bit float 48kHz WAV
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&36u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        wav.extend_from_slice(&1u16.to_le_bytes()); // 1 channel (mono)
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&32u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&0u32.to_le_bytes());

        let wav_probe =
            parse_wav_audio_from_reader(&mut std::io::Cursor::new(wav)).expect("probe wav");
        assert_eq!(wav_probe.stream_channels, vec![1]);
        assert_eq!(wav_probe.sample_rate, Some(48_000));
        assert_eq!(wav_probe.codec_name.as_deref(), Some("Linear PCM"));
        assert_eq!(wav_probe.bit_depth, Some(32));
    }

    #[test]
    fn atomic_write_handles_near_name_max_filenames() {
        let dir = std::env::temp_dir().join(format!("nle_atomic_long_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let long_name = format!("{}.json", "a".repeat(235));
        let path = dir.join(&long_name);
        atomic_write_bytes(&path, b"hello").expect("atomic write near 255-byte filename");
        assert_eq!(std::fs::read(&path).unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
