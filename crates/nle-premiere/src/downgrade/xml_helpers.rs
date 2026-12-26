use super::{
    DowngradedPrprojXml, LUMETRI_COLOR_SELECTOR_CLASS_ID, MAX_PRPROJ_XML_BYTES,
    PrprojDowngradeReport, format_premiere_version, needs_field_reinsertion,
    newest_known_project_version, previous_premiere_release,
};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use nle_core::{NleError, NleResult};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

// ── Root `<Project ObjectID="1" ... Version="N">` scanning ─────────────

pub(super) fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Locate the byte range of the decimal digits inside an attribute `attr="(\d+)"`
/// (with a word boundary before `attr`) inside a single opening XML tag slice.
pub(super) fn find_numeric_attr_value_span(tag: &str, attr_name: &str) -> Option<(usize, usize)> {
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
pub(super) fn find_attr_value<'a>(tag: &'a str, attr_name: &str) -> Option<&'a str> {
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
pub(super) fn find_tag_end(xml: &str, lt: usize) -> Option<usize> {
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
pub(super) fn find_outside_comment_or_cdata(xml: &str, from: usize, needle: &str) -> Option<usize> {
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
pub(super) fn find_project_version_spans(xml: &str) -> Vec<(usize, usize)> {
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

pub(super) fn set_project_version(xml: &str, version: u32) -> NleResult<String> {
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
pub(super) enum MiniNode {
    Text(String),
    Element(MiniElement),
}

#[derive(Debug, Clone)]
pub(super) struct MiniElement {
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

pub(super) fn extract_open_tag_name(tok: &str) -> Option<&str> {
    let inner = tok.strip_prefix('<')?;
    let end = inner
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(inner.len());
    if end == 0 { None } else { Some(&inner[..end]) }
}

pub(super) fn parse_mini_xml(s: &str) -> NleResult<Vec<MiniNode>> {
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

pub(super) fn required_fields_for_tag(tag: &str) -> Option<&'static [&'static str]> {
    match tag {
        "VideoComponentParam" => Some(&["LowerBound", "UpperBound"]),
        _ => None,
    }
}

pub(super) fn default_value_for_field(tag: &str, class_id: &str, field: &str) -> Option<&'static str> {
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
pub(super) fn rebuild_element(el: &mut MiniElement, stats: &mut BTreeMap<String, usize>) -> usize {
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
pub(super) fn reconstruct_positional_classes(xml: &str) -> NleResult<(String, BTreeMap<String, usize>)> {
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

pub(super) fn verify_downgraded_xml(xml: &str, want_version: u32, reinserted: bool) -> NleResult<()> {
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
pub(super) enum ResolveTargetError {
    NotOlder { target: u32, source: u32 },
    Other(NleError),
}

pub(super) fn resolve_target_version(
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

pub(super) fn read_maybe_gzip_bounded(path: &Path, max_bytes: usize, label: &str) -> NleResult<Vec<u8>> {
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

pub(super) fn write_downgraded_prproj_xml(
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

pub(super) fn write_file_checked(dst: &Path, data: &[u8], overwrite: bool) -> NleResult<()> {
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
