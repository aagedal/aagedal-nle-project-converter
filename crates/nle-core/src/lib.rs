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
    ADOBE_TICKS_PER_SECOND, Rational, convert_frames, frames_to_timecode, timecode_to_frames,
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
    let stem = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("tmp");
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
        let mut f = std::fs::File::create(&tmp_path)?;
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

/// Best-effort probe of a QuickTime / MP4 / ISOBMFF file's video track `tkhd` display matrix
/// rotation in clockwise degrees (`0`, `90`, `180`, `270`).
///
/// Uses `Seek` to skip `mdat` payloads so multi-gigabyte media files are inspected in microseconds.
/// Returns `None` if the path is not a QuickTime/MP4 container, does not exist on disk, cannot be
/// opened, or contains no video `tkhd` matrix.
pub fn probe_mov_mp4_rotation(path: &str) -> Option<u16> {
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
    let ext = Path::new(&fs_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    if !matches!(ext.as_str(), "mov" | "mp4" | "m4v" | "qt" | "3gp" | "3g2") {
        return None;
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
    let mut file = std::fs::File::open(&fs_path).ok()?;
    parse_mov_mp4_rotation_from_reader(&mut file)
}

/// Parse the primary video track's `tkhd` display rotation (`0`, `90`, `180`, `270` degrees CW)
/// from any seekable QuickTime / MP4 stream.
pub fn parse_mov_mp4_rotation_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<u16> {
    use std::io::SeekFrom;

    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;

    let mut pos = 0u64;
    let mut hdr = [0u8; 8];
    let mut ext_buf = [0u8; 8];

    // Scan top-level atoms for `moov`, seeking past `mdat` without reading it.
    let mut moov_bytes: Option<Vec<u8>> = None;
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
            moov_bytes = Some(buf);
            break;
        }
        pos += box_size;
    }

    let moov = moov_bytes?;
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
}
