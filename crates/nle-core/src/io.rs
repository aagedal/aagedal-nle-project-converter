use crate::{NleError, NleResult};
use std::io::{Read, Write};
use std::path::Path;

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
