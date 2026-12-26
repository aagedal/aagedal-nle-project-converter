//! Direct, formatting-preserving Adobe Premiere Pro `.prproj` and Production (`.prodset`)
//! downgrader.
//!
//! Adobe Premiere Pro project files (`.prproj`) are gzip-compressed XML documents whose root
//! `<Project ObjectID="1" ... Version="N">` attribute gates which release of Premiere can open
//! them. Starting with Premiere Pro 2026 (`Version="45"`), Adobe switched to a sparser XML
//! serialization that omits `<LowerBound>` and `<UpperBound>` on `<VideoComponentParam>` elements.
//! Earlier releases (`Version <= 43`, Premiere Pro 2025 and older) require both tags to be present
//! and otherwise reject the project as damaged.
//!
//! This module implements:
//! - Full Premiere Pro release/schema mapping (CS4 `v22` through Premiere Pro 2027 `v46`).
//! - Formatting-preserving sparse-to-dense reconstruction of `<VideoComponentParam>` bounds
//!   (using Premiere's `false`/`true` repopulation sentinels plus the `2^64-1` Lumetri Color
//!   selector override) with strict byte-level render-fidelity and fixpoint self-verification.
//! - Direct `.prodset` and Premiere Production folder downgrading (including UTF-8 ↔ UTF-16LE
//!   encoding conversion across the Premiere Pro 2026 boundary and `mMinCompatibleProjectVersion`
//!   lowering).
//!
//! Format research and ablation-verified sparse-field reconstruction rules are informed by the
//! MIT-licensed `lucuma13/prem-down` project (see `THIRD_PARTY_NOTICES.md`).


mod preview;
mod production;
#[cfg(test)]
mod tests;
mod xml_helpers;

pub use preview::{
    DowngradeCompatibilityItem, DowngradeImpact, PremiereDowngradePreview,
    preview_prodset_downgrade_file, preview_production_downgrade_dir,
    preview_project_premiere_compatibility, preview_prproj_downgrade_file,
    preview_prproj_downgrade_xml,
};
pub use production::{
    detect_prodset_version_file, downgrade_prodset_bytes, downgrade_prodset_file,
    downgrade_production_dir, find_top_level_prodset, is_premiere_production_dir,
};
pub use xml_helpers::{
    detect_prproj_version_file, detect_prproj_version_from_xml, downgrade_prproj_file,
    downgrade_prproj_xml,
};
pub(crate) use xml_helpers::retarget_generated_prproj_xml;

use nle_core::NleResult;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};


/// Default `<Project Version="N">` emitted by [`crate::writer::PremiereWriter`] (Premiere Pro 2026).
pub const DEFAULT_WRITER_PROJECT_VERSION: u32 = 45;

/// Highest Premiere Pro `<Project Version="N">` that uses dense `<VideoComponentParam>` serialization.
///
/// Releases above this (`45` / Premiere Pro 2026 and newer) write sparse XML omitting
/// `<LowerBound>` and `<UpperBound>`, whereas releases at or below this (`43` / Premiere Pro 2025
/// and older) require those fields to be present.
pub const LAST_DENSE_SERIALIZATION_VERSION: u32 = 43;

/// First Premiere Pro `<Project Version="N">` that supports Productions (Premiere Pro 2020.1 / 14.1).
pub const FIRST_PRODUCTION_PROJECT_VERSION: u32 = 38;

/// First Premiere Pro `<Project Version="N">` that encodes `.prodset` JSON as UTF-8 instead of UTF-16LE.
pub const FIRST_UTF8_PRODSET_VERSION: u32 = 45;

const MAX_PRPROJ_XML_BYTES: usize = 512 * 1024 * 1024;
const MAX_PRODSET_BYTES: usize = 64 * 1024 * 1024;

/// Lumetri Color selector `VideoComponentParam` ClassID whose `UpperBound` must be `u64::MAX`
/// (`2^64 - 1`) rather than the `true` sentinel so Premiere 2025 does not collapse it to `1`.
const LUMETRI_COLOR_SELECTOR_CLASS_ID: &str = "0fde4e9f-f895-4ba3-b0fe-9a6feafda583";

/// Known Adobe Premiere Pro release entry mapping public release names to internal XML `<Project>` versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PremiereRelease {
    pub project_version: u32,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
}

/// All known Adobe Premiere Pro releases, ordered oldest-first.
pub const PREMIERE_RELEASES: &[PremiereRelease] = &[
    PremiereRelease {
        project_version: 22,
        name: "CS4",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 23,
        name: "CS5",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 24,
        name: "CS5.5",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 25,
        name: "CS6",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 26,
        name: "CC",
        aliases: &["CC2013", "2013"],
    },
    PremiereRelease {
        project_version: 27,
        name: "2014",
        aliases: &["CC2014", "CC 2014"],
    },
    PremiereRelease {
        project_version: 28,
        name: "2014.1",
        aliases: &["CC2014.1", "CC 2014.1"],
    },
    PremiereRelease {
        project_version: 29,
        name: "2015",
        aliases: &["CC2015", "CC 2015"],
    },
    PremiereRelease {
        project_version: 30,
        name: "2015.1",
        aliases: &["CC2015.1", "CC 2015.1", "2015.3"],
    },
    PremiereRelease {
        project_version: 32,
        name: "2017",
        aliases: &["CC2017", "CC 2017"],
    },
    PremiereRelease {
        project_version: 33,
        name: "2018",
        aliases: &["CC2018", "CC 2018"],
    },
    PremiereRelease {
        project_version: 34,
        name: "2018.1",
        aliases: &["CC2018.1", "CC 2018.1"],
    },
    PremiereRelease {
        project_version: 35,
        name: "2019",
        aliases: &["CC2019", "CC 2019"],
    },
    PremiereRelease {
        project_version: 36,
        name: "2019.1",
        aliases: &["CC2019.1", "CC 2019.1"],
    },
    PremiereRelease {
        project_version: 37,
        name: "2020",
        aliases: &["CC2020", "CC 2020"],
    },
    PremiereRelease {
        project_version: 38,
        name: "2020.1",
        aliases: &["CC2020.1", "CC 2020.1"],
    },
    PremiereRelease {
        project_version: 39,
        name: "2021",
        aliases: &["CC2021", "CC 2021"],
    },
    PremiereRelease {
        project_version: 40,
        name: "2022",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 41,
        name: "2023",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 42,
        name: "2024",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 43,
        name: "2025",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 45,
        name: "2026",
        aliases: &[],
    },
    PremiereRelease {
        project_version: 46,
        name: "2027",
        aliases: &[],
    },
];

/// Return all known Premiere Pro releases ordered oldest-first.
pub fn premiere_releases() -> &'static [PremiereRelease] {
    PREMIERE_RELEASES
}

/// Return the highest XML `<Project Version="N">` known to this build.
pub fn newest_known_project_version() -> u32 {
    PREMIERE_RELEASES
        .last()
        .map(|r| r.project_version)
        .unwrap_or(DEFAULT_WRITER_PROJECT_VERSION)
}

/// Look up the Premiere Pro release corresponding to an internal `<Project Version="N">`.
pub fn release_for_project_version(version: u32) -> Option<&'static PremiereRelease> {
    PREMIERE_RELEASES
        .iter()
        .find(|r| r.project_version == version)
}

/// Return the known release immediately below `version` (highest known version strictly `< version`).
pub fn previous_premiere_release(version: u32) -> Option<&'static PremiereRelease> {
    PREMIERE_RELEASES
        .iter()
        .rev()
        .find(|r| r.project_version < version)
}

/// Format a human-readable Premiere Pro release label, e.g. `"Premiere Pro 2026 (v45)"`.
pub fn format_premiere_version(version: u32) -> String {
    if let Some(rel) = release_for_project_version(version) {
        format!("Premiere Pro {} (v{version})", rel.name)
    } else if version > newest_known_project_version() {
        format!("Premiere Pro v{version} (newer than known)")
    } else {
        format!("Premiere Pro v{version}")
    }
}

/// Comma-separated list of known release names ordered newest-first.
pub fn known_release_names() -> String {
    PREMIERE_RELEASES
        .iter()
        .rev()
        .map(|r| r.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Resolve a user-supplied Premiere Pro release name (e.g. `"2025"`, `"CC2019"`, `"CS6"`,
/// `"Premiere Pro 2024"`) or raw internal schema version (e.g. `"43"`, `"v43"`) to its XML
/// `<Project Version="N">` integer.
pub fn resolve_premiere_release(spec: &str) -> Result<u32, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "Empty Premiere Pro version. Known releases: {}",
            known_release_names()
        ));
    }

    let lower = trimmed.to_ascii_lowercase();
    let stripped = lower
        .strip_prefix("adobe premiere pro ")
        .or_else(|| lower.strip_prefix("premiere pro "))
        .or_else(|| lower.strip_prefix("premiere "))
        .or_else(|| lower.strip_prefix("ppro "))
        .unwrap_or(&lower)
        .trim();

    for rel in PREMIERE_RELEASES {
        if rel.name.eq_ignore_ascii_case(stripped) {
            return Ok(rel.project_version);
        }
        for alias in rel.aliases {
            if alias.eq_ignore_ascii_case(stripped) {
                return Ok(rel.project_version);
            }
        }
    }

    // Also accept explicit internal schema versions such as "v43" or "43" (1..=99).
    let numeric_candidate = stripped.strip_prefix('v').unwrap_or(stripped);
    if !numeric_candidate.is_empty()
        && numeric_candidate.bytes().all(|b| b.is_ascii_digit())
        && let Ok(v) = numeric_candidate.parse::<u32>()
        && (1..=99).contains(&v)
    {
        return Ok(v);
    }

    Err(format!(
        "Unknown Premiere Pro release '{trimmed}'. Known releases: {} (or internal schema version like 'v43').",
        known_release_names()
    ))
}

/// Report whether converting from `source_version` to `target_version` crosses the Premiere Pro
/// 2026 sparse-serialization boundary and therefore requires re-inserting omitted fields.
pub fn needs_field_reinsertion(source_version: u32, target_version: u32) -> bool {
    source_version > LAST_DENSE_SERIALIZATION_VERSION
        && target_version <= LAST_DENSE_SERIALIZATION_VERSION
}

/// Output of an in-memory `.prproj` XML downgrade.
#[derive(Debug, Clone)]
pub struct DowngradedPrprojXml {
    pub xml: String,
    pub source_version: u32,
    pub target_version: u32,
    pub fields_reinserted: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
}

/// Summary report produced by downgrading a single `.prproj` file on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrprojDowngradeReport {
    pub input_path: String,
    pub output_path: String,
    pub source_version: u32,
    pub source_release: String,
    pub target_version: u32,
    pub target_release: String,
    pub sparse_reconstruction_applied: bool,
    pub fields_reinserted: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
}

/// Parsed version metadata from a Premiere Pro Production `.prodset` file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProdsetVersionInfo {
    pub project_version: u32,
    pub min_compatible_project_version: Option<u32>,
    pub release_label: String,
    pub was_utf16_le: bool,
}

/// Summary report produced by downgrading a single `.prodset` file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProdsetDowngradeReport {
    pub input_path: String,
    pub output_path: String,
    pub source_version: u32,
    pub source_release: String,
    pub target_version: u32,
    pub target_release: String,
    pub min_compatible_updated: bool,
    pub encoded_as_utf16_le: bool,
    pub warnings: Vec<String>,
}

/// Summary report produced by downgrading an entire Premiere Pro Production folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductionDowngradeReport {
    pub input_dir: String,
    pub output_dir: String,
    pub source_version: u32,
    pub source_release: String,
    pub target_version: u32,
    pub target_release: String,
    pub prodset_renamed_to: String,
    pub projects_downgraded: usize,
    pub projects_copied_unchanged: usize,
    pub other_files_copied: usize,
    pub symlinks_recreated: usize,
    pub fields_reinserted: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
}

/// Result of inspecting a `.prproj`, `.prodset`, or Premiere Production directory version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PremiereVersionInfo {
    pub path: String,
    pub kind: String,
    pub project_version: u32,
    pub release_name: Option<String>,
    pub release_label: String,
    pub suggested_downgrade_version: Option<u32>,
    pub suggested_downgrade_label: Option<String>,
    pub min_compatible_project_version: Option<u32>,
}

/// Inspect a `.prproj`, `.prodset`, or Premiere Production folder for its schema version and
/// suggested downgrade target.
pub fn inspect_premiere_version(path: &Path) -> NleResult<PremiereVersionInfo> {
    if path.is_dir() {
        let prodset = find_top_level_prodset(path)?;
        let info = detect_prodset_version_file(&prodset)?;
        let prev = previous_premiere_release(info.project_version)
            .filter(|r| r.project_version >= FIRST_PRODUCTION_PROJECT_VERSION);
        return Ok(PremiereVersionInfo {
            path: path.to_string_lossy().into_owned(),
            kind: "production".into(),
            project_version: info.project_version,
            release_name: release_for_project_version(info.project_version)
                .map(|r| r.name.to_string()),
            release_label: info.release_label,
            suggested_downgrade_version: prev.map(|r| r.project_version),
            suggested_downgrade_label: prev.map(|r| format_premiere_version(r.project_version)),
            min_compatible_project_version: info.min_compatible_project_version,
        });
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "prodset" {
        let info = detect_prodset_version_file(path)?;
        let prev = previous_premiere_release(info.project_version)
            .filter(|r| r.project_version >= FIRST_PRODUCTION_PROJECT_VERSION);
        return Ok(PremiereVersionInfo {
            path: path.to_string_lossy().into_owned(),
            kind: "prodset".into(),
            project_version: info.project_version,
            release_name: release_for_project_version(info.project_version)
                .map(|r| r.name.to_string()),
            release_label: info.release_label,
            suggested_downgrade_version: prev.map(|r| r.project_version),
            suggested_downgrade_label: prev.map(|r| format_premiere_version(r.project_version)),
            min_compatible_project_version: info.min_compatible_project_version,
        });
    }

    let version = detect_prproj_version_file(path)?;
    let prev = previous_premiere_release(version);
    Ok(PremiereVersionInfo {
        path: path.to_string_lossy().into_owned(),
        kind: "prproj".into(),
        project_version: version,
        release_name: release_for_project_version(version).map(|r| r.name.to_string()),
        release_label: format_premiere_version(version),
        suggested_downgrade_version: prev.map(|r| r.project_version),
        suggested_downgrade_label: prev.map(|r| format_premiere_version(r.project_version)),
        min_compatible_project_version: None,
    })
}

// ── Non-clobbering sibling output path helpers ─────────────────────────

const MAX_FILENAME_UNITS: usize = 255;

fn filename_units(name: &str) -> usize {
    #[cfg(windows)]
    {
        name.encode_utf16().count()
    }
    #[cfg(not(windows))]
    {
        name.len()
    }
}

fn fit_base_name(mut base: String, tail: &str) -> String {
    while !base.is_empty() && filename_units(&base) + filename_units(tail) > MAX_FILENAME_UNITS {
        base.pop();
    }
    base
}

fn unique_sibling_path(
    dir: &Path,
    base: &str,
    suffix: &str,
    ext: &str,
    reserve_ext: &str,
) -> PathBuf {
    let candidate = |counter: &str| {
        let tail = format!("{suffix}{counter}{ext}");
        let reserve = format!("{tail}{reserve_ext}");
        let fitted = fit_base_name(base.to_string(), &reserve);
        dir.join(format!("{fitted}{tail}"))
    };
    let first = candidate("");
    if first.symlink_metadata().is_err() {
        return first;
    }
    for n in 1u32.. {
        let next = candidate(&format!("-{n}"));
        if next.symlink_metadata().is_err() {
            return next;
        }
    }
    first
}

fn version_suffix(target_version: Option<u32>) -> String {
    match target_version.and_then(release_for_project_version) {
        Some(rel) => format!("_Premiere_{}", rel.name),
        None => match target_version {
            Some(v) => format!("_v{v}"),
            None => "_downgraded".to_string(),
        },
    }
}

/// Suggest a non-colliding sibling output path for a downgraded `.prproj` file.
pub fn default_downgraded_prproj_path(src: &Path, target_version: Option<u32>) -> PathBuf {
    let dir = src.parent().unwrap_or_else(|| Path::new("."));
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Project");
    let suffix = version_suffix(target_version);
    unique_sibling_path(dir, stem, &suffix, ".prproj", "")
}

/// Suggest a non-colliding sibling output path for a downgraded `.prodset` file.
pub fn default_downgraded_prodset_path(src: &Path, target_version: Option<u32>) -> PathBuf {
    let dir = src.parent().unwrap_or_else(|| Path::new("."));
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Production");
    let suffix = version_suffix(target_version);
    unique_sibling_path(dir, stem, &suffix, ".prodset", "")
}

/// Suggest a non-colliding sibling output directory for a downgraded Premiere Pro Production.
pub fn default_downgraded_production_dir(src_dir: &Path, target_version: Option<u32>) -> PathBuf {
    let parent = src_dir.parent().unwrap_or_else(|| Path::new("."));
    let name = src_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Production");
    let suffix = version_suffix(target_version);
    unique_sibling_path(parent, name, &suffix, "", ".prodset")
}
