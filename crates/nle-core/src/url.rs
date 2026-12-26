/// Decode percent-encoded octets (`%XX`) in a URL path segment.
pub fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(a), Some(b)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((a << 4) | b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Percent-encode a filesystem path for use inside an RFC 3986 `file://` URL.
pub fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 16);
    for (idx, &b) in path.as_bytes().iter().enumerate() {
        let is_drive_colon = b == b':' && idx == 1 && path.as_bytes()[0].is_ascii_alphabetic();
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'/'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b'@'
            )
            || is_drive_colon
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Decode a `file://` URL into a local filesystem path (returning trimmed non-URL paths verbatim).
pub fn file_url_to_path(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let rest = if trimmed.starts_with("file://localhost/") {
        &trimmed["file://localhost".len()..]
    } else if trimmed == "file://localhost" {
        ""
    } else if let Some(s) = trimmed.strip_prefix("file://") {
        s
    } else {
        return trimmed.to_string();
    };

    let decoded = percent_decode_path(rest);
    // Windows drive letter path: `/C:/Users/...` -> `C:/Users/...`
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        decoded[1..].to_string()
    } else {
        decoded
    }
}

/// Encode a local filesystem path into an RFC 3986 `file://` URL.
pub fn path_to_file_url(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("file://") {
        return trimmed.to_string();
    }
    let norm = trimmed.replace('\\', "/");
    let encoded = percent_encode_path(&norm);
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
