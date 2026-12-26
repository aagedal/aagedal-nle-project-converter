use super::xml_helpers::{
    ResolveTargetError, detect_prproj_version_from_xml, read_maybe_gzip_bounded,
    resolve_target_version, write_downgraded_prproj_xml, write_file_checked,
};
use super::{
    FIRST_PRODUCTION_PROJECT_VERSION, FIRST_UTF8_PRODSET_VERSION, MAX_PRODSET_BYTES,
    MAX_PRPROJ_XML_BYTES, ProdsetDowngradeReport, ProdsetVersionInfo, ProductionDowngradeReport,
    format_premiere_version, release_for_project_version,
};
use nle_core::{NleError, NleResult};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

// ── Premiere Pro Productions (`.prodset` + folder mirroring) ───────────

#[derive(Debug, Deserialize)]
pub(super) struct RawProdsetVersions {
    #[serde(rename = "mProjectVersion")]
    project_version: Option<u32>,
    #[serde(rename = "mMinCompatibleProjectVersion")]
    min_compatible_project_version: Option<u32>,
}

pub(super) fn decode_prodset_bytes(raw: &[u8]) -> NleResult<(String, bool)> {
    let (utf16_slice, is_utf16) = if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        (&raw[2..], true)
    } else if raw.len() >= 2 && raw[1] == 0x00 && (raw[0] == b'{' || raw[0].is_ascii_whitespace()) {
        (raw, true)
    } else {
        (raw, false)
    };

    if is_utf16 {
        if !utf16_slice.len().is_multiple_of(2) {
            return Err(NleError::InvalidFormat(
                "Does not look like a Premiere Production settings file: UTF-16LE document ends mid-character"
                    .into(),
            ));
        }
        let (pairs, _) = utf16_slice.as_chunks::<2>();
        let units: Vec<u16> = pairs
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        let text = String::from_utf16(&units).map_err(|e| {
            NleError::InvalidFormat(format!(
                "Does not look like a Premiere Production settings file: invalid UTF-16LE ({e})"
            ))
        })?;
        Ok((text, true))
    } else {
        let slice = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
        let text = std::str::from_utf8(slice).map_err(|e| {
            NleError::InvalidFormat(format!(
                "Does not look like a Premiere Production settings file: invalid UTF-8 ({e})"
            ))
        })?;
        Ok((text.to_string(), false))
    }
}

pub(super) fn encode_prodset_bytes(json: &str, target_version: u32) -> (Vec<u8>, bool) {
    if target_version >= FIRST_UTF8_PRODSET_VERSION {
        (json.as_bytes().to_vec(), false)
    } else {
        // Adobe writes BOM-less UTF-16LE for Premiere 2025 and earlier.
        let mut out = Vec::with_capacity(json.len() * 2);
        for unit in json.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        (out, true)
    }
}

pub(super) fn parse_prodset_json(json: &str) -> NleResult<RawProdsetVersions> {
    let parsed: RawProdsetVersions = serde_json::from_str(json).map_err(|e| {
        NleError::InvalidFormat(format!(
            "Does not look like a Premiere Production settings file: {e}"
        ))
    })?;
    if parsed.project_version.is_none() {
        return Err(NleError::InvalidFormat(
            "Does not look like a Premiere Production settings file: missing \"mProjectVersion\" key"
                .into(),
        ));
    }
    Ok(parsed)
}

/// Textually replace one integer JSON key (`"key" : <digits>`) in-place, preserving every other
/// byte verbatim (so embedded XML strings are never re-escaped). Skips escaped `\"` inside JSON
/// strings and insists on exactly one match.
pub(super) fn set_prodset_json_key(json: &str, key: &str, value: u32) -> NleResult<String> {
    let needle = format!("\"{key}\"");
    let bytes = json.as_bytes();
    let mut matches: Vec<(usize, usize)> = Vec::new();
    let mut search_from = 0usize;

    while let Some(rel) = json[search_from..].find(&needle) {
        let start = search_from + rel;
        // Skip escaped quotes inside JSON string values (e.g. \"mProjectVersion\")
        let escaped = start > 0 && bytes[start - 1] == b'\\';
        if !escaped {
            let mut idx = start + needle.len();
            while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            if idx < bytes.len() && bytes[idx] == b':' {
                idx += 1;
                while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                    idx += 1;
                }
                let val_start = idx;
                while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                    idx += 1;
                }
                if idx > val_start {
                    matches.push((val_start, idx));
                }
            }
        }
        search_from = start + 1;
    }

    if matches.len() != 1 {
        return Err(NleError::InvalidFormat(format!(
            "Expected exactly one \"{key}\" key in .prodset, found {}",
            matches.len()
        )));
    }
    let (vs, ve) = matches[0];
    let replacement = value.to_string();
    let mut out = String::with_capacity(json.len() + replacement.len());
    out.push_str(&json[..vs]);
    out.push_str(&replacement);
    out.push_str(&json[ve..]);
    Ok(out)
}

pub(super) fn check_production_target_version(target_version: u32) -> NleResult<()> {
    if target_version >= FIRST_PRODUCTION_PROJECT_VERSION {
        return Ok(());
    }
    let min_name = release_for_project_version(FIRST_PRODUCTION_PROJECT_VERSION)
        .map(|r| r.name)
        .unwrap_or("2020.1");
    Err(NleError::Unsupported(format!(
        "Target {} predates Premiere Pro {min_name} (v{FIRST_PRODUCTION_PROJECT_VERSION}), the first release with Productions (April 2020).",
        format_premiere_version(target_version)
    )))
}

pub(super) fn verify_prodset_bytes(encoded: &[u8], want_version: u32) -> NleResult<()> {
    let (js, _) = decode_prodset_bytes(encoded)
        .map_err(|e| NleError::InvalidFormat(format!("Verification re-decode failed: {e}")))?;
    let parsed = parse_prodset_json(&js)
        .map_err(|e| NleError::InvalidFormat(format!("Verification re-parse failed: {e}")))?;
    let got = parsed.project_version.unwrap_or(0);
    if got != want_version {
        return Err(NleError::InvalidFormat(format!(
            "Verification failed: output mProjectVersion is {got}, expected {want_version}"
        )));
    }
    if let Some(min_compat) = parsed.min_compatible_project_version
        && min_compat > want_version
    {
        return Err(NleError::InvalidFormat(format!(
            "Verification failed: output mMinCompatibleProjectVersion is {min_compat}, above target {want_version}"
        )));
    }
    Ok(())
}

/// Inspect a `.prodset` file and return its detected Premiere Pro version metadata.
pub fn detect_prodset_version_file(path: &Path) -> NleResult<ProdsetVersionInfo> {
    let raw = read_maybe_gzip_bounded(path, MAX_PRODSET_BYTES, ".prodset file")?;
    let (js, was_utf16_le) = decode_prodset_bytes(&raw)?;
    let parsed = parse_prodset_json(&js)?;
    let version = parsed.project_version.unwrap_or(0);
    Ok(ProdsetVersionInfo {
        project_version: version,
        min_compatible_project_version: parsed.min_compatible_project_version,
        release_label: format_premiere_version(version),
        was_utf16_le,
    })
}

/// Return true if `dir` is a Premiere Pro Production folder (contains exactly one top-level `.prodset`).
pub fn is_premiere_production_dir(dir: &Path) -> bool {
    find_top_level_prodset(dir).is_ok()
}

/// Find the single top-level `.prodset` file inside a Premiere Pro Production folder.
pub fn find_top_level_prodset(dir: &Path) -> NleResult<PathBuf> {
    if !dir.is_dir() {
        return Err(NleError::InvalidFormat(format!(
            "'{}' is not a directory",
            dir.display()
        )));
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("prodset"))
        {
            found.push(path);
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(NleError::InvalidFormat(format!(
            "Not a Premiere Pro Production: no .prodset file found in '{}'",
            dir.display()
        ))),
        n => Err(NleError::InvalidFormat(format!(
            "Not a Premiere Pro Production: found {n} .prodset files in '{}', expected exactly one",
            dir.display()
        ))),
    }
}

/// Downgrade a `.prodset` file's raw bytes to `target_version` (or previous release when `None`).
pub fn downgrade_prodset_bytes(
    raw: &[u8],
    target_version: Option<u32>,
) -> NleResult<(Vec<u8>, ProdsetDowngradeReport)> {
    let (js, _was_utf16) = decode_prodset_bytes(raw)?;
    let parsed = parse_prodset_json(&js)?;
    let source_version = parsed.project_version.unwrap_or(0);
    let mut warnings = Vec::new();
    let target = match resolve_target_version(source_version, target_version, &mut warnings) {
        Ok(v) => v,
        Err(ResolveTargetError::NotOlder { target, source }) => {
            return Err(NleError::InvalidFormat(format!(
                "Target version {} is not older than the Production's version {}; choose an older Premiere Pro release.",
                format_premiere_version(target),
                format_premiere_version(source),
            )));
        }
        Err(ResolveTargetError::Other(e)) => return Err(e),
    };
    check_production_target_version(target)?;

    let mut updated_js = set_prodset_json_key(&js, "mProjectVersion", target)?;
    let mut min_compatible_updated = false;
    if let Some(min_compat) = parsed.min_compatible_project_version
        && min_compat > target
    {
        updated_js = set_prodset_json_key(&updated_js, "mMinCompatibleProjectVersion", target)?;
        min_compatible_updated = true;
    }

    let (encoded, encoded_as_utf16_le) = encode_prodset_bytes(&updated_js, target);
    verify_prodset_bytes(&encoded, target)?;

    let report = ProdsetDowngradeReport {
        input_path: String::new(),
        output_path: String::new(),
        source_version,
        source_release: format_premiere_version(source_version),
        target_version: target,
        target_release: format_premiere_version(target),
        min_compatible_updated,
        encoded_as_utf16_le,
        warnings,
    };
    Ok((encoded, report))
}

/// Downgrade a standalone `.prodset` file on disk.
pub fn downgrade_prodset_file(
    src: &Path,
    dst: &Path,
    target_version: Option<u32>,
    overwrite: bool,
) -> NleResult<ProdsetDowngradeReport> {
    if !overwrite && dst.symlink_metadata().is_ok() {
        return Err(NleError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Output file '{}' already exists", dst.display()),
        )));
    }
    let raw = read_maybe_gzip_bounded(src, MAX_PRODSET_BYTES, ".prodset file")?;
    let (encoded, mut report) = downgrade_prodset_bytes(&raw, target_version)?;
    if let Some(parent) = dst.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    write_file_checked(dst, &encoded, overwrite)?;
    report.input_path = src.to_string_lossy().into_owned();
    report.output_path = dst.to_string_lossy().into_owned();
    Ok(report)
}

/// Mirror a Premiere Pro Production folder `src_dir` into a new folder `dst_dir`, downgrading its
/// `.prodset` (renamed to match `dst_dir`'s basename) and every `.prproj` inside while copying
/// already-older `.prproj` files and all other files verbatim.
pub fn downgrade_production_dir(
    src_dir: &Path,
    dst_dir: &Path,
    target_version: Option<u32>,
) -> NleResult<ProductionDowngradeReport> {
    let prodset_path = find_top_level_prodset(src_dir)?;
    let prodset_info = detect_prodset_version_file(&prodset_path)?;
    let source_version = prodset_info.project_version;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(source_version, target_version, &mut warnings) {
        Ok(v) => v,
        Err(ResolveTargetError::NotOlder { target, source }) => {
            return Err(NleError::InvalidFormat(format!(
                "Target version {} is not older than the Production's version {}; choose an older Premiere Pro release.",
                format_premiere_version(target),
                format_premiere_version(source),
            )));
        }
        Err(ResolveTargetError::Other(e)) => return Err(e),
    };
    check_production_target_version(target)?;

    if dst_dir.symlink_metadata().is_ok() {
        return Err(NleError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "Output Production folder '{}' already exists; choose a new folder name.",
                dst_dir.display()
            ),
        )));
    }

    let dst_folder_name = dst_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| NleError::InvalidFormat("Output Production folder has no valid name".into()))?
        .to_string();
    let renamed_prodset_name = format!("{dst_folder_name}.prodset");

    // Refuse creating dst_dir inside src_dir (would cause recursive copy) BEFORE creating any parent dirs.
    let canon_src = fs::canonicalize(src_dir)?;
    if let Some(dst_parent) = dst_dir.parent() {
        let nearest_existing = if dst_parent.as_os_str().is_empty() {
            std::env::current_dir()?
        } else {
            let mut probe = dst_parent;
            while !probe.as_os_str().is_empty() && probe.symlink_metadata().is_err() {
                probe = match probe.parent() {
                    Some(p) => p,
                    None => break,
                };
            }
            if probe.as_os_str().is_empty() {
                std::env::current_dir()?
            } else {
                fs::canonicalize(probe)?
            }
        };
        if nearest_existing.starts_with(&canon_src) {
            return Err(NleError::InvalidFormat(
                "Output Production folder cannot be created inside the source Production folder."
                    .into(),
            ));
        }
        if !dst_parent.as_os_str().is_empty() {
            fs::create_dir_all(dst_parent)?;
            let resolved_parent = fs::canonicalize(dst_parent)?;
            if resolved_parent.starts_with(&canon_src) {
                return Err(NleError::InvalidFormat(
                    "Output Production folder cannot be created inside the source Production folder."
                        .into(),
                ));
            }
        }
    }

    fs::create_dir(dst_dir)?;

    let mut state = ProductionWalkState {
        src_root: src_dir.to_path_buf(),
        dst_root: dst_dir.to_path_buf(),
        top_prodset: prodset_path,
        renamed_prodset_name: renamed_prodset_name.clone(),
        target_version: target,
        projects_downgraded: 0,
        projects_copied_unchanged: 0,
        other_files_copied: 0,
        symlinks_recreated: 0,
        fields_reinserted: BTreeMap::new(),
        warnings,
        failures: Vec::new(),
    };

    walk_production_dir(src_dir, &mut state)?;

    if !state.failures.is_empty() {
        return Err(NleError::InvalidFormat(format!(
            "{} file(s) in the Production failed to convert (partial folder left at '{}'): {}",
            state.failures.len(),
            dst_dir.display(),
            state.failures.join("; ")
        )));
    }

    Ok(ProductionDowngradeReport {
        input_dir: src_dir.to_string_lossy().into_owned(),
        output_dir: dst_dir.to_string_lossy().into_owned(),
        source_version,
        source_release: format_premiere_version(source_version),
        target_version: target,
        target_release: format_premiere_version(target),
        prodset_renamed_to: renamed_prodset_name,
        projects_downgraded: state.projects_downgraded,
        projects_copied_unchanged: state.projects_copied_unchanged,
        other_files_copied: state.other_files_copied,
        symlinks_recreated: state.symlinks_recreated,
        fields_reinserted: state.fields_reinserted,
        warnings: state.warnings,
    })
}

pub(super) struct ProductionWalkState {
    src_root: PathBuf,
    dst_root: PathBuf,
    top_prodset: PathBuf,
    renamed_prodset_name: String,
    target_version: u32,
    projects_downgraded: usize,
    projects_copied_unchanged: usize,
    other_files_copied: usize,
    symlinks_recreated: usize,
    fields_reinserted: BTreeMap<String, usize>,
    warnings: Vec<String>,
    failures: Vec<String>,
}

pub(super) fn walk_production_dir(dir: &Path, state: &mut ProductionWalkState) -> NleResult<()> {
    let mut entries: Vec<fs::DirEntry> = Vec::new();
    match fs::read_dir(dir) {
        Ok(rd) => {
            for item in rd {
                match item {
                    Ok(e) => entries.push(e),
                    Err(err) => {
                        let rel = dir
                            .strip_prefix(&state.src_root)
                            .unwrap_or(dir)
                            .to_string_lossy()
                            .into_owned();
                        state.failures.push(format!("{rel}: {err}"));
                    }
                }
            }
        }
        Err(err) => {
            let rel = dir
                .strip_prefix(&state.src_root)
                .unwrap_or(dir)
                .to_string_lossy()
                .into_owned();
            state.failures.push(format!("{rel}: {err}"));
            return Ok(());
        }
    }
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let src_path = entry.path();
        let rel = src_path
            .strip_prefix(&state.src_root)
            .unwrap_or(&src_path)
            .to_path_buf();
        let rel_display = rel.to_string_lossy().into_owned();

        let mut dst_path = state.dst_root.join(&rel);
        if src_path == state.top_prodset {
            dst_path = state.dst_root.join(&state.renamed_prodset_name);
        }

        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) => {
                state.failures.push(format!("{rel_display}: {err}"));
                continue;
            }
        };

        if file_type.is_symlink() {
            if !nle_core::local_media_probe_allowed(&src_path) {
                state.warnings.push(format!(
                    "Skipped symlink '{rel_display}' (target is outside allowed root directories)"
                ));
                continue;
            }
            let canon_src_root =
                fs::canonicalize(&state.src_root).unwrap_or_else(|_| state.src_root.clone());
            let Ok(canon_target) = fs::canonicalize(&src_path) else {
                state.warnings.push(format!(
                    "Skipped broken or unreadable symlink '{rel_display}'"
                ));
                continue;
            };
            if !canon_target.starts_with(&canon_src_root) {
                state.warnings.push(format!(
                    "Skipped symlink '{rel_display}' (resolves outside source Production directory)"
                ));
                continue;
            }
            match fs::read_link(&src_path) {
                Ok(link_target) => {
                    let is_dir = fs::metadata(&src_path).map(|m| m.is_dir()).unwrap_or(false);
                    if let Err(err) = recreate_symlink(&link_target, &dst_path, is_dir) {
                        state.failures.push(format!("{rel_display}: {err}"));
                    } else {
                        state.symlinks_recreated += 1;
                    }
                }
                Err(err) => state.failures.push(format!("{rel_display}: {err}")),
            }
            continue;
        }

        if file_type.is_dir() {
            if let Err(err) = fs::create_dir(&dst_path) {
                state.failures.push(format!("{rel_display}: {err}"));
                continue;
            }
            walk_production_dir(&src_path, state)?;
            continue;
        }

        if !file_type.is_file() {
            state.warnings.push(format!(
                "Skipped '{rel_display}' (not a regular file)"
            ));
            continue;
        }

        let ext = src_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "prodset" => {
                let copy_unchanged = src_path != state.top_prodset
                    && detect_prodset_version_file(&src_path)
                        .is_ok_and(|info| info.project_version <= state.target_version);
                if copy_unchanged {
                    if let Err(err) = copy_file_exclusive(&src_path, &dst_path) {
                        state.failures.push(format!("{rel_display}: {err}"));
                    } else {
                        state.other_files_copied += 1;
                    }
                } else {
                    match downgrade_prodset_file(
                        &src_path,
                        &dst_path,
                        Some(state.target_version),
                        false,
                    ) {
                        Ok(rep) => {
                            state.warnings.extend(rep.warnings);
                        }
                        Err(err) => state.failures.push(format!("{rel_display}: {err}")),
                    }
                }
            }
            "prproj" => {
                match read_maybe_gzip_bounded(&src_path, MAX_PRPROJ_XML_BYTES, ".prproj file")
                    .and_then(|bytes| {
                        String::from_utf8(bytes).map_err(|e| {
                            NleError::InvalidFormat(format!(".prproj is not valid UTF-8 XML: {e}"))
                        })
                    })
                    .and_then(|xml| detect_prproj_version_from_xml(&xml).map(|v| (v, xml)))
                {
                    Ok((src_ver, _)) if src_ver <= state.target_version => {
                        if let Err(err) = copy_file_exclusive(&src_path, &dst_path) {
                            state.failures.push(format!("{rel_display}: {err}"));
                        } else {
                            state.projects_copied_unchanged += 1;
                        }
                    }
                    Ok((_, xml)) => {
                        match write_downgraded_prproj_xml(
                            &src_path,
                            &dst_path,
                            &xml,
                            Some(state.target_version),
                            false,
                        ) {
                            Ok(rep) => {
                                state.projects_downgraded += 1;
                                for (k, v) in rep.fields_reinserted {
                                    *state.fields_reinserted.entry(k).or_insert(0) += v;
                                }
                                state.warnings.extend(rep.warnings);
                            }
                            Err(err) => state.failures.push(format!("{rel_display}: {err}")),
                        }
                    }
                    Err(err) => state.failures.push(format!("{rel_display}: {err}")),
                }
            }
            _ => {
                if let Err(err) = copy_file_exclusive(&src_path, &dst_path) {
                    state.failures.push(format!("{rel_display}: {err}"));
                } else {
                    state.other_files_copied += 1;
                }
            }
        }
    }

    Ok(())
}

pub(super) fn copy_file_exclusive(src: &Path, dst: &Path) -> io::Result<()> {
    let mut reader = File::open(src)?;
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)?;
    if let Err(err) = io::copy(&mut reader, &mut writer) {
        drop(writer);
        let _ = fs::remove_file(dst);
        return Err(err);
    }
    Ok(())
}

pub(super) fn recreate_symlink(target: &Path, dst: &Path, is_dir: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        let _ = is_dir;
        std::os::unix::fs::symlink(target, dst)
    }
    #[cfg(windows)]
    {
        if is_dir {
            std::os::windows::fs::symlink_dir(target, dst)
        } else {
            std::os::windows::fs::symlink_file(target, dst)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, dst, is_dir);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Symlink recreation is not supported on this platform",
        ))
    }
}
