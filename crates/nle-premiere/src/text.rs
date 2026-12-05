use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use nle_core::{TextAlignment, TextStyle};

const ADOBE_TEXT_MAGIC: u32 = 0x1122_3344;

/// Default Essential Graphics paragraph text box dimensions (in sequence pixels) written into
/// Premiere Pro 2026 `TextDocument` fields 2 & 3 for non-caption titles.
pub const PREMIERE_TITLE_BOX_W: f64 = 1028.0;
pub const PREMIERE_TITLE_BOX_H: f64 = 603.0;

/// Compute a deterministic Premiere Pro 2026 `BinaryHash` UUID for a raw binary payload.
///
/// Premiere Pro 2026's XML loader requires `BinaryHash="..."` on `Encoding="base64"` elements
/// (`FormattedTextData`, `CaptionDataTemplateStyle`, `ArbVideoComponentParam/StartKeyframeValue`,
/// `PremiereFilterPrivateData`) and encodes `(raw.len() + 12)` as a big-endian `u32` in the
/// trailing 4 bytes of the 16-byte UUID.
pub fn premiere_binary_hash(raw: &[u8]) -> String {
    // Two independent 64-bit FNV-1a passes with distinct initial offsets & finalizers to produce
    // 12 deterministic digest bytes, followed by big-endian `(raw.len() + 12) as u32`.
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4 ^ (raw.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for (i, &b) in raw.iter().enumerate() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 ^= (b as u64) ^ ((i as u64).wrapping_mul(0x517c_c1b7_2722_0a95));
        h2 = h2.wrapping_mul(0x0000_0100_0000_01b3).rotate_left(7);
    }
    h1 ^= h1 >> 33;
    h1 = h1.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h1 ^= h1 >> 33;
    h2 ^= h2 >> 33;
    h2 = h2.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h2 ^= h2 >> 33;

    let mut bytes = [0u8; 16];
    bytes[0..8].copy_from_slice(&h1.to_be_bytes());
    bytes[8..12].copy_from_slice(&h2.to_be_bytes()[0..4]);
    let trailer = (raw.len() as u32).saturating_add(12);
    bytes[12..16].copy_from_slice(&trailer.to_be_bytes());

    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
    )
}

/// Compute a Premiere Pro 2026 `BinaryHash` UUID from an already base64-encoded payload.
pub fn premiere_binary_hash_b64(b64: &str) -> String {
    let compact: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    match BASE64.decode(&compact) {
        Ok(raw) => premiere_binary_hash(&raw),
        Err(_) => premiere_binary_hash(compact.as_bytes()),
    }
}

// ── FlatBuffer low-level readers ────────────────────────────────────────────

fn read_u16le(buf: &[u8], off: usize) -> Option<u16> {
    let end = off.checked_add(2)?;
    let s = buf.get(off..end)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32le(buf: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let s = buf.get(off..end)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_i32le(buf: &[u8], off: usize) -> Option<i32> {
    let end = off.checked_add(4)?;
    let s = buf.get(off..end)?;
    Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_f32le(buf: &[u8], off: usize) -> Option<f32> {
    let end = off.checked_add(4)?;
    let s = buf.get(off..end)?;
    Some(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64le(buf: &[u8], off: usize) -> Option<u64> {
    let end = off.checked_add(8)?;
    let s = buf.get(off..end)?;
    Some(u64::from_le_bytes(s.try_into().ok()?))
}

fn fb_field_pos(buf: &[u8], table_off: usize, field_idx: usize) -> Option<usize> {
    let vrel = read_i32le(buf, table_off)?;
    let voff = isize::try_from(table_off).ok()?.checked_sub(vrel as isize)?;
    if voff < 0 {
        return None;
    }
    let voff = voff as usize;
    let vsize = read_u16le(buf, voff)? as usize;
    let slot_off = field_idx.checked_mul(2)?.checked_add(4)?;
    if slot_off.checked_add(2)? > vsize {
        return None;
    }
    let foff = read_u16le(buf, voff.checked_add(slot_off)?)? as usize;
    if foff == 0 {
        return None;
    }
    let abs = table_off.checked_add(foff)?;
    (abs < buf.len()).then_some(abs)
}

fn fb_follow_offset(buf: &[u8], pos: usize) -> Option<usize> {
    let rel = read_u32le(buf, pos)? as usize;
    if rel < 4 {
        return None;
    }
    let tgt = pos.checked_add(rel)?;
    (tgt < buf.len()).then_some(tgt)
}

fn fb_read_string(buf: &[u8], str_off: usize) -> Option<String> {
    let len = read_u32le(buf, str_off)? as usize;
    let start = str_off.checked_add(4)?;
    let end = start.checked_add(len)?;
    if end > buf.len() {
        return None;
    }
    String::from_utf8(buf[start..end].to_vec()).ok()
}

fn fb_read_rgb_table(buf: &[u8], table_off: usize) -> Option<[u8; 3]> {
    let r = fb_field_pos(buf, table_off, 0).and_then(|p| buf.get(p).copied());
    let g = fb_field_pos(buf, table_off, 1).and_then(|p| buf.get(p).copied());
    let b = fb_field_pos(buf, table_off, 2).and_then(|p| buf.get(p).copied());
    if r.is_some() || g.is_some() || b.is_some() {
        Some([r.unwrap_or(0), g.unwrap_or(0), b.unwrap_or(0)])
    } else {
        None
    }
}

/// Decode Premiere Pro 2026's base64-encoded Adobe `FormattedText` FlatBuffer blob
/// (used identically by `CaptionDataTemplateStyle`, `Block/FormattedTextData`, and
/// `AE.ADBE Text` `Source Text` `ArbVideoComponentParam`).
///
/// Returns `(canonical_text_with_lf, TextStyle)`.
pub fn decode_premiere_formatted_text_b64(b64: &str) -> Option<(String, TextStyle)> {
    let compact: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return None;
    }
    let raw = BASE64.decode(&compact).ok()?;
    decode_premiere_formatted_text(&raw)
}

/// Decoded Premiere Pro 2026 `FormattedText` FlatBuffer payload, including optional paragraph
/// text box dimensions `(box_w, box_h)` from `TextDocument` fields 2 and 3.
pub struct DecodedPremiereText {
    pub text: String,
    pub style: TextStyle,
    pub box_dims: Option<(f64, f64)>,
}

pub fn decode_premiere_formatted_text(raw: &[u8]) -> Option<(String, TextStyle)> {
    decode_premiere_formatted_text_with_box(raw).map(|d| (d.text, d.style))
}

/// Like [`decode_premiere_formatted_text`], also returning the optional paragraph text box
/// dimensions `(box_w, box_h)` from `TextDocument` fields 2 and 3 (present on Essential Graphics
/// area/paragraph text layers).
pub fn decode_premiere_formatted_text_with_box(raw: &[u8]) -> Option<DecodedPremiereText> {
    if raw.len() < 20 {
        return None;
    }
    let _plen = read_u64le(raw, 0)?;
    let magic = read_u32le(raw, 8)?;
    if magic != ADOBE_TEXT_MAGIC {
        return None;
    }
    let fb = &raw[12..];
    let root_off = read_u32le(fb, 0)? as usize;
    let doc_ptr = fb_field_pos(fb, root_off, 0)?;
    let doc_off = fb_follow_offset(fb, doc_ptr)?;

    let box_dims = match (
        fb_field_pos(fb, doc_off, 2).and_then(|p| read_f32le(fb, p)),
        fb_field_pos(fb, doc_off, 3).and_then(|p| read_f32le(fb, p)),
    ) {
        (Some(bw), Some(bh)) if bw.is_finite() && bh.is_finite() && bw > 1.0 && bh > 1.0 => {
            Some((bw as f64, bh as f64))
        }
        _ => None,
    };

    // Field 1: Font family string vector
    let mut fonts: Vec<String> = Vec::new();
    if let Some(f1_pos) = fb_field_pos(fb, doc_off, 1)
        && let Some(vec_off) = fb_follow_offset(fb, f1_pos)
        && let Some(count) = read_u32le(fb, vec_off)
    {
        for i in 0..(count as usize).min(64) {
            let Some(epos) = vec_off.checked_add(4).and_then(|v| v.checked_add(i * 4)) else {
                break;
            };
            if let Some(soff) = fb_follow_offset(fb, epos)
                && let Some(s) = fb_read_string(fb, soff)
            {
                fonts.push(s);
            }
        }
    }

    let mut style = TextStyle::default();
    if let Some(primary_font) = fonts.first()
        && !primary_font.is_empty()
    {
        style.font_family = Some(primary_font.clone());
    }

    // Field 0: TextRun table vector
    let mut full_text = String::new();
    if let Some(f0_pos) = fb_field_pos(fb, doc_off, 0)
        && let Some(vec_off) = fb_follow_offset(fb, f0_pos)
        && let Some(count) = read_u32le(fb, vec_off)
    {
        for i in 0..(count as usize).min(256) {
            let Some(epos) = vec_off.checked_add(4).and_then(|v| v.checked_add(i * 4)) else {
                break;
            };
            let Some(run_off) = fb_follow_offset(fb, epos) else {
                continue;
            };
            if let Some(tpos) = fb_field_pos(fb, run_off, 0)
                && let Some(soff) = fb_follow_offset(fb, tpos)
                && let Some(s) = fb_read_string(fb, soff)
            {
                full_text.push_str(&s);
            }
            if style.font_size.is_none()
                && let Some(spos) = fb_field_pos(fb, run_off, 1)
                && let Some(st_off) = fb_follow_offset(fb, spos)
            {
                if let Some(font_idx_pos) = fb_field_pos(fb, st_off, 0)
                    && let Some(fidx) = read_u32le(fb, font_idx_pos)
                    && let Some(fname) = fonts.get(fidx as usize)
                {
                    style.font_family = Some(fname.clone());
                }
                if let Some(sz_pos) = fb_field_pos(fb, st_off, 1)
                    && let Some(sz) = read_f32le(fb, sz_pos)
                    && sz.is_finite()
                    && sz > 1.0
                    && sz < 2000.0
                {
                    style.font_size = Some(((sz as f64) * 10.0).round() / 10.0);
                }
                if let Some(cpos) = fb_field_pos(fb, st_off, 21)
                    && let Some(ctbl) = fb_follow_offset(fb, cpos)
                    && let Some(rgb) = fb_read_rgb_table(fb, ctbl)
                {
                    style.color_rgb = Some(rgb);
                }
            }
        }
    }

    // Field 4: Horizontal alignment (0=Left, 1=Right, 2=Center)
    if let Some(p4) = fb_field_pos(fb, doc_off, 4)
        && let Some(align) = read_u32le(fb, p4)
    {
        style.alignment = match align {
            0 => TextAlignment::Left,
            1 => TextAlignment::Right,
            _ => TextAlignment::Center,
        };
    }

    // Field 9: Vertical text flag
    if let Some(p9) = fb_field_pos(fb, doc_off, 9)
        && fb.get(p9).copied().unwrap_or(0) != 0
    {
        style.vertical_text = true;
    }

    // Field 11: Shadow enabled
    if let Some(p11) = fb_field_pos(fb, doc_off, 11)
        && fb.get(p11).copied().unwrap_or(0) != 0
    {
        style.shadow_enabled = true;
    }

    // Field 18: Background box enabled + Field 17 RGB
    if let Some(p18) = fb_field_pos(fb, doc_off, 18)
        && fb.get(p18).copied().unwrap_or(0) != 0
    {
        style.background_enabled = true;
        if let Some(p17) = fb_field_pos(fb, doc_off, 17)
            && let Some(ctbl) = fb_follow_offset(fb, p17)
            && let Some(rgb) = fb_read_rgb_table(fb, ctbl)
        {
            style.background_rgb = Some(rgb);
        }
    }

    // Premiere uses `\r` for multi-line breaks in FormattedTextData
    let normalized = full_text.replace("\r\n", "\n").replace('\r', "\n");
    Some(DecodedPremiereText {
        text: normalized,
        style,
        box_dims,
    })
}

// ── Bottom-up FlatBufferBuilder matching Premiere Pro 2026's exact wire layout ──

struct FlatBufferBuilder {
    buf: Vec<u8>,
    head: usize,
    min_align: usize,
    /// Offsets (from end of buffer) of already-written vtables for deduplication.
    vtables: Vec<usize>,
    /// Current table's pending `(field_idx, offset_from_end)` entries.
    cur_fields: Vec<(usize, usize)>,
    table_end: usize,
}

impl FlatBufferBuilder {
    fn new() -> Self {
        let cap = 512;
        Self {
            buf: vec![0u8; cap],
            head: cap,
            min_align: 1,
            vtables: Vec::new(),
            cur_fields: Vec::new(),
            table_end: 0,
        }
    }

    /// Current offset measured backwards from the end of the buffer.
    fn offset(&self) -> usize {
        self.buf.len() - self.head
    }

    fn ensure_space(&mut self, needed: usize) {
        if self.head >= needed {
            return;
        }
        let old_len = self.buf.len();
        let used = old_len - self.head;
        let mut new_len = (old_len * 2).max(used + needed + 64);
        new_len = (new_len + 7) & !7;
        let mut next = vec![0u8; new_len];
        let new_head = new_len - used;
        next[new_head..].copy_from_slice(&self.buf[self.head..]);
        self.buf = next;
        self.head = new_head;
    }

    fn prep(&mut self, size: usize, additional: usize) {
        if size > self.min_align {
            self.min_align = size;
        }
        let align_size = ((!(self.offset() + additional)).wrapping_add(1)) & (size - 1);
        self.ensure_space(align_size + size + additional);
        self.head -= align_size;
        self.buf[self.head..self.head + align_size].fill(0);
    }

    fn place_bytes(&mut self, bytes: &[u8]) {
        self.ensure_space(bytes.len());
        self.head -= bytes.len();
        self.buf[self.head..self.head + bytes.len()].copy_from_slice(bytes);
    }

    fn push_u8(&mut self, v: u8) {
        self.prep(1, 0);
        self.place_bytes(&[v]);
    }

    fn push_u32(&mut self, v: u32) {
        self.prep(4, 0);
        self.place_bytes(&v.to_le_bytes());
    }

    fn push_f32(&mut self, v: f32) {
        self.push_u32(v.to_bits());
    }

    fn push_uoffset(&mut self, target_from_end: usize) {
        self.prep(4, 0);
        let rel = (self.offset() + 4 - target_from_end) as u32;
        self.place_bytes(&rel.to_le_bytes());
    }

    fn create_string(&mut self, s: &str) -> usize {
        let bytes = s.as_bytes();
        // Align so the u32 length prefix is 4-byte aligned.
        self.prep(4, bytes.len() + 1);
        self.place_bytes(&[0]); // NUL terminator
        self.place_bytes(bytes);
        self.push_u32(bytes.len() as u32);
        self.offset()
    }

    fn create_uoffset_vector(&mut self, targets: &[usize]) -> usize {
        self.prep(4, targets.len() * 4);
        for &t in targets.iter().rev() {
            self.push_uoffset(t);
        }
        self.push_u32(targets.len() as u32);
        self.offset()
    }

    fn start_table(&mut self) {
        self.cur_fields.clear();
        self.table_end = self.offset();
    }

    fn add_field_u8(&mut self, field_idx: usize, v: u8) {
        self.push_u8(v);
        self.cur_fields.push((field_idx, self.offset()));
    }

    fn add_field_u32(&mut self, field_idx: usize, v: u32) {
        self.push_u32(v);
        self.cur_fields.push((field_idx, self.offset()));
    }

    fn add_field_f32(&mut self, field_idx: usize, v: f32) {
        self.push_f32(v);
        self.cur_fields.push((field_idx, self.offset()));
    }

    fn add_field_uoffset(&mut self, field_idx: usize, target_from_end: usize) {
        self.push_uoffset(target_from_end);
        self.cur_fields.push((field_idx, self.offset()));
    }

    fn end_table(&mut self, min_fields: usize) -> usize {
        // Reserve 4-byte aligned soffset slot at start of table.
        self.prep(4, 0);
        self.place_bytes(&[0, 0, 0, 0]);
        let table_from_end = self.offset();
        let obj_size = (table_from_end - self.table_end) as u16;

        let max_idx = self
            .cur_fields
            .iter()
            .map(|&(idx, _)| idx + 1)
            .max()
            .unwrap_or(0);
        let num_fields = max_idx.max(min_fields);
        let vsize = (4 + num_fields * 2) as u16;

        let mut vtable = Vec::with_capacity(vsize as usize);
        vtable.extend_from_slice(&vsize.to_le_bytes());
        vtable.extend_from_slice(&obj_size.to_le_bytes());
        let mut slots = vec![0u16; num_fields];
        for &(idx, f_from_end) in &self.cur_fields {
            slots[idx] = (table_from_end - f_from_end) as u16;
        }
        for s in slots {
            vtable.extend_from_slice(&s.to_le_bytes());
        }

        // Deduplicate against previously written vtables (matching flatbuffers::FlatBufferBuilder).
        let mut existing_vt: Option<usize> = None;
        for &vt_from_end in &self.vtables {
            let start = self.buf.len() - vt_from_end;
            if start + vtable.len() <= self.buf.len()
                && self.buf[start..start + vtable.len()] == vtable[..]
            {
                existing_vt = Some(vt_from_end);
                break;
            }
        }

        let vt_from_end = if let Some(found) = existing_vt {
            found
        } else {
            self.prep(2, vtable.len().saturating_sub(2));
            self.place_bytes(&vtable);
            let off = self.offset();
            self.vtables.push(off);
            off
        };

        let soffset = (vt_from_end as i32) - (table_from_end as i32);
        let table_pos = self.buf.len() - table_from_end;
        self.buf[table_pos..table_pos + 4].copy_from_slice(&soffset.to_le_bytes());
        self.cur_fields.clear();
        table_from_end
    }

    fn write_empty_table(&mut self) -> usize {
        self.start_table();
        self.end_table(0)
    }

    fn write_rgb_table(&mut self, rgb: [u8; 3]) -> usize {
        self.start_table();
        self.add_field_u8(2, rgb[2]);
        self.add_field_u8(1, rgb[1]);
        self.add_field_u8(0, rgb[0]);
        self.end_table(3)
    }

    fn finish(mut self, root_from_end: usize) -> Vec<u8> {
        let align = self.min_align.max(4);
        self.prep(align, 4);
        self.push_uoffset(root_from_end);
        self.buf[self.head..].to_vec()
    }
}

/// Encode `(text, style, is_caption)` into Premiere Pro 2026's Adobe `FormattedText` FlatBuffer
/// binary payload (`[u64le fb_len][0x11223344][FlatBuffer]`).
pub fn encode_premiere_formatted_text(text: &str, style: &TextStyle, is_caption: bool) -> Vec<u8> {
    let mut b = FlatBufferBuilder::new();

    // 1. Run[0].text string (Premiere uses `\r` for multi-line breaks)
    let premiere_text = text.replace("\r\n", "\r").replace('\n', "\r");
    let run_str = b.create_string(&premiere_text);

    // 2. RunStyle subtables: fill RGB (f21) & stroke RGB (f23)
    let fill_tbl = match style.color_rgb {
        Some(rgb) if rgb != [255, 255, 255] => b.write_rgb_table(rgb),
        _ => b.write_empty_table(),
    };
    let stroke_tbl = b.write_empty_table();

    // 3. RunStyle table (25-field vtable matching Premiere Pro 2026)
    let font_size = style
        .font_size
        .filter(|v| v.is_finite())
        .unwrap_or(if is_caption { 48.0 } else { 96.0 })
        .clamp(8.0, 1000.0) as f32;
    b.start_table();
    b.add_field_f32(1, font_size);
    b.add_field_f32(6, 4.0);
    b.add_field_uoffset(21, fill_tbl);
    b.add_field_uoffset(23, stroke_tbl);
    b.add_field_u32(24, 2);
    let style_tbl = b.end_table(25);

    // 4. TextRun table (f0 = text string, f1 = RunStyle) + runs vector
    b.start_table();
    b.add_field_uoffset(1, style_tbl);
    b.add_field_uoffset(0, run_str);
    let run0 = b.end_table(2);
    let runs_vec = b.create_uoffset_vector(&[run0]);

    // 5. Fonts vector (default to Helvetica, universally present on macOS & Windows)
    let font_name = style
        .font_family
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("Helvetica");
    let font0_str = b.create_string(font_name);
    let fonts_vec = b.create_uoffset_vector(&[font0_str]);

    // 6. TextDocument subtables (shadow RGB f10, background RGB f17, empty f40)
    let align_code: u32 = match style.alignment {
        TextAlignment::Left => 0,
        TextAlignment::Right => 1,
        TextAlignment::Center => 2,
    };
    let vert_align: u32 = if is_caption { 2 } else { 1 };
    let has_shadow = style.shadow_enabled || is_caption;
    let has_bg = style.background_enabled;

    let shadow_rgb_tbl = has_shadow.then(|| b.write_rgb_table([0, 0, 0]));
    let bg_rgb_tbl =
        has_bg.then(|| b.write_rgb_table(style.background_rgb.unwrap_or([29, 29, 29])));
    let f40_tbl = b.write_empty_table();

    // 7. TextDocument table (45-field vtable matching Premiere Pro 2026)
    b.start_table();
    if !is_caption {
        b.add_field_f32(2, PREMIERE_TITLE_BOX_W as f32);
        b.add_field_f32(3, PREMIERE_TITLE_BOX_H as f32);
    }
    b.add_field_u32(4, align_code);
    b.add_field_u32(5, vert_align);
    if style.vertical_text {
        b.add_field_u8(9, 1);
    }
    if let Some(sh_tbl) = shadow_rgb_tbl {
        b.add_field_uoffset(10, sh_tbl);
        b.add_field_u8(11, 1);
        b.add_field_f32(12, 100.0);
        b.add_field_f32(14, 3.0);
        b.add_field_f32(15, 6.0);
        b.add_field_f32(16, 12.0);
    }
    if let Some(bg_tbl) = bg_rgb_tbl {
        b.add_field_uoffset(17, bg_tbl);
        b.add_field_u8(18, 1);
        b.add_field_f32(19, 100.0);
        if !is_caption {
            b.add_field_f32(20, 26.976_744);
            b.add_field_u8(26, 1);
            b.add_field_f32(34, 13.953_488);
        }
    }
    b.add_field_u8(43, 0);
    b.add_field_uoffset(0, runs_vec);
    b.add_field_uoffset(1, fonts_vec);
    if is_caption {
        b.add_field_u8(38, 1);
    }
    b.add_field_uoffset(40, f40_tbl);
    b.add_field_u8(44, 1);
    let doc_tbl = b.end_table(45);

    // 8. Root table (1-field vtable: f0 -> TextDocument)
    b.start_table();
    b.add_field_uoffset(0, doc_tbl);
    let root_tbl = b.end_table(1);

    let fb = b.finish(root_tbl);

    // Wrap with Adobe header: [u64le fb_len][0x11223344: u32le][fb]
    let fb_len = fb.len();
    let mut out = Vec::with_capacity(12 + fb_len);
    out.extend_from_slice(&(fb_len as u64).to_le_bytes());
    out.extend_from_slice(&ADOBE_TEXT_MAGIC.to_le_bytes());
    out.extend_from_slice(&fb);
    out
}

pub fn encode_premiere_formatted_text_b64(
    text: &str,
    style: &TextStyle,
    is_caption: bool,
) -> String {
    let raw = encode_premiere_formatted_text(text, style, is_caption);
    BASE64.encode(&raw)
}

pub fn encode_premiere_formatted_text_b64_with_hash(
    text: &str,
    style: &TextStyle,
    is_caption: bool,
) -> (String, String) {
    let raw = encode_premiere_formatted_text(text, style, is_caption);
    let bh = premiere_binary_hash(&raw);
    (BASE64.encode(&raw), bh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_hash_encodes_length_plus_12_and_is_deterministic() {
        let h_zero = premiere_binary_hash(&[0u8]);
        assert_eq!(h_zero.len(), 36);
        assert!(h_zero.ends_with("0000000d"), "expected len+12=13 trailer, got {h_zero}");
        assert_eq!(h_zero, premiere_binary_hash_b64("AA=="));

        let raw = encode_premiere_formatted_text("Okay", &TextStyle::default(), true);
        let h1 = premiere_binary_hash(&raw);
        let h2 = premiere_binary_hash(&raw);
        assert_eq!(h1, h2);
        let expected_trailer = format!("{:08x}", raw.len() + 12);
        assert!(h1.ends_with(&expected_trailer), "got {h1}, expected *{expected_trailer}");

        let raw2 = encode_premiere_formatted_text("Other", &TextStyle::default(), true);
        assert_ne!(h1, premiere_binary_hash(&raw2));
    }

    #[test]
    fn formatted_text_flatbuffer_roundtrip_caption_and_title() {
        let cap_style = TextStyle {
            font_family: Some("Open Sans".into()),
            font_size: Some(48.0),
            color_rgb: Some([255, 255, 64]),
            alignment: TextAlignment::Center,
            shadow_enabled: true,
            ..Default::default()
        };
        let b64 = encode_premiere_formatted_text_b64(
            "Gøy, men det funker ikke.\nLinje to æøå",
            &cap_style,
            true,
        );
        let (txt, st) = decode_premiere_formatted_text_b64(&b64).expect("decode caption fb");
        assert_eq!(txt, "Gøy, men det funker ikke.\nLinje to æøå");
        assert_eq!(st.font_family.as_deref(), Some("Open Sans"));
        assert!((st.font_size.unwrap() - 48.0).abs() < 0.1);
        assert_eq!(st.color_rgb, Some([255, 255, 64]));
        assert_eq!(st.alignment, TextAlignment::Center);
        assert!(st.shadow_enabled);

        let title_style = TextStyle {
            font_family: Some("Monaco".into()),
            font_size: Some(120.0),
            alignment: TextAlignment::Left,
            vertical_text: true,
            background_enabled: true,
            background_rgb: Some([29, 29, 29]),
            ..Default::default()
        };
        let tb64 = encode_premiere_formatted_text_b64("Vertical Title", &title_style, false);
        let (ttxt, tst) = decode_premiere_formatted_text_b64(&tb64).expect("decode title fb");
        assert_eq!(ttxt, "Vertical Title");
        assert_eq!(tst.font_family.as_deref(), Some("Monaco"));
        assert!((tst.font_size.unwrap() - 120.0).abs() < 0.1);
        assert_eq!(tst.alignment, TextAlignment::Left);
        assert!(tst.vertical_text);
        assert!(tst.background_enabled);
        assert_eq!(tst.background_rgb, Some([29, 29, 29]));
    }
}
