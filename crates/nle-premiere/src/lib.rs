pub mod downgrade;
pub mod fixture;
pub mod lumetri;
pub mod masks;
pub mod reader;
pub mod text;
pub mod writer;

pub use downgrade::{
    DEFAULT_WRITER_PROJECT_VERSION, DowngradeCompatibilityItem, DowngradeImpact,
    DowngradedPrprojXml, FIRST_PRODUCTION_PROJECT_VERSION, FIRST_UTF8_PRODSET_VERSION,
    LAST_DENSE_SERIALIZATION_VERSION, PREMIERE_RELEASES, PremiereDowngradePreview,
    PremiereRelease, PremiereVersionInfo, ProdsetDowngradeReport, ProdsetVersionInfo,
    ProductionDowngradeReport, PrprojDowngradeReport, default_downgraded_prodset_path,
    default_downgraded_production_dir, default_downgraded_prproj_path,
    detect_prodset_version_file, detect_prproj_version_file, detect_prproj_version_from_xml,
    downgrade_prodset_bytes, downgrade_prodset_file, downgrade_production_dir,
    downgrade_prproj_file, downgrade_prproj_xml, find_top_level_prodset, format_premiere_version,
    inspect_premiere_version, is_premiere_production_dir, known_release_names,
    needs_field_reinsertion, newest_known_project_version, premiere_releases,
    preview_prodset_downgrade_file, preview_production_downgrade_dir,
    preview_project_premiere_compatibility, preview_prproj_downgrade_file,
    preview_prproj_downgrade_xml, previous_premiere_release, release_for_project_version,
    resolve_premiere_release,
};
pub use fixture::{sample_prproj_xml, write_sample_prproj};
pub use reader::{PremiereReader, parse_prproj_xml, read_prproj_file};
pub use writer::{PremiereWriter, build_prproj_xml, write_prproj_file};

/// Unescape Premiere Pro `<Node><Properties>` XML tag escapes like `_95_` (`_`) and `_45_` (`-`).
///
/// Premiere encodes characters outside `[A-Za-z0-9.]` inside `<Properties>` element tag names
/// as `_{decimal_ascii}_` (e.g. `Custom_Integer_Property` → `Custom_95_Integer_95_Property`).
pub(crate) fn unescape_premiere_prop_tag(tag: &str) -> String {
    let bytes = tag.as_bytes();
    let mut out = String::with_capacity(tag.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'_' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() && j - (i + 1) < 3 {
                j += 1;
            }
            if j > i + 1
                && j < bytes.len()
                && bytes[j] == b'_'
                && let Ok(code) = tag[i + 1..j].parse::<u8>()
                && (32..=126).contains(&code)
            {
                out.push(code as char);
                i = j + 1;
                continue;
            }
        }
        let ch = tag[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Escape a custom metadata property key for Premiere Pro `<Node><Properties>` XML tags.
///
/// Matches Premiere Pro 2026 (`MetadataSample.prproj`): keeps `[A-Za-z0-9.]` as-is
/// (e.g. `External.Item.Id`) and escapes `_` → `_95_`, `-` → `_45_`, space → `_32_`, etc.
pub(crate) fn escape_premiere_prop_tag(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            out.push(ch);
        } else if ch.is_ascii() {
            out.push_str(&format!("_{}_", ch as u8));
        } else {
            out.push(ch);
        }
    }
    out
}

/// Strip Adobe's `$$$/.../path=Display Label` localization wrapper when present.
pub(crate) fn unwrap_adobe_localized_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("$$$/")
        && let Some((_, label)) = trimmed.split_once('=')
        && !label.trim().is_empty()
    {
        return label.trim().to_string();
    }
    trimmed.to_string()
}

/// Parse a Premiere label string like `"BE.Prefs.LabelColors.7"` into its `0..=15` preset index.
pub(crate) fn parse_premiere_label_preset(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    let suffix = trimmed.strip_prefix("BE.Prefs.LabelColors.")?;
    let idx: u8 = suffix.parse().ok()?;
    (idx <= 15).then_some(idx)
}


#[cfg(test)]
mod tests;
