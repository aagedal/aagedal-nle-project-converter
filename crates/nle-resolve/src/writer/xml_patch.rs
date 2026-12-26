pub(super) fn path_key(path: &str, fallback_name: &str) -> String {
    let raw = if path.is_empty() { fallback_name } else { path };
    raw.replace('\\', "/").to_ascii_lowercase()
}

pub(super) fn replace_first_child_in_tag(
    xml: &str,
    container_tag: &str,
    child_tag: &str,
    new_inner: &str,
) -> String {
    let Some((_, container_open_end, _)) = find_open_tag(xml, container_tag, 0) else {
        return xml.to_string();
    };
    let Some((_, open_end, close_start, _)) = find_paired_tag(xml, child_tag, container_open_end)
    else {
        return xml.to_string();
    };
    let mut out = String::with_capacity(xml.len() - (close_start - open_end) + new_inner.len());
    out.push_str(&xml[..open_end]);
    out.push_str(new_inner);
    out.push_str(&xml[close_start..]);
    out
}

pub(super) fn find_first_hex_fields_blob_after_tag(xml: &str, container_tag: &str) -> Option<(usize, usize)> {
    let (_, container_open_end, _) = find_open_tag(xml, container_tag, 0)?;
    let (_, open_end, close_start, _) = find_paired_tag(xml, "FieldsBlob", container_open_end)?;
    if open_end < close_start
        && xml[open_end..close_start]
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        Some((open_end, close_start))
    } else {
        None
    }
}

pub(super) fn find_immediate_mp_clip_fields_blob(xml: &str) -> Option<(usize, usize)> {
    let v = find_open_tag(xml, "Sm2MpVideoClip", 0);
    let a = find_open_tag(xml, "Sm2MpAudioClip", 0);
    let (_, open_end, _) = match (v, a) {
        (Some(v), Some(a)) => {
            if v.0 <= a.0 {
                v
            } else {
                a
            }
        }
        (Some(v), None) => v,
        (None, Some(a)) => a,
        (None, None) => return None,
    };
    let after_ws = open_end + (xml[open_end..].len() - xml[open_end..].trim_start().len());
    if !xml[after_ws..].starts_with("<FieldsBlob>") {
        return None;
    }
    let val_start = after_ws + "<FieldsBlob>".len();
    let val_end = val_start + xml[val_start..].find("</FieldsBlob>")?;
    if val_start < val_end
        && xml[val_start..val_end]
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        Some((val_start, val_end))
    } else {
        None
    }
}

pub(super) fn strip_mp_clip_elements(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find("<Element>") {
        let start = pos + rel;
        let after_open = start + "<Element>".len();
        let ws_len = xml[after_open..].len() - xml[after_open..].trim_start().len();
        let inner_start = after_open + ws_len;
        let matched_tag = ["Sm2MpVideoClip", "Sm2MpAudioClip", "Sm2MpTimelineClip"]
            .iter()
            .copied()
            .find(|tag| {
                xml[inner_start..]
                    .strip_prefix('<')
                    .and_then(|s| s.strip_prefix(tag))
                    .is_some_and(|rest| {
                        matches!(
                            rest.as_bytes().first().copied(),
                            Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
                        )
                    })
            });
        if let Some(tag) = matched_tag {
            let close_tag = format!("</{tag}>");
            if let Some(close_rel) = xml[inner_start..].find(&close_tag) {
                let after_close_tag = inner_start + close_rel + close_tag.len();
                let ws2_len =
                    xml[after_close_tag..].len() - xml[after_close_tag..].trim_start().len();
                let end_elem_start = after_close_tag + ws2_len;
                if xml[end_elem_start..].starts_with("</Element>") {
                    out.push_str(&xml[pos..start]);
                    pos = end_elem_start + "</Element>".len();
                    continue;
                }
            }
        }
        out.push_str(&xml[pos..after_open]);
        pos = after_open;
    }
    out.push_str(&xml[pos..]);
    out
}

/// Find the next opening tag `<{tag}...>` starting at or after `from`.
/// Returns `(tag_start, open_end_exclusive, is_self_closing)`.
pub(super) fn find_open_tag(xml: &str, tag: &str, from: usize) -> Option<(usize, usize, bool)> {
    let bytes = xml.as_bytes();
    let tag_bytes = tag.as_bytes();
    let mut pos = from;
    while let Some(rel) = xml[pos..].find('<') {
        let start = pos + rel;
        let name_start = start + 1;
        let name_end = name_start + tag_bytes.len();
        if name_end <= bytes.len() && &bytes[name_start..name_end] == tag_bytes {
            let next = bytes.get(name_end).copied();
            if matches!(next, Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'))
                && let Some(gt_rel) = xml[name_end..].find('>')
            {
                let gt_pos = name_end + gt_rel;
                let before_gt = xml[name_end..gt_pos].trim_end();
                let is_self_closing = before_gt.ends_with('/');
                return Some((start, gt_pos + 1, is_self_closing));
            }
        }
        pos = start + 1;
    }
    None
}

/// Find the first paired `<{tag}...>...</{tag}>` element.
/// Returns `(start, open_end, close_start, close_end)`.
pub(super) fn find_paired_tag(xml: &str, tag: &str, from: usize) -> Option<(usize, usize, usize, usize)> {
    let close_pat = format!("</{tag}>");
    let mut pos = from;
    while let Some((start, open_end, is_self_closing)) = find_open_tag(xml, tag, pos) {
        if is_self_closing {
            pos = open_end;
            continue;
        }
        let close_rel = xml[open_end..].find(&close_pat)?;
        let close_start = open_end + close_rel;
        let close_end = close_start + close_pat.len();
        return Some((start, open_end, close_start, close_end));
    }
    None
}

/// Find the first self-closing `<{tag}.../>` element.
pub(super) fn find_self_closing_tag(xml: &str, tag: &str, from: usize) -> Option<(usize, usize)> {
    let mut pos = from;
    while let Some((start, open_end, is_self_closing)) = find_open_tag(xml, tag, pos) {
        if is_self_closing {
            return Some((start, open_end));
        }
        pos = open_end;
    }
    None
}

pub(super) fn extract_elements_by_tag(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some((start, _, _, close_end)) = find_paired_tag(xml, tag, pos) {
        out.push(xml[start..close_end].to_string());
        pos = close_end;
    }
    out
}

pub(super) fn extract_tag_inner(xml: &str, tag: &str) -> Option<String> {
    let (_, open_end, close_start, _) = find_paired_tag(xml, tag, 0)?;
    Some(xml[open_end..close_start].to_string())
}

pub(super) fn extract_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let (start, open_end, _) = find_open_tag(xml, tag, 0)?;
    let header = &xml[start..open_end];
    let needle = format!("{attr}=\"");
    let attr_pos = header.find(&needle)?;
    let val_start = attr_pos + needle.len();
    let val_end = val_start + header[val_start..].find('"')?;
    Some(header[val_start..val_end].to_string())
}

pub(super) fn replace_root_db_id(xml: &str, new_id: &str) -> String {
    let needle = "DbId=\"";
    if let Some(attr_pos) = xml.find(needle) {
        let val_start = attr_pos + needle.len();
        if let Some(rel_end) = xml[val_start..].find('"') {
            let val_end = val_start + rel_end;
            let mut out = String::with_capacity(xml.len() + new_id.len());
            out.push_str(&xml[..val_start]);
            out.push_str(new_id);
            out.push_str(&xml[val_end..]);
            return out;
        }
    }
    xml.to_string()
}

pub(super) fn replace_attr_first(xml: &str, tag: &str, attr: &str, new_val: &str) -> String {
    let Some((start, open_end, _)) = find_open_tag(xml, tag, 0) else {
        return xml.to_string();
    };
    let header = &xml[start..open_end];
    let needle = format!("{attr}=\"");
    if let Some(attr_rel) = header.find(&needle) {
        let val_start = start + attr_rel + needle.len();
        if let Some(rel_end) = xml[val_start..open_end].find('"') {
            let val_end = val_start + rel_end;
            let mut out = String::with_capacity(xml.len() + new_val.len());
            out.push_str(&xml[..val_start]);
            out.push_str(new_val);
            out.push_str(&xml[val_end..]);
            return out;
        }
    }
    xml.to_string()
}

enum EarliestTagMatch {
    Paired(usize, usize, usize, usize),
    SelfClosing(usize, usize),
}

fn find_earliest_tag(xml: &str, tag: &str) -> Option<EarliestTagMatch> {
    let paired = find_paired_tag(xml, tag, 0);
    let self_closing = find_self_closing_tag(xml, tag, 0);
    match (paired, self_closing) {
        (Some(p), Some(s)) => {
            if s.0 < p.0 {
                Some(EarliestTagMatch::SelfClosing(s.0, s.1))
            } else {
                Some(EarliestTagMatch::Paired(p.0, p.1, p.2, p.3))
            }
        }
        (Some(p), None) => Some(EarliestTagMatch::Paired(p.0, p.1, p.2, p.3)),
        (None, Some(s)) => Some(EarliestTagMatch::SelfClosing(s.0, s.1)),
        (None, None) => None,
    }
}

pub(super) fn set_child_text(xml: &str, tag: &str, value: &str) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(start, _, _, close_end)) => {
            let mut out = String::with_capacity(xml.len() + value.len());
            out.push_str(&xml[..start]);
            out.push('<');
            out.push_str(tag);
            out.push('>');
            out.push_str(value);
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
            out.push_str(&xml[close_end..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len() + value.len() + tag.len() + 3);
            out.push_str(&xml[..start]);
            out.push('<');
            out.push_str(tag);
            out.push('>');
            out.push_str(value);
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
            out.push_str(&xml[open_end..]);
            out
        }
        None => xml.to_string(),
    }
}

pub(super) fn set_tag_inner(xml: &str, tag: &str, inner: &str) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(_, open_end, close_start, _)) => {
            let mut out = String::with_capacity(xml.len() + inner.len());
            out.push_str(&xml[..open_end]);
            out.push_str(inner);
            out.push_str(&xml[close_start..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len() + inner.len() + tag.len() + 3);
            out.push_str(&xml[..start]);
            out.push('<');
            out.push_str(tag);
            out.push('>');
            out.push_str(inner);
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
            out.push_str(&xml[open_end..]);
            out
        }
        None => xml.to_string(),
    }
}

pub(super) fn replace_or_insert_block(
    xml: &str,
    tag: &str,
    replacement: &str,
    closing_parent: &str,
) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(start, _, _, close_end)) => {
            let mut out = String::with_capacity(xml.len() + replacement.len());
            out.push_str(&xml[..start]);
            out.push_str(replacement);
            out.push_str(&xml[close_end..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len() + replacement.len());
            out.push_str(&xml[..start]);
            out.push_str(replacement);
            out.push_str(&xml[open_end..]);
            out
        }
        None => {
            if let Some(pos) = xml.rfind(closing_parent) {
                let mut out = String::with_capacity(xml.len() + replacement.len());
                out.push_str(&xml[..pos]);
                out.push_str(replacement);
                out.push_str(&xml[pos..]);
                out
            } else {
                xml.to_string()
            }
        }
    }
}

pub(super) fn remove_tag_block(xml: &str, tag: &str) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(start, _, _, close_end)) => {
            let mut out = String::with_capacity(xml.len());
            out.push_str(&xml[..start]);
            out.push_str(&xml[close_end..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len());
            out.push_str(&xml[..start]);
            out.push_str(&xml[open_end..]);
            out
        }
        None => xml.to_string(),
    }
}

