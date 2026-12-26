use crate::{NleError, NleResult};
use std::borrow::Cow;

const MAX_XML_NESTING_DEPTH: usize = 256;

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
