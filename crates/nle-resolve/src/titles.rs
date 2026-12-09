use crate::binary::{
    ProtoField, ProtoValue, decode_keyed_fields, decode_protobuf, decode_wrapper_hex,
    encode_keyed_fields, encode_protobuf, encode_utf16be, encode_utf16le, encode_wrapper_hex,
    hex_decode, hex_encode,
};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use nle_core::{TextAlignment, TextStyle, TitleData, TitleKind};
use std::io::Write;

const MAX_TITLE_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

// ── Qt qCompress / qUncompress helpers ──────────────────────────────────────

fn quncompress(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < 6 {
        return None;
    }
    let expected = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
    if expected > MAX_TITLE_DECOMPRESSED_BYTES {
        return None;
    }
    let mut dec = ZlibDecoder::new(&raw[4..]);
    nle_core::read_to_end_bounded(&mut dec, MAX_TITLE_DECOMPRESSED_BYTES, "Qt qUncompress blob")
        .ok()
}

fn qcompress(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    let _ = enc.write_all(data);
    let compressed = enc.finish().unwrap_or_default();
    let mut out = Vec::with_capacity(4 + compressed.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&compressed);
    out
}

fn decode_utf16le(bytes: &[u8]) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    String::from_utf16(&units).ok()
}

fn read_u32le(buf: &[u8], off: usize) -> Option<u32> {
    let s = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_f32le(buf: &[u8], off: usize) -> Option<f32> {
    let s = buf.get(off..off + 4)?;
    Some(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Read a Resolve Basic Title UTF-16LE string prefixed by `u32le(byte_len + 4)`.
fn read_rich_utf16le_str(buf: &[u8], off: &mut usize) -> Option<String> {
    let total = read_u32le(buf, *off)? as usize;
    if total < 4 {
        return None;
    }
    let str_bytes = total - 4;
    let start = *off + 4;
    let end = start.checked_add(str_bytes)?;
    if end > buf.len() || !str_bytes.is_multiple_of(2) {
        return None;
    }
    let s = decode_utf16le(&buf[start..end])?;
    *off = end;
    Some(s)
}

fn write_rich_utf16le_str(s: &str, out: &mut Vec<u8>) {
    let utf16 = encode_utf16le(s);
    out.extend_from_slice(&((utf16.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(&utf16);
}

fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 6 && h.is_ascii() {
        let r = u8::from_str_radix(&h[0..2], 16).ok()?;
        let g = u8::from_str_radix(&h[2..4], 16).ok()?;
        let b = u8::from_str_radix(&h[4..6], 16).ok()?;
        Some([r, g, b])
    } else {
        None
    }
}

fn format_hex_color(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

// ── 1. Basic Title (`Rich`) Filter 48 Param 15 ──────────────────────────────

/// Decode Resolve 21.2 Basic Title (`Sm2TiGenerator` `PrettyType="Rich"`) from Filter 48 Param 15
/// (`k.f8` binary payload).
pub fn decode_rich_title_blob(blob: &[u8]) -> Option<TitleData> {
    // Verified layout on Resolve Studio 21.2:
    //   [0..4]   u32le total_len
    //   [4..8]   0b b1 00 00
    //   [8..12]  0a 00 00 00
    //   [12..18] "ba`" UTF-16LE
    //   [18..33] fixed header (15 bytes)
    //   [33..37] u32le text_block_len
    //   [37..]   rich UTF-16LE text, 6-byte trailer, style_block_len, font, f32le size, style, 3-byte flags, #rrggbb
    if blob.len() < 45 {
        return None;
    }
    let mut off = 37usize;
    let text = read_rich_utf16le_str(blob, &mut off)?;
    let mut style = TextStyle::default();

    // Advance past 6-byte separator (02 00 00 00 01 00) + 4-byte style_block_len
    if let Some(style_start) = off.checked_add(10)
        && style_start + 8 <= blob.len()
    {
        let mut soff = style_start;
        if let Some(font_family) = read_rich_utf16le_str(blob, &mut soff) {
            if !font_family.is_empty() {
                style.font_family = Some(font_family);
            }
            if let Some(size) = read_f32le(blob, soff)
                && size.is_finite()
                && size > 1.0
                && size < 2000.0
            {
                style.font_size = Some(size as f64);
                soff += 4;
                if let Some(font_style) = read_rich_utf16le_str(blob, &mut soff) {
                    if !font_style.is_empty() {
                        style.font_style = Some(font_style);
                    }
                    // Skip 3-byte flags (04 3f 00) before hex color
                    if let Some(coff) = soff.checked_add(3) {
                        let mut cpos = coff;
                        if let Some(color_str) = read_rich_utf16le_str(blob, &mut cpos)
                            && let Some(rgb) = parse_hex_color(&color_str)
                        {
                            style.color_rgb = Some(rgb);
                        }
                    }
                }
            }
        }
    }

    Some(TitleData {
        text: text.replace("\r\n", "\n").replace('\r', "\n"),
        kind: TitleKind::Basic,
        style,
    })
}

fn encode_rich_title_blob(title: &TitleData) -> Vec<u8> {
    let font_family = title.style.font_family.as_deref().unwrap_or("Open Sans");
    let font_style = title.style.font_style.as_deref().unwrap_or("Semibold");
    let font_size = title
        .style
        .font_size
        .filter(|v| v.is_finite())
        .unwrap_or(96.0)
        .clamp(8.0, 1000.0) as f32;
    let color_hex = format_hex_color(title.style.color_rgb.unwrap_or([255, 255, 255]));

    let mut style_block = Vec::new();
    // Placeholder for style_block_len
    style_block.extend_from_slice(&0u32.to_le_bytes());
    write_rich_utf16le_str(font_family, &mut style_block);
    style_block.extend_from_slice(&font_size.to_le_bytes());
    write_rich_utf16le_str(font_style, &mut style_block);
    style_block.extend_from_slice(&[0x04, 0x3f, 0x00]);
    write_rich_utf16le_str(&color_hex, &mut style_block);
    style_block.extend_from_slice(&[0xe8, 0xf7, 0x1e, 0x03]);
    let style_len = style_block.len() as u32;
    style_block[0..4].copy_from_slice(&style_len.to_le_bytes());

    let mut text_block = Vec::new();
    text_block.extend_from_slice(&0u32.to_le_bytes());
    write_rich_utf16le_str(&title.text, &mut text_block);
    text_block.extend_from_slice(&[0x02, 0x00, 0x00, 0x00, 0x01, 0x00]);
    let text_len = text_block.len() as u32;
    text_block[0..4].copy_from_slice(&text_len.to_le_bytes());

    let mut out = Vec::with_capacity(33 + text_block.len() + style_block.len());
    out.extend_from_slice(&0u32.to_le_bytes()); // total_len placeholder
    out.extend_from_slice(&[
        0x0b, 0xb1, 0x00, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x62, 0x00, 0x61, 0x00, 0x60, 0x00, 0x0f,
        0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x38, 0x04, 0x00,
    ]);
    out.extend_from_slice(&text_block);
    out.extend_from_slice(&style_block);
    let total_len = out.len() as u32;
    out[0..4].copy_from_slice(&total_len.to_le_bytes());
    out
}

/// Encode Resolve Filter 48 (Basic Title `Rich`) protobuf message bytes to include in `EffectFiltersBA`.
pub fn encode_rich_title_filter_bytes(title: &TitleData) -> Vec<u8> {
    let val_blob = encode_rich_title_blob(title);
    let default_title = TitleData {
        text: "Basic Title".to_string(),
        kind: TitleKind::Basic,
        style: TextStyle {
            font_family: Some("Open Sans".to_string()),
            font_style: Some("Semibold".to_string()),
            font_size: Some(96.0),
            color_rgb: Some([255, 255, 255]),
            ..Default::default()
        },
    };
    let def_blob = encode_rich_title_blob(&default_title);

    let wrap_curve = |blob: Vec<u8>| {
        let kf = encode_protobuf(&[ProtoField::bytes(8, blob)]);
        encode_protobuf(&[ProtoField::bytes(1, kf)])
    };

    let param15 = encode_protobuf(&[
        ProtoField::varint(1, 15),
        ProtoField::bytes(3, wrap_curve(val_blob)),
        ProtoField::bytes(4, wrap_curve(def_blob)),
    ]);

    encode_protobuf(&[
        ProtoField::varint(1, 48),
        ProtoField::varint(3, 0),
        ProtoField::varint(7, 0),
        ProtoField::bytes(9, Vec::new()),
        ProtoField::bytes(9, param15),
    ])
}

// ── 2. Fusion `Text+` & Styled Subtitle Track (`CompositionBA`) ─────────────

fn extract_textplus_tool_block(lua: &str) -> Option<&str> {
    let needle = "TextPlus {";
    let bytes = lua.as_bytes();
    let mut search_from = 0usize;
    let mut first_block: Option<&str> = None;
    while let Some(rel) = lua[search_from..].find(needle) {
        let pos = search_from + rel;
        let boundary_ok = pos == 0
            || (!bytes[pos - 1].is_ascii_alphanumeric() && bytes[pos - 1] != b'_');
        search_from = pos + needle.len();
        if !boundary_ok {
            continue;
        }
        let body_start = search_from;
        let mut i = body_start;
        let mut depth = 1usize;
        let mut quote: Option<u8> = None;
        let mut escaped = false;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == q {
                    quote = None;
                }
            } else {
                match b {
                    b'"' | b'\'' => quote = Some(b),
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            let block = &lua[body_start..i];
                            if block.contains("StyledText") {
                                return Some(block);
                            }
                            if first_block.is_none() {
                                first_block = Some(block);
                            }
                            search_from = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
    }
    first_block
}

fn find_lua_input_block<'a>(lua: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key} = Input {{");
    let mut search_from = 0usize;
    let body_start = loop {
        let rel = lua[search_from..].find(&needle)?;
        let pos = search_from + rel;
        let boundary_ok = pos == 0
            || !lua.as_bytes()[pos - 1].is_ascii_alphanumeric()
                && lua.as_bytes()[pos - 1] != b'_';
        if boundary_ok {
            break pos + needle.len();
        }
        search_from = pos + 1;
    };

    let bytes = lua.as_bytes();
    let mut i = body_start;
    let mut depth = 1usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&lua[body_start..i]);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn extract_lua_input_string(lua: &str, key: &str) -> Option<String> {
    let block = find_lua_input_block(lua, key)?;
    let vpos = block.find("Value = \"")?;
    let s = &block[vpos + "Value = \"".len()..];
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => break,
            },
            other => out.push(other),
        }
    }
    None
}

fn extract_lua_input_number(lua: &str, key: &str) -> Option<f64> {
    let block = find_lua_input_block(lua, key)?;
    let vpos = block.find("Value = ")?;
    let mut after = block[vpos + "Value = ".len()..].trim_start();
    if let Some(stripped) = after.strip_prefix("Number { Value = ") {
        after = stripped.trim_start();
    }
    let end = after
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E'))
        .unwrap_or(after.len());
    after[..end].parse::<f64>().ok().filter(|v| v.is_finite())
}

fn extract_lua_input_pair(lua: &str, key: &str) -> Option<(f64, f64)> {
    let block = find_lua_input_block(lua, key)?;
    let vpos = block.find("Value = {")?;
    let after = &block[vpos + "Value = {".len()..];
    let close = after.find('}')?;
    let inner = &after[..close];
    let mut parts = inner.split(',');
    let x = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    let y = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some((x, y))
}

fn extract_lua_template_id(header: &str) -> Option<String> {
    let needle = "TEMPLATE_ID = \"";
    let pos = header.find(needle)?;
    let rest = &header[pos + needle.len()..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn escape_lua_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\{:03}", c as u32));
            }
            other => out.push(other),
        }
    }
    out
}

/// Decode a Resolve `Sm2TiCompositionTable/CompositionBA` hex blob (Fusion `Text+` title or
/// styled Subtitle Track `<FusionCompHolderItems>` template).
pub fn decode_fusion_text_plus_composition(comp_ba_hex: &str) -> Option<TitleData> {
    let raw = hex_decode(comp_ba_hex).ok()?;
    let outer = quncompress(&raw)?;
    let entries = decode_keyed_fields(&outer).ok()?;
    let data = entries
        .into_iter()
        .find(|(k, _, _)| k == "0_data")
        .map(|(_, _, v)| v)?;

    // Split Lua header ("Composition { ..., Compressed = true, }\0") and inner zlib stream
    let marker_nul = b"Compressed = true, }\0";
    let marker = b"Compressed = true, }";
    let split_pos = data
        .windows(marker_nul.len())
        .position(|w| w == marker_nul)
        .or_else(|| data.windows(marker.len()).position(|w| w == marker));
    let (header_str, inner_lua) = if let Some(pos) = split_pos {
        let header = String::from_utf8_lossy(&data[..pos + marker.len()]).into_owned();
        let rest = &data[pos + marker.len()..];
        // Layout after marker: [0x00][u32le uncompressed_len][zlib bytes...]
        let inner = if rest.len() > 6 && rest[0] == 0 {
            let mut dec = ZlibDecoder::new(&rest[5..]);
            nle_core::read_to_string_bounded(
                &mut dec,
                MAX_TITLE_DECOMPRESSED_BYTES,
                "Fusion Text+ Lua composition",
            )
            .ok()?
        } else {
            return None;
        };
        (header, inner)
    } else {
        let full = String::from_utf8_lossy(&data).into_owned();
        (full.clone(), full)
    };

    let text_scope = extract_textplus_tool_block(&inner_lua).unwrap_or(&inner_lua);
    let text = extract_lua_input_string(text_scope, "StyledText")
        .or_else(|| extract_lua_input_string(&inner_lua, "StyledText"))
        .unwrap_or_default();
    let mut style = TextStyle {
        font_family: extract_lua_input_string(text_scope, "Font")
            .or_else(|| extract_lua_input_string(&inner_lua, "Font")),
        font_style: extract_lua_input_string(text_scope, "Style")
            .or_else(|| extract_lua_input_string(&inner_lua, "Style")),
        font_size: extract_lua_input_number(text_scope, "Size")
            .or_else(|| extract_lua_input_number(&inner_lua, "Size"))
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| (s * 1080.0 * 10.0).round() / 10.0),
        template_name: extract_lua_template_id(&header_str),
        ..Default::default()
    };

    let r1 = extract_lua_input_number(text_scope, "Red1");
    let g1 = extract_lua_input_number(text_scope, "Green1");
    let b1 = extract_lua_input_number(text_scope, "Blue1");
    if r1.is_some() || g1.is_some() || b1.is_some() {
        let to_u8 = |v: f64| {
            let safe = if v.is_finite() { v } else { 1.0 };
            (safe.clamp(0.0, 1.0) * 255.0).round() as u8
        };
        style.color_rgb = Some([
            to_u8(r1.unwrap_or(1.0)),
            to_u8(g1.unwrap_or(1.0)),
            to_u8(b1.unwrap_or(1.0)),
        ]);
    }

    if let Some((cx, cy)) = extract_lua_input_pair(text_scope, "Center")
        .filter(|(x, y)| x.is_finite() && y.is_finite())
    {
        style.position_x = Some(cx.clamp(0.0, 1.0));
        // Fusion Y=0 is bottom, Y=1 is top -> canonical Y=0 is top, Y=1 is bottom
        style.position_y = Some((1.0 - cy).clamp(0.0, 1.0));
    }

    if let Some(hj) = extract_lua_input_number(text_scope, "HorizontalJustificationNew")
        .filter(|v| v.is_finite())
    {
        style.alignment = match hj.round() as i32 {
            0 => TextAlignment::Left,
            2 => TextAlignment::Right,
            _ => TextAlignment::Center,
        };
    }

    // Fusion Text+ Shading Element 3 is Drop Shadow (Element 2 is Outline).
    // Accept Enabled3/Offset3 (canonical) as well as legacy Enabled2/Offset2 for compatibility.
    let enabled3 = extract_lua_input_number(text_scope, "Enabled3").filter(|v| v.is_finite());
    let enabled2 = extract_lua_input_number(text_scope, "Enabled2").filter(|v| v.is_finite());
    if enabled3.is_some_and(|v| v >= 0.5)
        || (enabled3.is_none() && extract_lua_input_pair(text_scope, "Offset3").is_some())
        || enabled2.is_some_and(|v| v >= 0.5)
        || (enabled2.is_none() && extract_lua_input_pair(text_scope, "Offset2").is_some())
    {
        style.shadow_enabled = true;
    }

    if extract_lua_input_number(text_scope, "Enabled4").is_some_and(|v| v.is_finite() && v >= 0.5)
    {
        style.background_enabled = true;
        let r4 = extract_lua_input_number(text_scope, "Red4");
        let g4 = extract_lua_input_number(text_scope, "Green4");
        let b4 = extract_lua_input_number(text_scope, "Blue4");
        if r4.is_some() || g4.is_some() || b4.is_some() {
            let to_u8 = |v: f64| {
                let safe = if v.is_finite() { v } else { 0.0 };
                (safe.clamp(0.0, 1.0) * 255.0).round() as u8
            };
            style.background_rgb = Some([
                to_u8(r4.unwrap_or(0.0)),
                to_u8(g4.unwrap_or(0.0)),
                to_u8(b4.unwrap_or(0.0)),
            ]);
        }
    }

    Some(TitleData {
        text: text.replace("\r\n", "\n").replace('\r', "\n"),
        kind: TitleKind::FusionTextPlus,
        style,
    })
}

/// Encode a `TitleData` (or subtitle track `TextStyle`) into a Resolve 21.2 `CompositionBA` hex blob.
pub fn encode_fusion_text_plus_composition(
    text: &str,
    style: &TextStyle,
    duration_frames: i64,
    width: u32,
    height: u32,
    fps: f64,
    template_id: &str,
) -> String {
    let global_end = (duration_frames.max(1) - 1).max(0);
    let w = width.max(1);
    let h = height.max(1);
    let guide_ratio = w as f64 / h as f64;
    let safe_fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        25.0
    };
    let font = style.font_family.as_deref().unwrap_or("Open Sans");
    let font_style = style.font_style.as_deref().unwrap_or("Semibold");
    let raw_font_size = style
        .font_size
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(96.0);
    let size = (raw_font_size / 1080.0).clamp(0.01, 0.5);
    let hj = match style.alignment {
        TextAlignment::Left => 0,
        TextAlignment::Center => 3,
        TextAlignment::Right => 2,
    };

    let mut inputs = format!(
        "GlobalOut = Input {{ Value = {global_end}, }}, Width = Input {{ Value = {w}, }}, Height = Input {{ Value = {h}, }}, UseFrameFormatSettings = Input {{ Value = 1, }}, StyledText = Input {{ Value = \"{}\", }}, Font = Input {{ Value = \"{}\", }}, Style = Input {{ Value = \"{}\", }}, Size = Input {{ Value = {size:.5}, }}, VerticalJustificationNew = Input {{ Value = 3, }}, HorizontalJustificationNew = Input {{ Value = {hj}, }}",
        escape_lua_string(text),
        escape_lua_string(font),
        escape_lua_string(font_style),
    );

    if let Some([r, g, b]) = style.color_rgb
        && (r != 255 || g != 255 || b != 255)
    {
        inputs.push_str(&format!(
            ", Red1 = Input {{ Value = {:.4}, }}, Green1 = Input {{ Value = {:.4}, }}, Blue1 = Input {{ Value = {:.4}, }}",
            r as f64 / 255.0,
            g as f64 / 255.0,
            b as f64 / 255.0,
        ));
    }

    if style.position_x.is_some() || style.position_y.is_some() {
        let cx = style
            .position_x
            .filter(|v| v.is_finite())
            .unwrap_or(0.5)
            .clamp(0.0, 1.0);
        let cy = (1.0 - style.position_y.filter(|v| v.is_finite()).unwrap_or(0.5)).clamp(0.0, 1.0);
        inputs.push_str(&format!(
            ", Center = Input {{ Value = {{ {cx:.4}, {cy:.4} }}, }}"
        ));
    }

    if style.shadow_enabled {
        // Fusion Text+ Shading Element 3 is Drop Shadow (Element 2 is Outline).
        inputs.push_str(", Enabled3 = Input { Value = 1, }, Red3 = Input { Value = 0, }, Green3 = Input { Value = 0, }, Blue3 = Input { Value = 0, }, Offset3 = Input { Value = { 0.005, -0.005 }, }");
    }

    if style.background_enabled {
        let [br, bg, bb] = style.background_rgb.unwrap_or([0, 0, 0]);
        inputs.push_str(&format!(
            ", Enabled4 = Input {{ Value = 1, }}, Red4 = Input {{ Value = {:.4}, }}, Green4 = Input {{ Value = {:.4}, }}, Blue4 = Input {{ Value = {:.4}, }}",
            br as f64 / 255.0,
            bg as f64 / 255.0,
            bb as f64 / 255.0,
        ));
    }

    let inner_lua = format!(
        "{{ Template = TextPlus {{ CtrlWZoom = false, Inputs = {{ {inputs} }}, ViewInfo = OperatorInfo {{ Pos = {{ 220, 49.5 }} }}, Version = 1 }}, MediaOut1 = MediaOut {{ Inputs = {{ Index = Input {{ Value = \"0\", }}, Input = Input {{ SourceOp = \"Template\", Source = \"Output\", }} }}, ViewInfo = OperatorInfo {{ Pos = {{ 440, 49.5 }} }}, }} }} "
    );

    let header_lua = format!(
        "Composition {{ CurrentTime = 0, RenderRange = {{ 0, {global_end} }}, GlobalRange = {{ 0, {global_end} }}, CurrentID = 3, HiQ = true, PlaybackUpdateMode = 0, StereoMode = false, Version = \"DaVinci Resolve Studio 21.2.0.0006\", SavedOutputs = 0, HeldTools = 0, DisabledTools = 0, LockedTools = 0, AudioOffset = 0, Resumable = true, OutputClips = {{ }}, CustomData = {{ TEMPLATE_ID = \"{}\" }}, Frames = {{ }}, Prefs = {{ Comp = {{ Interactive = {{ Proxy = {{ Scale = 1, }}, }}, Views = {{ View1 = {{ }}, }}, FrameFormat = {{ Rate = {safe_fps:.6}, GuideRatio = {guide_ratio:.14}, DepthFull = 3, DepthPreview = 3, DepthInteractive = 3, }}, Unsorted = {{ GlobalEnd = {global_end} }}, SpellCheck = {{ }}, }} }}, Compressed = true, }}",
        escape_lua_string(template_id),
    );

    let inner_bytes = inner_lua.as_bytes();
    let mut inner_enc = ZlibEncoder::new(Vec::new(), Compression::default());
    let _ = inner_enc.write_all(inner_bytes);
    let inner_zlib = inner_enc.finish().unwrap_or_default();

    let mut data_blob = Vec::with_capacity(header_lua.len() + 5 + inner_zlib.len());
    data_blob.extend_from_slice(header_lua.as_bytes());
    data_blob.push(0u8);
    data_blob.extend_from_slice(&(inner_bytes.len() as u32).to_le_bytes());
    data_blob.extend_from_slice(&inner_zlib);

    // Keyed-dict: count=1, 0_name="Composition 1", 0_mediaIdList=[] (QVariant::StringList = 11), 0_data=data_blob
    let entries = vec![
        ("count".to_string(), 2u32, 1i32.to_be_bytes().to_vec()),
        ("0_name".to_string(), 10u32, encode_utf16be("Composition 1")),
        ("0_mediaIdList".to_string(), 11u32, 0u32.to_be_bytes().to_vec()),
        ("0_data".to_string(), 12u32, data_blob),
    ];
    let outer = encode_keyed_fields(&entries);
    hex_encode(&qcompress(&outer))
}

/// Encode `FieldsBlob` for a Resolve `Fusion Title` `<Sm2TiVideoClip>`.
pub fn encode_fusion_title_fields_blob(display_name: &str, template_path: &str) -> String {
    let f1_f1 = encode_protobuf(&[
        ProtoField::bytes(4, display_name.as_bytes().to_vec()),
        ProtoField::bytes(9, template_path.as_bytes().to_vec()),
    ]);
    let f1 = encode_protobuf(&[ProtoField::bytes(1, f1_f1), ProtoField::varint(4, 1)]);
    let f2: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff,
    ];
    encode_wrapper_hex(&encode_protobuf(&[
        ProtoField::bytes(1, f1),
        ProtoField::bytes(2, f2),
    ]))
}

/// Encode `FieldsBlob` for a Resolve `Adjustment Clip` `<Sm2TiVideoClip>`.
pub fn encode_adjustment_clip_fields_blob() -> String {
    let f1 = encode_protobuf(&[ProtoField::varint(4, 1)]);
    let f2: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff,
    ];
    encode_wrapper_hex(&encode_protobuf(&[
        ProtoField::bytes(1, f1),
        ProtoField::bytes(2, f2),
    ]))
}

// ── 3. Subtitle Cue `FieldsBlob` ────────────────────────────────────────────

/// Decode subtitle cue text from Resolve's `<Sm2TiGenerator PrettyType="Subtitle">` `FieldsBlob`
/// (word tokens in `f1.f14`), falling back to `<Name>`.
pub fn decode_subtitle_fields_text(fields_blob_hex: &str) -> Option<String> {
    let raw = decode_wrapper_hex(fields_blob_hex).ok()?;
    let outer = decode_protobuf(&raw).ok()?;
    for f in outer {
        if f.number == 1
            && let ProtoValue::Bytes(inner) = f.value
            && let Ok(sub) = decode_protobuf(&inner)
        {
            let mut words = Vec::new();
            for sf in sub {
                if sf.number == 14
                    && let ProtoValue::Bytes(wb) = sf.value
                    && let Ok(ws) = String::from_utf8(wb)
                {
                    words.push(ws);
                }
            }
            if !words.is_empty() {
                let joined: String = words.concat();
                let cleaned = joined.replace("\r\n", "\n").replace('\r', "\n");
                let trimmed = cleaned.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

/// Encode a Resolve 21.2 subtitle cue `FieldsBlob` (`0x80` protobuf with proportional word
/// timestamps `f14`/`f15`/`f16` and cue start frame `f21`).
pub fn encode_subtitle_fields_blob(text: &str, abs_start_frame: i64, duration_frames: i64) -> String {
    let mut sub_fields: Vec<ProtoField> = Vec::new();
    sub_fields.push(ProtoField::varint(13, 0));

    let words: Vec<&str> = text.split_whitespace().collect();
    if !words.is_empty() {
        for w in &words {
            sub_fields.push(ProtoField::bytes(14, format!(" {w}").into_bytes()));
        }
        let start_tick = (abs_start_frame.max(0) as u64) * 2;
        let dur_ticks = (duration_frames.max(1) as u64) * 2;
        let n = words.len() as u64;
        for i in 0..n {
            let ws = start_tick + (dur_ticks * i) / n;
            sub_fields.push(ProtoField::varint(15, ws));
        }
        for i in 0..n {
            let we = start_tick + (dur_ticks * (i + 1)) / n;
            sub_fields.push(ProtoField::varint(16, we));
        }
    }
    sub_fields.push(ProtoField::varint(21, abs_start_frame.max(0) as u64));

    let f1 = encode_protobuf(&sub_fields);
    encode_wrapper_hex(&encode_protobuf(&[ProtoField::bytes(1, f1)]))
}

// ── 4. Edit-Page ResolveFX OFX Filter 50 Param 109 ──────────────────────────

/// Decode an Edit-page OpenFX plugin attached in `EffectFiltersBA` Filter `50`, Param `109`.
pub fn decode_edit_page_ofx_param(param_fields: &[ProtoField]) -> Option<nle_core::EffectInstance> {
    let mut ofx_payload: Option<&[u8]> = None;
    for pf in param_fields {
        if pf.number == 3
            && let ProtoValue::Bytes(f3_bytes) = &pf.value
            && let Ok(f3_fields) = decode_protobuf(f3_bytes)
        {
            for cf in f3_fields {
                if cf.number == 2
                    && let ProtoValue::Bytes(inner) = cf.value
                {
                    let Ok(of_fields) = decode_protobuf(&inner) else {
                        continue;
                    };
                    let mut plugin_id = String::new();
                    let mut parameters = Vec::new();
                    for of in of_fields {
                        match of.number {
                            2 => {
                                if let ProtoValue::Bytes(b) = of.value
                                    && let Ok(s) = String::from_utf8(b)
                                {
                                    plugin_id = s;
                                }
                            }
                            5 => {
                                if let ProtoValue::Bytes(pb) = of.value
                                    && let Ok(pentry) = decode_protobuf(&pb)
                                {
                                    let mut pname = String::new();
                                    let mut pval = String::new();
                                    for pe in pentry {
                                        match pe.number {
                                            1 => {
                                                if let ProtoValue::Bytes(nb) = pe.value
                                                    && let Ok(ns) = String::from_utf8(nb)
                                                {
                                                    pname = ns;
                                                }
                                            }
                                            2 => {
                                                if let ProtoValue::Bytes(vb) = pe.value
                                                    && let Ok(vfields) = decode_protobuf(&vb)
                                                {
                                                    for vf in vfields {
                                                        match (vf.number, vf.value) {
                                                            (1, ProtoValue::Varint(v)) => {
                                                                pval = v.to_string();
                                                                break;
                                                            }
                                                            (2, ProtoValue::Fixed64(arr)) => {
                                                                let f = f64::from_le_bytes(arr);
                                                                if f.is_finite() {
                                                                    pval = format!("{f:.4}");
                                                                }
                                                                break;
                                                            }
                                                            (3, ProtoValue::Varint(v)) => {
                                                                pval = if v != 0 {
                                                                    "true".to_string()
                                                                } else {
                                                                    "false".to_string()
                                                                };
                                                                break;
                                                            }
                                                            (5, ProtoValue::Bytes(sb)) => {
                                                                if let Ok(ss) =
                                                                    String::from_utf8(sb)
                                                                {
                                                                    pval = ss;
                                                                }
                                                                break;
                                                            }
                                                            (_, ProtoValue::Fixed32(arr)) => {
                                                                let f = f32::from_le_bytes(arr);
                                                                if f.is_finite() {
                                                                    pval = format!("{f:.4}");
                                                                }
                                                                break;
                                                            }
                                                            _ => {}
                                                        }
                                                    }
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                    if !pname.is_empty()
                                        && pname != "resolvefxVersion"
                                        && pname != "ResolveUseAlphaForTrackCompositing"
                                    {
                                        parameters.push(nle_core::EffectParameter {
                                            id: pname.clone(),
                                            name: pname,
                                            value: pval,
                                            is_animated: false,
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if !plugin_id.is_empty() {
                        let short = plugin_id
                            .rsplit('.')
                            .next()
                            .unwrap_or(&plugin_id)
                            .to_string();
                        return Some(nle_core::EffectInstance {
                            id: format!("resolve-edit-ofx-{short}"),
                            match_name: plugin_id,
                            display_name: short,
                            category: nle_core::EffectCategory::Plugin,
                            media_kind: nle_core::TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters,
                            masks: Vec::new(),
                        });
                    }
                }
            }
        }
    }
    let _ = ofx_payload.take();
    None
}

/// Decode Resolve 21.2 11-byte Qt `QColor` payload (`Filter 10 Param 6 f6`) into `SolidColorData`:
/// `[spec: u8 (1=RGB)][alpha: u16be][red: u16be][green: u16be][blue: u16be][pad: u16be]`.
pub fn decode_solid_color_qcolor(raw: &[u8]) -> Option<nle_core::SolidColorData> {
    if raw.len() < 9 || raw[0] != 1 {
        return None;
    }
    let a16 = u16::from_be_bytes([raw[1], raw[2]]);
    let r16 = u16::from_be_bytes([raw[3], raw[4]]);
    let g16 = u16::from_be_bytes([raw[5], raw[6]]);
    let b16 = u16::from_be_bytes([raw[7], raw[8]]);
    let to_u8 = |v: u16| ((v as f64 / 65535.0) * 255.0).round().clamp(0.0, 255.0) as u8;
    let alpha = (a16 as f64 / 65535.0).clamp(0.0, 1.0);
    Some(nle_core::SolidColorData {
        color_rgb: [to_u8(r16), to_u8(g16), to_u8(b16)],
        alpha,
    })
}

/// Encode `SolidColorData` into Resolve 21.2 `EffectFiltersBA` Filter `10` (Solid Color) bytes
/// (`Param 6` carrying the 11-byte Qt `QColor` struct).
pub fn encode_solid_color_filter_bytes(color: nle_core::SolidColorData) -> Vec<u8> {
    let to_u16 = |c: u8| ((c as u16) << 8) | (c as u16);
    let alpha = if color.alpha.is_finite() {
        color.alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let a16 = (alpha * 65535.0).round().clamp(0.0, 65535.0) as u16;
    let [r, g, b] = color.color_rgb;
    let mut qcolor = Vec::with_capacity(11);
    qcolor.push(1u8); // QColor::Rgb
    qcolor.extend_from_slice(&a16.to_be_bytes());
    qcolor.extend_from_slice(&to_u16(r).to_be_bytes());
    qcolor.extend_from_slice(&to_u16(g).to_be_bytes());
    qcolor.extend_from_slice(&to_u16(b).to_be_bytes());
    qcolor.extend_from_slice(&0u16.to_be_bytes());

    let kf = encode_protobuf(&[ProtoField::bytes(6, qcolor)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    let param6 = encode_protobuf(&[ProtoField::varint(1, 6), ProtoField::bytes(3, curve)]);
    encode_protobuf(&[
        ProtoField::varint(1, 10),
        ProtoField::varint(3, 0),
        ProtoField::varint(7, 0),
        ProtoField::bytes(9, Vec::new()),
        ProtoField::bytes(9, param6),
    ])
}

/// Extract `(display_name, template_path)` from a Resolve 21.2 Fusion Title `<FieldsBlob>`
/// (`f1.f1.f4` = display name e.g. `"Rotating 3D Text"`, `f1.f1.f9` = template path).
pub fn decode_fusion_title_template_name(fields_blob_hex: &str) -> Option<(String, Option<String>)> {
    let raw = crate::binary::decode_wrapper_hex(fields_blob_hex).ok()?;
    let outer = decode_protobuf(&raw).ok()?;
    let mut name: Option<String> = None;
    let mut path: Option<String> = None;
    for f in outer {
        if f.number == 1
            && let ProtoValue::Bytes(f1) = f.value
            && let Ok(inner) = decode_protobuf(&f1)
        {
            for sf in inner {
                if sf.number == 1
                    && let ProtoValue::Bytes(f11) = sf.value
                    && let Ok(sub) = decode_protobuf(&f11)
                {
                    for ssf in sub {
                        if let ProtoValue::Bytes(b) = ssf.value
                            && let Ok(s) = std::str::from_utf8(&b)
                        {
                            let trimmed = s.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            match ssf.number {
                                4 => name = Some(trimmed.to_string()),
                                9 => path = Some(trimmed.to_string()),
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }
    let display = name.or_else(|| {
        path.as_deref()
            .and_then(|p| p.rsplit('/').next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })?;
    Some((display, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_title_roundtrip() {
        let title = TitleData {
            text: "Basic Title Text\nLine 2 æøå".into(),
            kind: TitleKind::Basic,
            style: TextStyle {
                font_family: Some("Open Sans".into()),
                font_style: Some("Bold".into()),
                font_size: Some(72.0),
                color_rgb: Some([255, 220, 40]),
                ..Default::default()
            },
        };
        let blob = encode_rich_title_blob(&title);
        let decoded = decode_rich_title_blob(&blob).expect("decode rich title");
        assert_eq!(decoded.text, title.text);
        assert_eq!(decoded.style.font_family.as_deref(), Some("Open Sans"));
        assert_eq!(decoded.style.font_style.as_deref(), Some("Bold"));
        assert!((decoded.style.font_size.unwrap() - 72.0).abs() < 0.01);
        assert_eq!(decoded.style.color_rgb, Some([255, 220, 40]));
    }

    #[test]
    fn fusion_text_plus_roundtrip() {
        let style = TextStyle {
            font_family: Some("Open Sans".into()),
            font_style: Some("Bold".into()),
            font_size: Some(54.0),
            color_rgb: Some([255, 255, 64]),
            alignment: TextAlignment::Left,
            position_x: Some(0.5),
            position_y: Some(0.89),
            shadow_enabled: true,
            background_enabled: false,
            template_name: Some("Text+".into()),
            ..Default::default()
        };
        let hex = encode_fusion_text_plus_composition(
            "Hello \"Fusion\"\nLine 2 æøå",
            &style,
            250,
            1920,
            1080,
            50.0,
            "Text+",
        );
        let decoded = decode_fusion_text_plus_composition(&hex).expect("decode text+");
        assert_eq!(decoded.kind, TitleKind::FusionTextPlus);
        assert_eq!(decoded.text, "Hello \"Fusion\"\nLine 2 æøå");
        assert_eq!(decoded.style.font_family.as_deref(), Some("Open Sans"));
        assert_eq!(decoded.style.font_style.as_deref(), Some("Bold"));
        assert!((decoded.style.font_size.unwrap() - 54.0).abs() < 0.2);
        assert_eq!(decoded.style.color_rgb, Some([255, 255, 64]));
        assert_eq!(decoded.style.alignment, TextAlignment::Left);
        assert!((decoded.style.position_y.unwrap() - 0.89).abs() < 0.01);
        assert!(decoded.style.shadow_enabled);
    }

    #[test]
    fn subtitle_fields_blob_roundtrip() {
        let hex = encode_subtitle_fields_blob("Kjører på med sitt.", 180046, 48);
        let decoded = decode_subtitle_fields_text(&hex).expect("decode subtitle text");
        assert_eq!(decoded, "Kjører på med sitt.");
    }

    #[test]
    fn lua_input_extractors_stay_bounded_to_target_input_block() {
        let lua = r#"Inputs = {
            Size = Input { SourceOp = "AnimSize", Source = "Value", },
            Red1 = Input { Value = 0.75, },
            StyledText = Input { Value = "Has } brace and Value = 999", },
            Green1 = Input { Value = 0.25, },
        }"#;
        // Size has no literal Value inside its block; must NOT bleed into Red1's Value = 0.75
        assert_eq!(extract_lua_input_number(lua, "Size"), None);
        assert_eq!(extract_lua_input_number(lua, "Red1"), Some(0.75));
        assert_eq!(
            extract_lua_input_string(lua, "StyledText").as_deref(),
            Some("Has } brace and Value = 999")
        );
        assert_eq!(extract_lua_input_number(lua, "Green1"), Some(0.25));
    }

    #[test]
    fn parse_hex_color_rejects_multibyte_utf8_without_panicking() {
        // 6-byte UTF-8 strings whose byte indices 2/4 land mid-character must return None, not panic.
        assert_eq!(parse_hex_color("你好"), None);
        assert_eq!(parse_hex_color("#a😀b"), None);
        assert_eq!(parse_hex_color("#ff8040"), Some([255, 128, 64]));
    }
}
