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

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use nle_core::{ClipSourceKind, MaskGeometry, NleError, NleResult, Project};
use roxmltree::{Document, Node, ParsingOptions};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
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

// ── Root `<Project ObjectID="1" ... Version="N">` scanning ─────────────

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Locate the byte range of the decimal digits inside an attribute `attr="(\d+)"`
/// (with a word boundary before `attr`) inside a single opening XML tag slice.
fn find_numeric_attr_value_span(tag: &str, attr_name: &str) -> Option<(usize, usize)> {
    let bytes = tag.as_bytes();
    let needle = format!("{attr_name}=\"");
    let mut search_from = 0usize;
    while let Some(rel) = tag[search_from..].find(&needle) {
        let start = search_from + rel;
        let boundary_ok = start == 0 || !is_word_byte(bytes[start - 1]);
        let val_start = start + needle.len();
        if boundary_ok {
            let mut val_end = val_start;
            while val_end < bytes.len() && bytes[val_end].is_ascii_digit() {
                val_end += 1;
            }
            if val_end > val_start && val_end < bytes.len() && bytes[val_end] == b'"' {
                return Some((val_start, val_end));
            }
        }
        search_from = start + 1;
    }
    None
}

/// Extract the value of a string attribute `attr="([^"]+)"` (with word boundary) from an opening tag.
fn find_attr_value<'a>(tag: &'a str, attr_name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let needle = format!("{attr_name}=\"");
    let mut search_from = 0usize;
    while let Some(rel) = tag[search_from..].find(&needle) {
        let start = search_from + rel;
        let boundary_ok = start == 0 || !is_word_byte(bytes[start - 1]);
        let val_start = start + needle.len();
        if boundary_ok
            && let Some(end_rel) = tag[val_start..].find('"')
            && end_rel > 0
        {
            return Some(&tag[val_start..val_start + end_rel]);
        }
        search_from = start + 1;
    }
    None
}

/// Scan forward from `lt` (which must point to `<`) to find the matching closing `>`,
/// ignoring any `>` characters inside `"..."` or `'...'` quoted attribute values.
fn find_tag_end(xml: &str, lt: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut i = lt;
    let mut quote: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Find the next occurrence of `needle` at or after `from` in `xml`, skipping over XML comments
/// (`<!-- ... -->`) and CDATA sections (`<![CDATA[ ... ]]>`).
fn find_outside_comment_or_cdata(xml: &str, from: usize, needle: &str) -> Option<usize> {
    let mut pos = from;
    let bytes = xml.as_bytes();
    while pos < bytes.len() {
        let rel_lt = xml[pos..].find('<')?;
        let lt = pos + rel_lt;
        let rest = &xml[lt..];
        if let Some(after_comment) = rest.strip_prefix("<!--") {
            let end = after_comment.find("-->")?;
            pos = lt + 4 + end + 3;
            continue;
        }
        if let Some(after_cdata) = rest.strip_prefix("<![CDATA[") {
            let end = after_cdata.find("]]>")?;
            pos = lt + 9 + end + 3;
            continue;
        }
        if rest.starts_with(needle) {
            return Some(lt);
        }
        pos = lt + 1;
    }
    None
}

/// Find every `<Project ObjectID="1" ... Version="(\d+)"...>` match in `xml`, returning the
/// byte spans `(val_start, val_end)` of the decimal version digits in the document.
fn find_project_version_spans(xml: &str) -> Vec<(usize, usize)> {
    const PREFIX: &str = "<Project";
    let bytes = xml.as_bytes();
    let mut spans = Vec::new();
    let mut search_from = 0usize;
    while let Some(tag_start) = find_outside_comment_or_cdata(xml, search_from, PREFIX) {
        let after_prefix = tag_start + PREFIX.len();
        if after_prefix < bytes.len()
            && bytes[after_prefix].is_ascii_whitespace()
            && let Some(gt) = find_tag_end(xml, tag_start)
        {
            let tag_end = gt + 1;
            let open_tag = &xml[tag_start..tag_end];
            if find_attr_value(open_tag, "ObjectID") == Some("1")
                && let Some((vs, ve)) = find_numeric_attr_value_span(open_tag, "Version")
            {
                spans.push((tag_start + vs, tag_start + ve));
            }
            search_from = tag_end;
            continue;
        }
        search_from = tag_start + 1;
    }
    spans
}

/// Detect the internal `<Project ObjectID="1" ... Version="N">` number from decompressed `.prproj` XML.
pub fn detect_prproj_version_from_xml(xml: &str) -> NleResult<u32> {
    if !xml.contains("<PremiereData") {
        return Err(NleError::InvalidFormat(
            "File does not appear to be an Adobe Premiere Pro project (missing <PremiereData>)"
                .into(),
        ));
    }
    let spans = find_project_version_spans(xml);
    if spans.is_empty() {
        return Err(NleError::InvalidFormat(
            "Could not find <Project ObjectID=\"1\" ... Version=\"...\"> tag".into(),
        ));
    }
    if spans.len() != 1 {
        return Err(NleError::InvalidFormat(format!(
            "Expected exactly one <Project ObjectID=\"1\"> tag with Version attribute, found {}",
            spans.len()
        )));
    }
    let (s, e) = spans[0];
    xml[s..e].parse::<u32>().map_err(|_| {
        NleError::InvalidFormat(format!("Invalid <Project> version '{}'", &xml[s..e]))
    })
}

fn set_project_version(xml: &str, version: u32) -> NleResult<String> {
    let spans = find_project_version_spans(xml);
    if spans.len() != 1 {
        return Err(NleError::InvalidFormat(format!(
            "Expected exactly one <Project ObjectID=\"1\"> tag with Version attribute, found {}",
            spans.len()
        )));
    }
    let (s, e) = spans[0];
    let replacement = version.to_string();
    let mut out = String::with_capacity(xml.len() + replacement.len());
    out.push_str(&xml[..s]);
    out.push_str(&replacement);
    out.push_str(&xml[e..]);
    Ok(out)
}

// ── Formatting-preserving mini-DOM for sparse-to-dense reconstruction ──

#[derive(Debug, Clone)]
enum MiniNode {
    Text(String),
    Element(MiniElement),
}

#[derive(Debug, Clone)]
struct MiniElement {
    tag: String,
    open_tag: String,
    self_closing: bool,
    content: Vec<MiniNode>,
    close_tag: String,
}

impl MiniElement {
    fn render(&self, out: &mut String) {
        out.push_str(&self.open_tag);
        if self.self_closing {
            return;
        }
        for child in &self.content {
            match child {
                MiniNode::Text(s) => out.push_str(s),
                MiniNode::Element(el) => el.render(out),
            }
        }
        out.push_str(&self.close_tag);
    }

    fn leaf(tag: &str, value: &str) -> Self {
        Self {
            tag: tag.to_string(),
            open_tag: format!("<{tag}>"),
            self_closing: false,
            content: vec![MiniNode::Text(value.to_string())],
            close_tag: format!("</{tag}>"),
        }
    }
}

fn extract_open_tag_name(tok: &str) -> Option<&str> {
    let inner = tok.strip_prefix('<')?;
    let end = inner
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(inner.len());
    if end == 0 { None } else { Some(&inner[..end]) }
}

fn parse_mini_xml(s: &str) -> NleResult<Vec<MiniNode>> {
    let mut roots: Vec<MiniNode> = Vec::new();
    let mut stack: Vec<MiniElement> = Vec::new();

    let push_node = |stack: &mut Vec<MiniElement>, roots: &mut Vec<MiniNode>, node: MiniNode| {
        if let Some(top) = stack.last_mut() {
            top.content.push(node);
        } else {
            roots.push(node);
        }
    };

    let bytes = s.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(rel_lt) = s[pos..].find('<') else {
            push_node(&mut stack, &mut roots, MiniNode::Text(s[pos..].to_string()));
            break;
        };
        let lt = pos + rel_lt;
        if lt > pos {
            push_node(&mut stack, &mut roots, MiniNode::Text(s[pos..lt].to_string()));
        }

        // Preserve XML comments and CDATA sections verbatim (including any '>' inside them)
        if s[lt..].starts_with("<!--") {
            let Some(rel_end) = s[lt + 4..].find("-->") else {
                return Err(NleError::Xml("Unterminated XML comment".into()));
            };
            let end = lt + 4 + rel_end + 3;
            push_node(&mut stack, &mut roots, MiniNode::Text(s[lt..end].to_string()));
            pos = end;
            continue;
        }
        if s[lt..].starts_with("<![CDATA[") {
            let Some(rel_end) = s[lt + 9..].find("]]>") else {
                return Err(NleError::Xml("Unterminated CDATA section".into()));
            };
            let end = lt + 9 + rel_end + 3;
            push_node(&mut stack, &mut roots, MiniNode::Text(s[lt..end].to_string()));
            pos = end;
            continue;
        }

        let Some(gt) = find_tag_end(s, lt) else {
            return Err(NleError::Xml("Unterminated XML tag".into()));
        };
        let end = gt + 1;
        let tok = &s[lt..end];
        pos = end;

        if tok.starts_with("<?") || tok.starts_with("<!") {
            push_node(&mut stack, &mut roots, MiniNode::Text(tok.to_string()));
        } else if let Some(rest) = tok.strip_prefix("</") {
            let close_name = rest.strip_suffix('>').unwrap_or(rest).trim();
            let Some(mut top) = stack.pop() else {
                return Err(NleError::Xml(format!("Unbalanced XML near '{tok}'")));
            };
            if close_name != top.tag {
                return Err(NleError::Xml(format!(
                    "Mismatched XML: '{tok}' closes <{}>",
                    top.tag
                )));
            }
            top.close_tag = tok.to_string();
            push_node(&mut stack, &mut roots, MiniNode::Element(top));
        } else {
            let Some(tag_name) = extract_open_tag_name(tok) else {
                push_node(&mut stack, &mut roots, MiniNode::Text(tok.to_string()));
                continue;
            };
            let self_closing = tok.ends_with("/>");
            let el = MiniElement {
                tag: tag_name.to_string(),
                open_tag: tok.to_string(),
                self_closing,
                content: Vec::new(),
                close_tag: String::new(),
            };
            if self_closing {
                push_node(&mut stack, &mut roots, MiniNode::Element(el));
            } else {
                stack.push(el);
            }
        }
    }

    if let Some(unclosed) = stack.last() {
        return Err(NleError::Xml(format!(
            "Unbalanced XML: <{}> never closed",
            unclosed.tag
        )));
    }

    Ok(roots)
}

fn required_fields_for_tag(tag: &str) -> Option<&'static [&'static str]> {
    match tag {
        "VideoComponentParam" => Some(&["LowerBound", "UpperBound"]),
        _ => None,
    }
}

fn default_value_for_field(tag: &str, class_id: &str, field: &str) -> Option<&'static str> {
    if class_id.eq_ignore_ascii_case(LUMETRI_COLOR_SELECTOR_CLASS_ID) && field == "UpperBound" {
        return Some("18446744073709551615");
    }
    match (tag, field) {
        ("VideoComponentParam", "LowerBound") => Some("false"),
        ("VideoComponentParam", "UpperBound") => Some("true"),
        _ => None,
    }
}

/// Depth-first rebuild of required sparse fields on `el`.
/// Returns the exact number of UTF-8 bytes added to `el` when rendered.
fn rebuild_element(el: &mut MiniElement, stats: &mut BTreeMap<String, usize>) -> usize {
    let mut inserted_bytes = 0usize;
    for child in &mut el.content {
        if let MiniNode::Element(ce) = child {
            inserted_bytes += rebuild_element(ce, stats);
        }
    }
    if el.self_closing {
        return inserted_bytes;
    }
    let Some(required_fields) = required_fields_for_tag(&el.tag) else {
        return inserted_bytes;
    };

    let present: HashSet<&str> = el
        .content
        .iter()
        .filter_map(|n| match n {
            MiniNode::Element(ce) => Some(ce.tag.as_str()),
            MiniNode::Text(_) => None,
        })
        .collect();

    let class_id = find_attr_value(&el.open_tag, "ClassID").unwrap_or("");

    let mut sep = "\n";
    let mut best_len = 0usize;
    for item in &el.content {
        if let MiniNode::Text(s) = item
            && s.trim().is_empty()
            && s.contains('\n')
            && s.len() > best_len
        {
            sep = s.as_str();
            best_len = s.len();
        }
    }
    let sep = sep.to_string();

    let mut missing: Vec<MiniElement> = Vec::new();
    for &field in required_fields {
        if present.contains(field) {
            continue;
        }
        let Some(value) = default_value_for_field(&el.tag, class_id, field) else {
            continue;
        };
        missing.push(MiniElement::leaf(field, value));
        *stats
            .entry(format!("{}/{field}", el.tag))
            .or_insert(0) += 1;
    }

    if missing.is_empty() {
        return inserted_bytes;
    }

    let trailing = match el.content.last() {
        Some(MiniNode::Text(s)) if s.trim().is_empty() => match el.content.pop() {
            Some(MiniNode::Text(t)) => Some(t),
            _ => None,
        },
        _ => None,
    };

    for leaf in missing {
        let mut rendered = String::new();
        leaf.render(&mut rendered);
        inserted_bytes += sep.len() + rendered.len();
        el.content.push(MiniNode::Text(sep.clone()));
        el.content.push(MiniNode::Element(leaf));
    }

    if let Some(t) = trailing {
        el.content.push(MiniNode::Text(t));
    }

    inserted_bytes
}

/// Re-insert Premiere Pro 2026 omitted `<VideoComponentParam>` bounds across `xml`, operating on
/// one `<VideoComponentParam ... Version="\d+" ...>...</VideoComponentParam>` instance at a time
/// so multi-hundred-MB projects stay fast and memory-efficient.
fn reconstruct_positional_classes(xml: &str) -> NleResult<(String, BTreeMap<String, usize>)> {
    const TAG: &str = "VideoComponentParam";
    const OPEN_PREFIX: &str = "<VideoComponentParam";
    const CLOSE_TAG: &str = "</VideoComponentParam>";

    let mut stats: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = String::with_capacity(xml.len() + 4096);
    let bytes = xml.as_bytes();
    let mut cursor = 0usize;

    while let Some(start) = find_outside_comment_or_cdata(xml, cursor, OPEN_PREFIX) {
        let after_name = start + OPEN_PREFIX.len();
        if after_name >= bytes.len() || !bytes[after_name].is_ascii_whitespace() {
            out.push_str(&xml[cursor..after_name]);
            cursor = after_name;
            continue;
        }
        let Some(gt) = find_tag_end(xml, start) else {
            return Err(NleError::Xml(format!(
                "Unterminated <{TAG}> opening tag at byte {start}"
            )));
        };
        let open_end = gt + 1;
        let open_tag = &xml[start..open_end];

        // Only match definition elements carrying Version="\d+" and a body (not self-closing refs).
        if open_tag.ends_with("/>") || find_numeric_attr_value_span(open_tag, "Version").is_none() {
            out.push_str(&xml[cursor..open_end]);
            cursor = open_end;
            continue;
        }

        let Some(close_pos) = find_outside_comment_or_cdata(xml, open_end, CLOSE_TAG) else {
            return Err(NleError::Xml(format!(
                "Unclosed <{TAG}> definition starting at byte {start}"
            )));
        };
        let region_end = close_pos + CLOSE_TAG.len();
        let region = &xml[start..region_end];

        // Copy untouched bytes before this element.
        out.push_str(&xml[cursor..start]);

        let mut roots = parse_mini_xml(region)?;
        let mut rendered = String::with_capacity(region.len() + 128);
        let mut region_inserted = 0usize;
        for node in &mut roots {
            match node {
                MiniNode::Text(s) => rendered.push_str(s),
                MiniNode::Element(el) => {
                    region_inserted += rebuild_element(el, &mut stats);
                    el.render(&mut rendered);
                }
            }
        }

        // Strict render-fidelity guard: parsing + rendering must be byte-identical except for the
        // exact leaves we deliberately appended.
        if region_inserted == 0 {
            if rendered != region {
                return Err(NleError::Xml(format!(
                    "Render fidelity check failed: <{TAG}> changed without field insertion"
                )));
            }
        } else if rendered.len() != region.len() + region_inserted {
            return Err(NleError::Xml(format!(
                "Render fidelity check failed: <{TAG}> grew by {} bytes, expected {region_inserted}",
                rendered.len().saturating_sub(region.len())
            )));
        }

        out.push_str(&rendered);
        cursor = region_end;
    }

    out.push_str(&xml[cursor..]);
    Ok((out, stats))
}

fn verify_downgraded_xml(xml: &str, want_version: u32, reinserted: bool) -> NleResult<()> {
    let got = detect_prproj_version_from_xml(xml)
        .map_err(|e| NleError::Xml(format!("Verification failed: {e}")))?;
    if got != want_version {
        return Err(NleError::Xml(format!(
            "Verification failed: output <Project> version is {got}, expected {want_version}"
        )));
    }
    if !reinserted {
        return Ok(());
    }
    let (re_xml, stats) = reconstruct_positional_classes(xml)
        .map_err(|e| NleError::Xml(format!("Verification re-parse failed: {e}")))?;
    let still_missing: Vec<String> = stats
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(k, n)| format!("{k} ({n}x)"))
        .collect();
    if !still_missing.is_empty() {
        return Err(NleError::Xml(format!(
            "Verification failed: reconstruction still inserted {}; required fields missing after downgrade",
            still_missing.join(", ")
        )));
    }
    if re_xml != xml {
        return Err(NleError::Xml(
            "Verification failed: second reconstruction pass changed the output (not a fixpoint)"
                .into(),
        ));
    }
    Ok(())
}

// ── Public `.prproj` downgrade APIs ────────────────────────────────────

/// Internal helper error distinguishing "target is not older than source" (which is a routine
/// copy-through case inside a Premiere Production walk).
#[derive(Debug)]
enum ResolveTargetError {
    NotOlder { target: u32, source: u32 },
    Other(NleError),
}

fn resolve_target_version(
    source_version: u32,
    requested: Option<u32>,
    warnings: &mut Vec<String>,
) -> Result<u32, ResolveTargetError> {
    if source_version > newest_known_project_version() {
        warnings.push(format!(
            "Source uses unrecognised newer Premiere Pro schema version {source_version} (newest known is {}); attempting conversion anyway.",
            newest_known_project_version()
        ));
    }
    if let Some(target) = requested {
        if target == 0 {
            return Err(ResolveTargetError::Other(NleError::InvalidFormat(
                "Target Premiere Pro schema version must be >= 1".into(),
            )));
        }
        if target >= source_version {
            return Err(ResolveTargetError::NotOlder {
                target,
                source: source_version,
            });
        }
        return Ok(target);
    }
    let Some(prev) = previous_premiere_release(source_version) else {
        return Err(ResolveTargetError::Other(NleError::InvalidFormat(format!(
            "Source is Premiere Pro schema version {source_version}; no known earlier release to downgrade to (specify an explicit target version)."
        ))));
    };
    Ok(prev.project_version)
}

/// Downgrade decompressed Adobe Premiere Pro `<PremiereData>` XML to an older schema version.
///
/// If `target_version` is `None`, automatically chooses the release one step below the source
/// (e.g. `45` / 2026 → `43` / 2025).
pub fn downgrade_prproj_xml(
    xml: &str,
    target_version: Option<u32>,
) -> NleResult<DowngradedPrprojXml> {
    let source_version = detect_prproj_version_from_xml(xml)?;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(source_version, target_version, &mut warnings) {
        Ok(v) => v,
        Err(ResolveTargetError::NotOlder { target, source }) => {
            return Err(NleError::InvalidFormat(format!(
                "Target version {} is not older than the source project's version {}; choose an older Premiere Pro release.",
                format_premiere_version(target),
                format_premiere_version(source),
            )));
        }
        Err(ResolveTargetError::Other(e)) => return Err(e),
    };

    let reinsert = needs_field_reinsertion(source_version, target);
    let (working_xml, fields_reinserted) = if reinsert {
        reconstruct_positional_classes(xml)?
    } else {
        (xml.to_string(), BTreeMap::new())
    };
    let output_xml = set_project_version(&working_xml, target)?;
    verify_downgraded_xml(&output_xml, target, reinsert)?;

    Ok(DowngradedPrprojXml {
        xml: output_xml,
        source_version,
        target_version: target,
        fields_reinserted,
        warnings,
    })
}

/// Stamp `<Project ObjectID="1" ... Version="N">` on XML generated by [`crate::writer::PremiereWriter`].
///
/// If `target_version < DEFAULT_WRITER_PROJECT_VERSION`, runs the full sparse-to-dense downgrade
/// and self-verification pass; if `target_version == DEFAULT_WRITER_PROJECT_VERSION`, returns `xml`
/// unchanged; if `target_version > DEFAULT_WRITER_PROJECT_VERSION`, stamps the version and verifies.
pub(crate) fn retarget_generated_prproj_xml(
    xml: String,
    target_version: u32,
) -> NleResult<(String, BTreeMap<String, usize>)> {
    let source_version = detect_prproj_version_from_xml(&xml)?;
    if target_version == source_version {
        return Ok((xml, BTreeMap::new()));
    }
    if target_version < source_version {
        let downgraded = downgrade_prproj_xml(&xml, Some(target_version))?;
        return Ok((downgraded.xml, downgraded.fields_reinserted));
    }
    let stamped = set_project_version(&xml, target_version)?;
    verify_downgraded_xml(&stamped, target_version, false)?;
    Ok((stamped, BTreeMap::new()))
}

fn read_maybe_gzip_bounded(path: &Path, max_bytes: usize, label: &str) -> NleResult<Vec<u8>> {
    let mut file = File::open(path)?;
    let raw = nle_core::read_to_end_bounded(&mut file, max_bytes, label)?;
    if raw.len() >= 2 && raw[0] == 0x1F && raw[1] == 0x8B {
        let mut decoder = GzDecoder::new(&raw[..]);
        nle_core::read_to_end_bounded(&mut decoder, max_bytes, label)
    } else {
        Ok(raw)
    }
}

/// Detect the Premiere Pro schema version from a `.prproj` file (gzipped or plain XML).
pub fn detect_prproj_version_file(path: &Path) -> NleResult<u32> {
    let bytes = read_maybe_gzip_bounded(path, MAX_PRPROJ_XML_BYTES, ".prproj file")?;
    let xml = String::from_utf8(bytes)
        .map_err(|e| NleError::InvalidFormat(format!(".prproj is not valid UTF-8 XML: {e}")))?;
    detect_prproj_version_from_xml(&xml)
}

/// Downgrade a `.prproj` file on disk and write the gzip-compressed result to `dst`.
///
/// When `overwrite` is `false`, refuses to overwrite an existing `dst` file.
pub fn downgrade_prproj_file(
    src: &Path,
    dst: &Path,
    target_version: Option<u32>,
    overwrite: bool,
) -> NleResult<PrprojDowngradeReport> {
    if !overwrite && dst.symlink_metadata().is_ok() {
        return Err(NleError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Output file '{}' already exists", dst.display()),
        )));
    }
    let xml_bytes = read_maybe_gzip_bounded(src, MAX_PRPROJ_XML_BYTES, ".prproj file")?;
    let xml = String::from_utf8(xml_bytes)
        .map_err(|e| NleError::InvalidFormat(format!(".prproj is not valid UTF-8 XML: {e}")))?;
    write_downgraded_prproj_xml(src, dst, &xml, target_version, overwrite)
}

fn write_downgraded_prproj_xml(
    src: &Path,
    dst: &Path,
    xml: &str,
    target_version: Option<u32>,
    overwrite: bool,
) -> NleResult<PrprojDowngradeReport> {
    let downgraded = downgrade_prproj_xml(xml, target_version)?;

    if let Some(parent) = dst.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut compressed = Vec::with_capacity(downgraded.xml.len() / 6);
    {
        let mut encoder = GzEncoder::new(&mut compressed, Compression::best());
        encoder
            .write_all(downgraded.xml.as_bytes())
            .map_err(|e| NleError::Archive(format!("Failed to gzip downgraded .prproj: {e}")))?;
        encoder
            .finish()
            .map_err(|e| NleError::Archive(format!("Failed to finish gzip stream: {e}")))?;
    }

    write_file_checked(dst, &compressed, overwrite)?;

    Ok(PrprojDowngradeReport {
        input_path: src.to_string_lossy().into_owned(),
        output_path: dst.to_string_lossy().into_owned(),
        source_version: downgraded.source_version,
        source_release: format_premiere_version(downgraded.source_version),
        target_version: downgraded.target_version,
        target_release: format_premiere_version(downgraded.target_version),
        sparse_reconstruction_applied: needs_field_reinsertion(
            downgraded.source_version,
            downgraded.target_version,
        ),
        fields_reinserted: downgraded.fields_reinserted,
        warnings: downgraded.warnings,
    })
}

fn write_file_checked(dst: &Path, data: &[u8], overwrite: bool) -> NleResult<()> {
    if overwrite {
        nle_core::atomic_write_bytes(dst, data)?;
        Ok(())
    } else {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dst)?;
        if let Err(err) = file.write_all(data).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(dst);
            return Err(NleError::Io(err));
        }
        Ok(())
    }
}

// ── Premiere Pro Productions (`.prodset` + folder mirroring) ───────────

#[derive(Debug, Deserialize)]
struct RawProdsetVersions {
    #[serde(rename = "mProjectVersion")]
    project_version: Option<u32>,
    #[serde(rename = "mMinCompatibleProjectVersion")]
    min_compatible_project_version: Option<u32>,
}

fn decode_prodset_bytes(raw: &[u8]) -> NleResult<(String, bool)> {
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

fn encode_prodset_bytes(json: &str, target_version: u32) -> (Vec<u8>, bool) {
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

fn parse_prodset_json(json: &str) -> NleResult<RawProdsetVersions> {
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
fn set_prodset_json_key(json: &str, key: &str, value: u32) -> NleResult<String> {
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

fn check_production_target_version(target_version: u32) -> NleResult<()> {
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

fn verify_prodset_bytes(encoded: &[u8], want_version: u32) -> NleResult<()> {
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

struct ProductionWalkState {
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

fn walk_production_dir(dir: &Path, state: &mut ProductionWalkState) -> NleResult<()> {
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

fn copy_file_exclusive(src: &Path, dst: &Path) -> io::Result<()> {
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

fn recreate_symlink(target: &Path, dst: &Path, is_dir: bool) -> io::Result<()> {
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

// ── Downgrade Compatibility Preview ────────────────────────────────────

/// Severity/impact of a version-gated Premiere Pro feature when downgrading to an older release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DowngradeImpact {
    /// Feature does not exist in the target release and will be dropped, ignored, or show as offline.
    Loss,
    /// Feature may degrade partially or lose auxiliary metadata while core timeline edits remain intact.
    Partial,
    /// Handled automatically by the downgrader (e.g. sparse parameter bound reconstruction or `.prodset` encoding).
    AutoHandled,
}

/// One detected feature or compatibility finding for a planned Premiere Pro downgrade.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DowngradeCompatibilityItem {
    pub code: String,
    pub feature: String,
    pub impact: DowngradeImpact,
    pub introduced_in_version: u32,
    pub introduced_in_release: String,
    pub count: usize,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<String>,
}

/// Complete compatibility preview before downgrading a `.prproj`, `.prodset`, Premiere Production,
/// or exporting canonical IR to an older Premiere Pro version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PremiereDowngradePreview {
    /// `"prproj"`, `"prodset"`, `"production"`, or `"ir_export"`.
    pub kind: String,
    pub source_version: u32,
    pub source_release: String,
    pub target_version: u32,
    pub target_release: String,
    pub sparse_reconstruction_needed: bool,
    pub sparse_bounds_to_reconstruct: usize,
    pub lumetri_bound_overrides: usize,
    pub prodset_utf16_conversion_needed: bool,
    pub projects_to_downgrade: usize,
    pub projects_already_compatible: usize,
    pub loss_count: usize,
    pub partial_count: usize,
    pub auto_handled_count: usize,
    pub items: Vec<DowngradeCompatibilityItem>,
    pub warnings: Vec<String>,
}

const PREVIEW_XML_OPTIONS: ParsingOptions = ParsingOptions {
    allow_dtd: false,
    nodes_limit: 4_000_000,
};

#[derive(Default)]
struct XmlFeatureTallies {
    sparse_missing_bounds: usize,
    sparse_lumetri_overrides: usize,
    aemask2_object_masks: usize,
    aemask2_shape_masks: usize,
    film_impact_count: usize,
    film_impact_examples: BTreeSet<String>,
    motion_intrinsic_crop: usize,
    color_management_v2: usize,
    enhance_speech: usize,
    transcript_clips: usize,
    audio_remix: usize,
    caption_tracks: usize,
    caption_cues: usize,
    auto_reframe: usize,
    lumetri_count: usize,
    lumetri_curves_wheels: usize,
    essential_graphics: usize,
}

impl XmlFeatureTallies {
    fn merge_from(&mut self, other: Self) {
        self.sparse_missing_bounds += other.sparse_missing_bounds;
        self.sparse_lumetri_overrides += other.sparse_lumetri_overrides;
        self.aemask2_object_masks += other.aemask2_object_masks;
        self.aemask2_shape_masks += other.aemask2_shape_masks;
        self.film_impact_count += other.film_impact_count;
        for ex in other.film_impact_examples {
            if self.film_impact_examples.len() < 6 {
                self.film_impact_examples.insert(ex);
            }
        }
        self.motion_intrinsic_crop += other.motion_intrinsic_crop;
        self.color_management_v2 += other.color_management_v2;
        self.enhance_speech += other.enhance_speech;
        self.transcript_clips += other.transcript_clips;
        self.audio_remix += other.audio_remix;
        self.caption_tracks += other.caption_tracks;
        self.caption_cues += other.caption_cues;
        self.auto_reframe += other.auto_reframe;
        self.lumetri_count += other.lumetri_count;
        self.lumetri_curves_wheels += other.lumetri_curves_wheels;
        self.essential_graphics += other.essential_graphics;
    }
}

fn direct_child_text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn find_descendant_text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn start_keyframe_scalar(param: Node<'_, '_>) -> Option<f64> {
    let raw = direct_child_text(param, "StartKeyframe")?;
    let val = raw.split(',').nth(1)?.trim();
    val.parse::<f64>().ok()
}

fn param_has_non_empty_blob_or_keyframes(param: Node<'_, '_>) -> bool {
    if direct_child_text(param, "Keyframes").is_some() {
        return true;
    }
    if param
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "StartKeyframeValue")
        .is_some_and(|n| {
            n.text().is_some_and(|t| !t.trim().is_empty()) || n.attribute("BinaryHash").is_some()
        })
    {
        return true;
    }
    false
}

fn collect_component_param_refs<'a>(comp: Node<'a, 'a>) -> Vec<&'a str> {
    let mut refs = Vec::new();
    for desc in comp.descendants().filter(|n| n.is_element()) {
        if desc.tag_name().name() == "Param"
            && let Some(r) = desc.attribute("ObjectRef")
        {
            refs.push(r);
        }
    }
    refs
}

fn tally_prproj_xml_features(xml: &str, count_sparse_bounds: bool) -> NleResult<XmlFeatureTallies> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml)?;
    let doc = Document::parse_with_options(&cleaned, PREVIEW_XML_OPTIONS)
        .map_err(|e| NleError::Xml(e.to_string()))?;
    let root = doc.root_element();

    let mut tallies = XmlFeatureTallies::default();

    // Index top-level params by ObjectID so component checks (AEMask2 Type=4, Lumetri curves/wheels) stay O(1).
    let mut params_by_id: HashMap<&str, Node<'_, '_>> = HashMap::new();
    for node in root.children().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        if matches!(
            tag,
            "VideoComponentParam" | "ArbVideoComponentParam" | "PointComponentParam"
        ) && let Some(id) = node.attribute("ObjectID")
        {
            params_by_id.entry(id).or_insert(node);
        }
    }

    for node in root.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();

        // 1. Sparse VideoComponentParam bounds + non-zero intrinsic Motion Crop
        if tag == "VideoComponentParam"
            && node
                .attribute("Version")
                .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            && node.has_children()
        {
            if count_sparse_bounds {
                let mut has_lower = false;
                let mut has_upper = false;
                for c in node.children().filter(|c| c.is_element()) {
                    match c.tag_name().name() {
                        "LowerBound" => has_lower = true,
                        "UpperBound" => has_upper = true,
                        _ => {}
                    }
                }
                if !has_lower {
                    tallies.sparse_missing_bounds += 1;
                }
                if !has_upper {
                    tallies.sparse_missing_bounds += 1;
                    if node
                        .attribute("ClassID")
                        .is_some_and(|cid| cid.eq_ignore_ascii_case(LUMETRI_COLOR_SELECTOR_CLASS_ID))
                    {
                        tallies.sparse_lumetri_overrides += 1;
                    }
                }
            }

            if let Some(name) = direct_child_text(node, "Name")
                && matches!(name, "Crop Left" | "Crop Top" | "Crop Right" | "Crop Bottom")
            {
                let has_kf = direct_child_text(node, "Keyframes").is_some();
                let non_zero = start_keyframe_scalar(node).is_some_and(|v| v.abs() > 1e-4);
                if has_kf || non_zero {
                    tallies.motion_intrinsic_crop += 1;
                }
            }
        }

        // 2. VideoFilterComponent / VideoTransitionTrackItem / AudioFilterComponent match names
        if matches!(
            tag,
            "VideoFilterComponent" | "VideoTransitionTrackItem" | "AudioFilterComponent"
        ) && let Some(match_name) = find_descendant_text(node, "MatchName")
            .or_else(|| find_descendant_text(node, "FilterMatchName"))
        {
            let lower = match_name.to_ascii_lowercase();
            if lower == "ae.adbe aemask2" {
                // Distinguish AI Object Mask (ParameterID = 22, value = 4) vs shape/tracked masks
                let mut is_object_mask = false;
                for pref in collect_component_param_refs(node) {
                    if let Some(&pnode) = params_by_id.get(pref)
                        && direct_child_text(pnode, "ParameterID") == Some("22")
                        && start_keyframe_scalar(pnode)
                            .is_some_and(|v| v.is_finite() && v.round() as i64 == 4)
                    {
                        is_object_mask = true;
                        break;
                    }
                }
                if is_object_mask {
                    tallies.aemask2_object_masks += 1;
                } else {
                    tallies.aemask2_shape_masks += 1;
                }
            } else if lower.starts_with("ae.impact_") || lower.starts_with("ae.ae_impact_") {
                tallies.film_impact_count += 1;
                if tallies.film_impact_examples.len() < 6 {
                    let display = find_descendant_text(node, "DisplayName")
                        .unwrap_or(match_name)
                        .to_string();
                    tallies.film_impact_examples.insert(display);
                }
            } else if lower == "ae.adbe text" || lower == "ae.adbe vector motion" {
                tallies.essential_graphics += 1;
            } else if lower == "ae.adbe lumetri" {
                tallies.lumetri_count += 1;
                // Check for selective Hue/Sat/Luma curves (ParameterID 40..=44, 106, 108, 110, 112) or Color Wheels (47)
                let mut has_curves_or_wheels = false;
                for pref in collect_component_param_refs(node) {
                    if let Some(&pnode) = params_by_id.get(pref)
                        && let Some(pid) = direct_child_text(pnode, "ParameterID")
                            .and_then(|s| s.parse::<u32>().ok())
                        && matches!(pid, 40..=44 | 47 | 106 | 108 | 110 | 112)
                        && param_has_non_empty_blob_or_keyframes(pnode)
                    {
                        has_curves_or_wheels = true;
                        break;
                    }
                }
                if has_curves_or_wheels {
                    tallies.lumetri_curves_wheels += 1;
                }
            } else if lower.contains("autoreframe") {
                tallies.auto_reframe += 1;
            } else if lower.contains("audioremix") || lower == "ae.adbe remix" {
                tallies.audio_remix += 1;
            }
        }

        // 3. Dedicated XML elements for newer Premiere features
        match tag {
            "CaptionDataClipTrack" => tallies.caption_tracks += 1,
            "CaptionDataClipTrackItem" => tallies.caption_cues += 1,
            "TranscriptClip" => tallies.transcript_clips += 1,
            "AudioRemix" | "RemixClip" => tallies.audio_remix += 1,
            _ => {}
        }

        // 4. Essential Sound Enhance Speech / AI restoration (ESP.*)
        if (tag.starts_with("ESP.RestorationSection.") || tag.starts_with("ESP.EnhanceSpeech"))
            && let Some(t) = node.text().map(str::trim)
            && !t.is_empty()
            && !t.eq_ignore_ascii_case("false")
            && t != "0"
            && t != "0.0"
        {
            tallies.enhance_speech += 1;
        }

        // 5. Wide-gamut / Log Color Management v2 settings
        if (tag == "ColorManagementSettings" || tag.contains("ColorManagement"))
            && let Some(txt) = node.text()
            && (txt.contains("\"autoToneMapEnabled\":true")
                || txt.contains("\"enableLogColorManagement\":1")
                || txt.contains("\"enableLogColorManagement\":2"))
        {
            tallies.color_management_v2 += 1;
        }
    }

    Ok(tallies)
}

fn build_compatibility_items(
    tallies: &XmlFeatureTallies,
    source_version: u32,
    target_version: u32,
    prodset_utf16_needed: bool,
) -> Vec<DowngradeCompatibilityItem> {
    let mut items = Vec::new();
    let target_label = format_premiere_version(target_version);

    // ── Loss items (highest impact first) ──
    if target_version < 45 && tallies.aemask2_object_masks > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "aemask2_object_mask".into(),
            feature: "AI Object Masks (AEMask2)".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.aemask2_object_masks,
            detail: format!(
                "AI Object Masks were introduced in Premiere Pro 2026 and are not recognized by {target_label}; affected masks will be dropped on open."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 45 && tallies.aemask2_shape_masks > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "aemask2_shape_mask".into(),
            feature: "Premiere 2026 Vector / Tracked Masks (AEMask2)".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.aemask2_shape_masks,
            detail: format!(
                "Premiere Pro 2026 uses the new AE.ADBE AEMask2 mask engine; {target_label} cannot read AEMask2 shapes or tracking keyframes."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 45 && tallies.film_impact_count > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "film_impact_fx".into(),
            feature: "Built-in Film Impact Effects & Transitions".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.film_impact_count,
            detail: format!(
                "Built-in Film Impact effects/transitions appear as offline/missing plugins in {target_label} unless the third-party Film Impact plugin pack is installed."
            ),
            examples: tallies.film_impact_examples.iter().cloned().collect(),
        });
    }

    if target_version < 45 && tallies.motion_intrinsic_crop > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "motion_intrinsic_crop".into(),
            feature: "Intrinsic Motion Crop".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.motion_intrinsic_crop,
            detail: format!(
                "Non-zero Crop Left/Top/Right/Bottom values inside intrinsic AE.ADBE Motion were added in Premiere Pro 2026 and will be ignored in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 42 && tallies.enhance_speech > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "enhance_speech".into(),
            feature: "Essential Sound Enhance Speech / AI Restoration".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 42,
            introduced_in_release: "Premiere Pro 2024".into(),
            count: tallies.enhance_speech,
            detail: format!(
                "AI Enhance Speech audio restoration properties are not supported in {target_label} and will be ignored."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 40 && tallies.audio_remix > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "audio_remix".into(),
            feature: "Audio Remix Retiming".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 40,
            introduced_in_release: "Premiere Pro 2022".into(),
            count: tallies.audio_remix,
            detail: format!(
                "Intelligent Audio Remix retiming was introduced in Premiere Pro 2022 and will not function in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 39 && (tallies.caption_tracks > 0 || tallies.caption_cues > 0) {
        let cue_note = if tallies.caption_cues > 0 {
            format!(
                " ({} caption track(s), {} cue(s))",
                tallies.caption_tracks, tallies.caption_cues
            )
        } else {
            String::new()
        };
        items.push(DowngradeCompatibilityItem {
            code: "modern_captions_track".into(),
            feature: "Modern Captions Tracks (Text Panel)".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 39,
            introduced_in_release: "Premiere Pro 2021".into(),
            count: tallies.caption_tracks.max(1),
            detail: format!(
                "Modern CaptionDataClipTrack captions{cue_note} were introduced in Premiere Pro 2021 and will not load in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 37 && tallies.auto_reframe > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "auto_reframe".into(),
            feature: "Auto Reframe Effect".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 37,
            introduced_in_release: "Premiere Pro 2020".into(),
            count: tallies.auto_reframe,
            detail: format!(
                "Auto Reframe was introduced in Premiere Pro 2020 and will appear offline in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 32 && tallies.essential_graphics > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "essential_graphics".into(),
            feature: "Essential Graphics Titles & Vector Motion".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 32,
            introduced_in_release: "Premiere Pro 2017".into(),
            count: tallies.essential_graphics,
            detail: format!(
                "Essential Graphics (AE.ADBE Text / Vector Motion) was introduced in Premiere Pro CC 2017 and will not render in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 29 && tallies.lumetri_count > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "lumetri_color".into(),
            feature: "Lumetri Color Grades".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 29,
            introduced_in_release: "Premiere Pro 2015".into(),
            count: tallies.lumetri_count,
            detail: format!(
                "Lumetri Color was introduced in Premiere Pro CC 2015 and will appear offline in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    // ── Partial / degraded items ──
    if target_version < 43 && tallies.color_management_v2 > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "color_management_v2".into(),
            feature: "Log Color Management & Auto Tone Mapping".into(),
            impact: DowngradeImpact::Partial,
            introduced_in_version: 43,
            introduced_in_release: "Premiere Pro 2025".into(),
            count: tallies.color_management_v2,
            detail: format!(
                "Premiere Color Management v2 settings (auto log decode / HDR tone mapping) are ignored by {target_label}; standard Rec. 709 timelines still open normally, while log/HDR clips may need manual LUTs."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 41 && tallies.transcript_clips > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "text_based_editing_transcripts".into(),
            feature: "Text-Based Editing Transcripts".into(),
            impact: DowngradeImpact::Partial,
            introduced_in_version: 41,
            introduced_in_release: "Premiere Pro 2023".into(),
            count: tallies.transcript_clips,
            detail: format!(
                "Text-Based Editing transcript metadata will be unavailable in {target_label}; all timeline cuts and clips remain intact."
            ),
            examples: Vec::new(),
        });
    }

    if (29..35).contains(&target_version) && tallies.lumetri_curves_wheels > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "lumetri_curves_wheels".into(),
            feature: "Lumetri Selective Hue/Sat/Luma Curves & Color Wheels".into(),
            impact: DowngradeImpact::Partial,
            introduced_in_version: 35,
            introduced_in_release: "Premiere Pro 2019".into(),
            count: tallies.lumetri_curves_wheels,
            detail: format!(
                "Selective Hue/Sat/Luma curves added in Premiere Pro CC 2019 may reset or be ignored in {target_label} while basic Lumetri adjustments remain."
            ),
            examples: Vec::new(),
        });
    }

    // ── Auto-handled compatibility adaptations ──
    if needs_field_reinsertion(source_version, target_version) {
        let override_note = if tallies.sparse_lumetri_overrides > 0 {
            format!(
                " (including {} Lumetri Color selector u64::MAX override(s))",
                tallies.sparse_lumetri_overrides
            )
        } else {
            String::new()
        };
        let detail = if tallies.sparse_missing_bounds > 0 {
            format!(
                "Automatically re-inserts {} missing LowerBound/UpperBound tag(s){override_note} into VideoComponentParam blocks so {target_label} opens the project cleanly without reporting damage.",
                tallies.sparse_missing_bounds
            )
        } else {
            format!(
                "Sparse-to-dense reconstruction check will run for {target_label} (all VideoComponentParam bounds are already present)."
            )
        };
        items.push(DowngradeCompatibilityItem {
            code: "sparse_bounds_reconstructed".into(),
            feature: "Premiere 2026 Sparse Parameter Bounds".into(),
            impact: DowngradeImpact::AutoHandled,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.sparse_missing_bounds,
            detail,
            examples: Vec::new(),
        });
    }

    if prodset_utf16_needed {
        items.push(DowngradeCompatibilityItem {
            code: "prodset_utf16_reencode".into(),
            feature: "Production Settings (.prodset) UTF-16LE Encoding".into(),
            impact: DowngradeImpact::AutoHandled,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: 1,
            detail: format!(
                "Automatically converts .prodset JSON from UTF-8 to BOM-less UTF-16LE so {target_label} preserves scratch disk, ingest, and project settings."
            ),
            examples: Vec::new(),
        });
    }

    items
}

fn summarize_preview_counts(items: &[DowngradeCompatibilityItem]) -> (usize, usize, usize) {
    let mut loss = 0usize;
    let mut partial = 0usize;
    let mut auto_handled = 0usize;
    for item in items {
        match item.impact {
            DowngradeImpact::Loss => loss += 1,
            DowngradeImpact::Partial => partial += 1,
            DowngradeImpact::AutoHandled => auto_handled += 1,
        }
    }
    (loss, partial, auto_handled)
}

/// Preview what features may be lost, degraded, or automatically reconstructed when downgrading
/// decompressed `.prproj` XML to `target_version` (or the immediately previous release when `None`).
pub fn preview_prproj_downgrade_xml(
    xml: &str,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let source_version = detect_prproj_version_from_xml(xml)?;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(source_version, target_version, &mut warnings) {
        Ok(v) => v,
        Err(ResolveTargetError::NotOlder { target, source }) => {
            return Err(NleError::InvalidFormat(format!(
                "Target version {} is not older than the source project's version {}; choose an older Premiere Pro release.",
                format_premiere_version(target),
                format_premiere_version(source),
            )));
        }
        Err(ResolveTargetError::Other(e)) => return Err(e),
    };

    let reinsert = needs_field_reinsertion(source_version, target);
    let tallies = tally_prproj_xml_features(xml, reinsert)?;
    let items = build_compatibility_items(&tallies, source_version, target, false);
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    Ok(PremiereDowngradePreview {
        kind: "prproj".into(),
        source_version,
        source_release: format_premiere_version(source_version),
        target_version: target,
        target_release: format_premiere_version(target),
        sparse_reconstruction_needed: reinsert,
        sparse_bounds_to_reconstruct: tallies.sparse_missing_bounds,
        lumetri_bound_overrides: tallies.sparse_lumetri_overrides,
        prodset_utf16_conversion_needed: false,
        projects_to_downgrade: 1,
        projects_already_compatible: 0,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings,
    })
}

/// Preview downgrading a `.prproj` file on disk without modifying anything.
pub fn preview_prproj_downgrade_file(
    path: &Path,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let xml_bytes = read_maybe_gzip_bounded(path, MAX_PRPROJ_XML_BYTES, ".prproj file")?;
    let xml = String::from_utf8(xml_bytes)
        .map_err(|e| NleError::InvalidFormat(format!(".prproj is not valid UTF-8 XML: {e}")))?;
    preview_prproj_downgrade_xml(&xml, target_version)
}

/// Preview downgrading a standalone `.prodset` file without modifying anything.
pub fn preview_prodset_downgrade_file(
    path: &Path,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let info = detect_prodset_version_file(path)?;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(info.project_version, target_version, &mut warnings) {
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

    let utf16_needed = info.project_version >= FIRST_UTF8_PRODSET_VERSION
        && target < FIRST_UTF8_PRODSET_VERSION;
    let tallies = XmlFeatureTallies::default();
    let items = build_compatibility_items(&tallies, info.project_version, target, utf16_needed);
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    Ok(PremiereDowngradePreview {
        kind: "prodset".into(),
        source_version: info.project_version,
        source_release: format_premiere_version(info.project_version),
        target_version: target,
        target_release: format_premiere_version(target),
        sparse_reconstruction_needed: false,
        sparse_bounds_to_reconstruct: 0,
        lumetri_bound_overrides: 0,
        prodset_utf16_conversion_needed: utf16_needed,
        projects_to_downgrade: 0,
        projects_already_compatible: 0,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings,
    })
}

fn walk_preview_production_dir(
    dir: &Path,
    target_version: u32,
    tallies: &mut XmlFeatureTallies,
    to_downgrade: &mut usize,
    already_compat: &mut usize,
    any_sparse: &mut bool,
    warnings: &mut Vec<String>,
) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_preview_production_dir(
                &path,
                target_version,
                tallies,
                to_downgrade,
                already_compat,
                any_sparse,
                warnings,
            );
            continue;
        }
        if !ft.is_file()
            || !path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("prproj"))
        {
            continue;
        }
        let bytes = match read_maybe_gzip_bounded(&path, MAX_PRPROJ_XML_BYTES, ".prproj file") {
            Ok(b) => b,
            Err(err) => {
                warnings.push(format!("Could not inspect '{}': {err}", path.display()));
                continue;
            }
        };
        let xml = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(err) => {
                warnings.push(format!(
                    "Could not decode '{}' as UTF-8: {err}",
                    path.display()
                ));
                continue;
            }
        };
        let src_ver = match detect_prproj_version_from_xml(&xml) {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("Could not read version of '{}': {err}", path.display()));
                continue;
            }
        };
        if src_ver <= target_version {
            *already_compat += 1;
            continue;
        }
        *to_downgrade += 1;
        let reinsert = needs_field_reinsertion(src_ver, target_version);
        if reinsert {
            *any_sparse = true;
        }
        match tally_prproj_xml_features(&xml, reinsert) {
            Ok(t) => tallies.merge_from(t),
            Err(err) => warnings.push(format!("Could not scan '{}': {err}", path.display())),
        }
    }
}

/// Preview downgrading an entire Premiere Pro Production folder without modifying anything.
pub fn preview_production_downgrade_dir(
    src_dir: &Path,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let prodset_path = find_top_level_prodset(src_dir)?;
    let info = detect_prodset_version_file(&prodset_path)?;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(info.project_version, target_version, &mut warnings) {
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

    let mut tallies = XmlFeatureTallies::default();
    let mut projects_to_downgrade = 0usize;
    let mut projects_already_compatible = 0usize;
    let mut any_sparse = false;

    walk_preview_production_dir(
        src_dir,
        target,
        &mut tallies,
        &mut projects_to_downgrade,
        &mut projects_already_compatible,
        &mut any_sparse,
        &mut warnings,
    );

    let utf16_needed = info.project_version >= FIRST_UTF8_PRODSET_VERSION
        && target < FIRST_UTF8_PRODSET_VERSION;
    let effective_src_for_sparse = if any_sparse {
        info.project_version.max(DEFAULT_WRITER_PROJECT_VERSION)
    } else {
        target
    };
    let items = build_compatibility_items(
        &tallies,
        effective_src_for_sparse,
        target,
        utf16_needed,
    );
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    Ok(PremiereDowngradePreview {
        kind: "production".into(),
        source_version: info.project_version,
        source_release: format_premiere_version(info.project_version),
        target_version: target,
        target_release: format_premiere_version(target),
        sparse_reconstruction_needed: any_sparse,
        sparse_bounds_to_reconstruct: tallies.sparse_missing_bounds,
        lumetri_bound_overrides: tallies.sparse_lumetri_overrides,
        prodset_utf16_conversion_needed: utf16_needed,
        projects_to_downgrade,
        projects_already_compatible,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings,
    })
}

/// Preview Premiere Pro version compatibility when exporting a canonical [`Project`] IR
/// (e.g. DaVinci Resolve / Final Cut Pro / Kdenlive / Avid → Premiere Pro `.prproj`) to an older
/// Premiere Pro `target_version` (`< 45`).
pub fn preview_project_premiere_compatibility(
    project: &Project,
    target_version: u32,
) -> PremiereDowngradePreview {
    let source_version = DEFAULT_WRITER_PROJECT_VERSION;
    let mut tallies = XmlFeatureTallies::default();

    for seq in &project.sequences {
        tallies.caption_tracks += seq.subtitle_tracks.len();
        tallies.caption_cues += seq.subtitle_tracks.iter().map(|t| t.cues.len()).sum::<usize>();

        for track in &seq.video_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Title {
                    tallies.essential_graphics += 1;
                }
                if clip.motion.crop_left.abs() > 1e-4
                    || clip.motion.crop_right.abs() > 1e-4
                    || clip.motion.crop_top.abs() > 1e-4
                    || clip.motion.crop_bottom.abs() > 1e-4
                {
                    tallies.motion_intrinsic_crop += 1;
                }
                for lum in &clip.lumetri_effects {
                    tallies.lumetri_count += 1;
                    if lum.curves.is_some()
                        || lum.hue_sat_curves.is_some()
                        || lum.shadows_wheel.is_some()
                        || lum.midtones_wheel.is_some()
                        || lum.highlights_wheel.is_some()
                    {
                        tallies.lumetri_curves_wheels += 1;
                    }
                    for m in &lum.masks {
                        if matches!(m.geometry, MaskGeometry::AiMask { .. }) {
                            tallies.aemask2_object_masks += 1;
                        } else {
                            tallies.aemask2_shape_masks += 1;
                        }
                    }
                }
                for fx in &clip.effects {
                    let id_lower = fx.match_name.to_ascii_lowercase();
                    if id_lower.contains("gaussian")
                        || id_lower.contains("impact_blur")
                        || id_lower.contains("mosaic")
                        || id_lower.contains("pixellate")
                        || id_lower.starts_with("ae.impact_")
                        || id_lower.starts_with("ae.ae_impact_")
                    {
                        tallies.film_impact_count += 1;
                        if tallies.film_impact_examples.len() < 6 {
                            tallies.film_impact_examples.insert(fx.display_name.clone());
                        }
                    }
                    for m in &fx.masks {
                        if matches!(m.geometry, MaskGeometry::AiMask { .. }) {
                            tallies.aemask2_object_masks += 1;
                        } else {
                            tallies.aemask2_shape_masks += 1;
                        }
                    }
                }
            }
        }
    }

    let items = build_compatibility_items(&tallies, source_version, target_version, false);
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    PremiereDowngradePreview {
        kind: "ir_export".into(),
        source_version,
        source_release: format_premiere_version(source_version),
        target_version,
        target_release: format_premiere_version(target_version),
        sparse_reconstruction_needed: needs_field_reinsertion(source_version, target_version),
        sparse_bounds_to_reconstruct: 0,
        lumetri_bound_overrides: 0,
        prodset_utf16_conversion_needed: false,
        projects_to_downgrade: 1,
        projects_already_compatible: 0,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_v45_sparse_xml() -> &'static str {
        r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
	<Project ObjectRef="1"/>
	<Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
		<Node Version="1"/>
	</Project>
	<VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Node Version="1"/>
		<Name>Scale</Name>
		<ParameterID>2</ParameterID>
		<StartKeyframe>-91445760000000000,100,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="11" ClassID="0fde4e9f-f895-4ba3-b0fe-9a6feafda583" Version="9">
		<Node Version="1"/>
		<Name>Tint Color</Name>
		<ParameterID>5</ParameterID>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="12" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Node Version="1"/>
		<LowerBound>0</LowerBound>
		<UpperBound>100</UpperBound>
		<Name>Opacity</Name>
	</VideoComponentParam>
</PremiereData>
"#
    }

    #[test]
    fn resolves_release_names_aliases_and_versions() {
        assert_eq!(resolve_premiere_release("2026").unwrap(), 45);
        assert_eq!(resolve_premiere_release("2025").unwrap(), 43);
        assert_eq!(resolve_premiere_release("Premiere Pro 2024").unwrap(), 42);
        assert_eq!(resolve_premiere_release("cc2019").unwrap(), 35);
        assert_eq!(resolve_premiere_release("CS4").unwrap(), 22);
        assert_eq!(resolve_premiere_release("v43").unwrap(), 43);
        assert_eq!(resolve_premiere_release("41").unwrap(), 41);
        assert!(resolve_premiere_release("1999").is_err());
        assert_eq!(previous_premiere_release(45).unwrap().project_version, 43);
        assert_eq!(previous_premiere_release(46).unwrap().project_version, 45);
        assert_eq!(previous_premiere_release(32).unwrap().project_version, 30);
        assert!(previous_premiere_release(22).is_none());
    }

    #[test]
    fn downgrades_v45_sparse_xml_to_v43_with_bounds_and_lumetri_override() {
        let res = downgrade_prproj_xml(sample_v45_sparse_xml(), None).expect("downgrade v45->v43");
        assert_eq!(res.source_version, 45);
        assert_eq!(res.target_version, 43);
        assert_eq!(detect_prproj_version_from_xml(&res.xml).unwrap(), 43);
        assert_eq!(res.fields_reinserted.get("VideoComponentParam/LowerBound"), Some(&2));
        assert_eq!(res.fields_reinserted.get("VideoComponentParam/UpperBound"), Some(&2));

        // Param 10 got false/true sentinels
        assert!(res.xml.contains("\t\t<LowerBound>false</LowerBound>\n\t\t<UpperBound>true</UpperBound>\n\t</VideoComponentParam>"));
        // Param 11 (Lumetri Color selector) got false / 18446744073709551615
        assert!(res.xml.contains("\t\t<LowerBound>false</LowerBound>\n\t\t<UpperBound>18446744073709551615</UpperBound>\n\t</VideoComponentParam>"));
        // Param 12 already had bounds and remained byte-identical
        assert!(res.xml.contains("\t\t<LowerBound>0</LowerBound>\n\t\t<UpperBound>100</UpperBound>\n\t\t<Name>Opacity</Name>\n\t</VideoComponentParam>"));
    }

    #[test]
    fn dense_to_dense_and_sparse_to_sparse_skip_field_reinsertion() {
        // v46 (2027) -> v45 (2026): both sparse, no reinsertion
        let v46_xml = sample_v45_sparse_xml().replace("Version=\"45\"", "Version=\"46\"");
        let res = downgrade_prproj_xml(&v46_xml, Some(45)).expect("v46->v45");
        assert!(res.fields_reinserted.is_empty());
        assert!(!res.xml.contains("<LowerBound>false</LowerBound>"));
        assert_eq!(detect_prproj_version_from_xml(&res.xml).unwrap(), 45);

        // v43 (2025) -> v41 (2023): both dense, no reinsertion
        let v43_xml = sample_v45_sparse_xml().replace("Version=\"45\"", "Version=\"43\"");
        let res = downgrade_prproj_xml(&v43_xml, Some(41)).expect("v43->v41");
        assert!(res.fields_reinserted.is_empty());
        assert_eq!(detect_prproj_version_from_xml(&res.xml).unwrap(), 41);
    }

    #[test]
    fn rejects_same_or_newer_target_version() {
        let err = downgrade_prproj_xml(sample_v45_sparse_xml(), Some(45)).unwrap_err();
        assert!(err.to_string().contains("not older"));
        let err2 = downgrade_prproj_xml(sample_v45_sparse_xml(), Some(46)).unwrap_err();
        assert!(err2.to_string().contains("not older"));
    }

    #[test]
    fn downgrades_prodset_utf8_to_utf16le_and_preserves_embedded_xml() {
        let prodset_json = r#"{"mIngestSettingsStr":"<Ingest attr=\"1\" & \"mProjectVersion\": 99/>","mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#;
        let (encoded, rep) =
            downgrade_prodset_bytes(prodset_json.as_bytes(), Some(43)).expect("downgrade prodset");
        assert_eq!(rep.source_version, 45);
        assert_eq!(rep.target_version, 43);
        assert!(rep.min_compatible_updated);
        assert!(rep.encoded_as_utf16_le);
        // Must be BOM-less UTF-16LE starting with '{', 0x00
        assert_eq!(&encoded[0..2], &[b'{', 0x00]);
        let (decoded, was_utf16) = decode_prodset_bytes(&encoded).unwrap();
        assert!(was_utf16);
        assert!(decoded.contains(r#""mProjectVersion":43"#));
        assert!(decoded.contains(r#""mMinCompatibleProjectVersion":43"#));
        // Embedded XML untouched (not re-escaped to \u003c)
        assert!(decoded.contains(r#"<Ingest attr=\"1\" & \"mProjectVersion\": 99/>"#));
    }

    #[test]
    fn refuses_production_below_premiere_2020_1() {
        let prodset_json = r#"{"mMinCompatibleProjectVersion":43,"mProjectVersion":43}"#;
        let err = downgrade_prodset_bytes(prodset_json.as_bytes(), Some(37)).unwrap_err();
        assert!(err.to_string().contains("2020.1"));
    }

    #[test]
    fn downgrades_production_folder_end_to_end() {
        let base = std::env::temp_dir().join(format!(
            "nle_premiere_prod_downgrade_test_{}",
            uuid::Uuid::new_v4()
        ));
        let src = base.join("MyShow");
        let dst = base.join("MyShow_2025");
        fs::create_dir_all(src.join("Episodes")).unwrap();

        let prodset_json = r#"{"mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#;
        fs::write(src.join("MyShow.prodset"), prodset_json).unwrap();
        fs::write(src.join("Episodes/Ep01.prproj"), sample_v45_sparse_xml()).unwrap();
        let older_proj = sample_v45_sparse_xml().replace("Version=\"45\"", "Version=\"42\"");
        fs::write(src.join("Episodes/Legacy.prproj"), older_proj).unwrap();
        fs::write(src.join("notes.txt"), "keep verbatim").unwrap();

        let rep = downgrade_production_dir(&src, &dst, Some(43)).expect("downgrade production");
        assert_eq!(rep.source_version, 45);
        assert_eq!(rep.target_version, 43);
        assert_eq!(rep.prodset_renamed_to, "MyShow_2025.prodset");
        assert_eq!(rep.projects_downgraded, 1);
        assert_eq!(rep.projects_copied_unchanged, 1);
        assert_eq!(rep.other_files_copied, 1);
        assert!(dst.join("MyShow_2025.prodset").exists());
        assert!(!dst.join("MyShow.prodset").exists());
        assert_eq!(
            detect_prproj_version_file(&dst.join("Episodes/Ep01.prproj")).unwrap(),
            43
        );
        assert_eq!(
            detect_prproj_version_file(&dst.join("Episodes/Legacy.prproj")).unwrap(),
            42
        );
        assert_eq!(
            fs::read_to_string(dst.join("notes.txt")).unwrap(),
            "keep verbatim"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn writer_retargets_generated_prproj_to_older_premiere_version() {
        let sample_xml = crate::sample_prproj_xml();
        let project = crate::parse_prproj_xml(&sample_xml, "WriterTargetTest").unwrap();
        assert_eq!(
            project.metadata.get("premiere_project_version").map(String::as_str),
            Some("45")
        );

        let opts = nle_core::ConversionOptions {
            target_format: nle_core::NleFormat::PremierePro,
            premiere_target_version: Some(43),
            ..Default::default()
        };
        let (xml_2025, report) = crate::build_prproj_xml(&project, &opts).expect("build v43 prproj");
        assert_eq!(detect_prproj_version_from_xml(&xml_2025).unwrap(), 43);
        assert!(report.messages.iter().any(|m| m.code == "premiere_target_version"));
        // Re-parsing our generated v43 .prproj succeeds and preserves sequences & version metadata
        let reparsed = crate::parse_prproj_xml(&xml_2025, "WriterTargetTest").unwrap();
        assert_eq!(
            reparsed.metadata.get("premiere_project_version").map(String::as_str),
            Some("43")
        );
        assert_eq!(reparsed.sequences.len(), project.sequences.len());
    }

    #[test]
    fn preview_detects_version_gated_features_without_zero_crop_false_positives() {
        let rich_v45_xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
	<Project ObjectRef="1"/>
	<Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
		<Node Version="1">
			<Properties Version="1">
				<ColorManagementSettings>{"enableLogColorManagement":2,"autoToneMapEnabled":true}</ColorManagementSettings>
				<ESP.RestorationSection.9>60</ESP.RestorationSection.9>
			</Properties>
		</Node>
	</Project>
	<VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Name>Crop Left</Name>
		<StartKeyframe>-91445760000000000,0,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="11" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Name>Crop Right</Name>
		<StartKeyframe>-91445760000000000,12.5,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="20" ClassID="6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8" Version="9">
		<ParameterID>22</ParameterID>
		<StartKeyframe>-91445760000000000,4,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="21" ClassID="6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8" Version="9">
		<ParameterID>22</ParameterID>
		<StartKeyframe>-91445760000000000,1,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoFilterComponent ObjectID="30">
		<MatchName>AE.ADBE AEMask2</MatchName>
		<Component><Params><Param Index="0" ObjectRef="20"/></Params></Component>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="31">
		<MatchName>AE.ADBE AEMask2</MatchName>
		<Component><Params><Param Index="0" ObjectRef="21"/></Params></Component>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="32">
		<MatchName>AE.Impact_Blur_FX</MatchName>
		<DisplayName>Gaussian Blur</DisplayName>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="33">
		<MatchName>AE.ADBE Text</MatchName>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="34">
		<MatchName>AE.ADBE Lumetri</MatchName>
	</VideoFilterComponent>
	<CaptionDataClipTrack ObjectUID="cap-1"/>
	<CaptionDataClipTrackItem ObjectID="cap-item-1"/>
	<TranscriptClip ObjectID="tc-1"/>
</PremiereData>
"#;

        // Downgrading 2026 -> 2025 (v43): only 2026-introduced features + sparse bounds should appear
        let p25 = preview_prproj_downgrade_xml(rich_v45_xml, Some(43)).expect("preview v43");
        let codes_25: Vec<&str> = p25.items.iter().map(|i| i.code.as_str()).collect();
        assert!(codes_25.contains(&"aemask2_object_mask"));
        assert!(codes_25.contains(&"aemask2_shape_mask"));
        assert!(codes_25.contains(&"film_impact_fx"));
        assert!(codes_25.contains(&"motion_intrinsic_crop"));
        assert!(codes_25.contains(&"sparse_bounds_reconstructed"));
        // Non-zero crop only (Crop Left=0 must NOT be counted!)
        let crop_item = p25
            .items
            .iter()
            .find(|i| i.code == "motion_intrinsic_crop")
            .unwrap();
        assert_eq!(crop_item.count, 1);
        // Features from 2025 and earlier must NOT be flagged when targeting 2025
        assert!(!codes_25.contains(&"color_management_v2"));
        assert!(!codes_25.contains(&"enhance_speech"));
        assert!(!codes_25.contains(&"modern_captions_track"));
        assert!(!codes_25.contains(&"essential_graphics"));
        assert!(!codes_25.contains(&"lumetri_color"));

        // Downgrading 2026 -> CC 2014 (v27): flags everything down to Lumetri Color
        let p14 = preview_prproj_downgrade_xml(rich_v45_xml, Some(27)).expect("preview v27");
        let codes_14: Vec<&str> = p14.items.iter().map(|i| i.code.as_str()).collect();
        assert!(codes_14.contains(&"color_management_v2"));
        assert!(codes_14.contains(&"enhance_speech"));
        assert!(codes_14.contains(&"text_based_editing_transcripts"));
        assert!(codes_14.contains(&"modern_captions_track"));
        assert!(codes_14.contains(&"essential_graphics"));
        assert!(codes_14.contains(&"lumetri_color"));
        assert!(p14.loss_count >= 7);
        assert!(p14.partial_count >= 2);
        assert_eq!(p14.auto_handled_count, 1);
    }

    #[test]
    fn downgrade_ignores_comments_cdata_and_rejects_zero_or_nested_dst() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
    <!-- <Project ObjectID="1" Version="45" /> -->
    <Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
        <Note><![CDATA[<Project ObjectID="1" Version="45"> > ]]></Note>
    </Project>
    <VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
        <Name>Opacity</Name>
        <ParameterID>1</ParameterID>
    </VideoComponentParam>
</PremiereData>"#;
        assert!(downgrade_prproj_xml(xml, Some(0)).is_err());
        let res = downgrade_prproj_xml(xml, Some(43)).expect("downgrade with comment & cdata");
        assert_eq!(res.target_version, 43);
        assert!(res.xml.contains("<![CDATA[<Project ObjectID=\"1\" Version=\"45\"> > ]]>"));

        // Nested dst_dir inside src_dir must fail WITHOUT creating subdirectories inside src_dir.
        let src = std::env::temp_dir().join("aagedal_prod_nested_dst_test");
        let _ = fs::remove_dir_all(&src);
        fs::create_dir_all(&src).unwrap();
        let prodset_json = r#"{"mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#;
        fs::write(src.join("Show.prodset"), prodset_json).unwrap();
        let nested_dst = src.join("sub_should_not_exist").join("out");
        assert!(downgrade_production_dir(&src, &nested_dst, Some(43)).is_err());
        assert!(!src.join("sub_should_not_exist").exists());
        let _ = fs::remove_dir_all(&src);
    }

    #[test]
    fn downgrade_supports_reordered_project_attrs_and_unicode_tags() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
    <Project ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" ObjectID="1" Version="45">
        <Node><Properties><ÆØÅ_Prop>ok</ÆØÅ_Prop></Properties></Node>
    </Project>
    <VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
        <Node><Properties><Café>1</Café></Properties></Node>
        <Name>Opacity</Name>
        <ParameterID>1</ParameterID>
    </VideoComponentParam>
</PremiereData>"#;
        let res = downgrade_prproj_xml(xml, Some(43)).expect("downgrade reordered attrs + unicode");
        assert_eq!(res.target_version, 43);
        assert!(res.xml.contains("Version=\"43\""));
        assert!(res.xml.contains("<Café>1</Café>"));
    }
}
