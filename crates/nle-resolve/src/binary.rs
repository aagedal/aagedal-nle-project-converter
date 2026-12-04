use nle_core::{NleError, NleResult};
use std::collections::BTreeMap;

/// Encode bytes as lowercase hex string.
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

/// Decode a hex string into bytes.
pub fn hex_decode(s: &str) -> NleResult<Vec<u8>> {
    let trimmed = s.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err(NleError::InvalidFormat(
            "Odd-length hex string in Resolve blob".into(),
        ));
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    let bytes = trimmed.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = from_hex_digit(bytes[i])?;
        let lo = from_hex_digit(bytes[i + 1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn from_hex_digit(b: u8) -> NleResult<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(NleError::InvalidFormat(format!(
            "Invalid hex char: {}",
            b as char
        ))),
    }
}

pub fn encode_utf16be(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_be_bytes());
    }
    out
}

pub fn encode_utf16le(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

pub fn decode_utf16be(bytes: &[u8]) -> NleResult<String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(NleError::InvalidFormat("Odd-length UTF-16BE slice".into()));
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16(&units)
        .map_err(|e| NleError::InvalidFormat(format!("Invalid UTF-16BE string: {e}")))
}

// ── Protobuf wire-level helpers ────────────────────────────────────────

pub fn read_varint(data: &[u8], pos: &mut usize) -> NleResult<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    loop {
        if *pos >= data.len() {
            return Err(NleError::InvalidFormat("Truncated protobuf varint".into()));
        }
        let b = data[*pos];
        *pos += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if b < 0x80 {
            return Ok(val);
        }
        shift += 7;
        if shift >= 70 {
            return Err(NleError::InvalidFormat("Oversized protobuf varint".into()));
        }
    }
}

pub fn write_varint(mut val: u64, out: &mut Vec<u8>) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

#[derive(Debug, Clone)]
pub enum ProtoValue {
    Varint(u64),
    Fixed64([u8; 8]),
    Bytes(Vec<u8>),
    Fixed32([u8; 4]),
}

#[derive(Debug, Clone)]
pub struct ProtoField {
    pub number: u32,
    pub value: ProtoValue,
}

impl ProtoField {
    pub fn varint(number: u32, v: u64) -> Self {
        Self {
            number,
            value: ProtoValue::Varint(v),
        }
    }
    pub fn bytes(number: u32, b: Vec<u8>) -> Self {
        Self {
            number,
            value: ProtoValue::Bytes(b),
        }
    }
    pub fn f64_le(number: u32, v: f64) -> Self {
        Self {
            number,
            value: ProtoValue::Fixed64(v.to_le_bytes()),
        }
    }
    pub fn f32_le(number: u32, v: f32) -> Self {
        Self {
            number,
            value: ProtoValue::Fixed32(v.to_le_bytes()),
        }
    }
}

pub fn decode_protobuf(data: &[u8]) -> NleResult<Vec<ProtoField>> {
    let mut fields = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let key = read_varint(data, &mut pos)?;
        let number = (key >> 3) as u32;
        let wire = (key & 7) as u8;
        let value = match wire {
            0 => ProtoValue::Varint(read_varint(data, &mut pos)?),
            1 => {
                let end = pos
                    .checked_add(8)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| NleError::InvalidFormat("Truncated protobuf fixed64".into()))?;
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&data[pos..end]);
                pos = end;
                ProtoValue::Fixed64(arr)
            }
            2 => {
                let raw_len = read_varint(data, &mut pos)?;
                let len = usize::try_from(raw_len)
                    .map_err(|_| NleError::InvalidFormat("Oversized protobuf length".into()))?;
                let end = pos
                    .checked_add(len)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| {
                        NleError::InvalidFormat("Truncated protobuf length-delimited field".into())
                    })?;
                let bytes = data[pos..end].to_vec();
                pos = end;
                ProtoValue::Bytes(bytes)
            }
            5 => {
                let end = pos
                    .checked_add(4)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| NleError::InvalidFormat("Truncated protobuf fixed32".into()))?;
                let mut arr = [0u8; 4];
                arr.copy_from_slice(&data[pos..end]);
                pos = end;
                ProtoValue::Fixed32(arr)
            }
            _ => {
                return Err(NleError::InvalidFormat(format!(
                    "Unsupported protobuf wire type {wire}"
                )));
            }
        };
        fields.push(ProtoField { number, value });
    }
    Ok(fields)
}

pub fn encode_protobuf(fields: &[ProtoField]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        let wire: u64 = match &f.value {
            ProtoValue::Varint(_) => 0,
            ProtoValue::Fixed64(_) => 1,
            ProtoValue::Bytes(_) => 2,
            ProtoValue::Fixed32(_) => 5,
        };
        write_varint(((f.number as u64) << 3) | wire, &mut out);
        match &f.value {
            ProtoValue::Varint(v) => write_varint(*v, &mut out),
            ProtoValue::Fixed64(arr) => out.extend_from_slice(arr),
            ProtoValue::Bytes(b) => {
                write_varint(b.len() as u64, &mut out);
                out.extend_from_slice(b);
            }
            ProtoValue::Fixed32(arr) => out.extend_from_slice(arr),
        }
    }
    out
}

const MAX_RESOLVE_BLOB_BYTES: usize = 64 * 1024 * 1024;

/// Unwrap Resolve's 9-byte envelope (`[version: u32be][len: u32be][flag][payload...]`).
/// Supports both `0x80` (uncompressed protobuf) and `0x81` (Resolve 21.2 zstd-compressed protobuf).
pub fn decode_wrapper_bytes(raw: &[u8]) -> NleResult<Vec<u8>> {
    if raw.len() < 9 {
        return Err(NleError::InvalidFormat(
            "Resolve blob envelope too short".into(),
        ));
    }
    match raw[8] {
        0x80 => Ok(raw[9..].to_vec()),
        0x81 => {
            let mut decoder = ruzstd::StreamingDecoder::new(&raw[9..])
                .map_err(|e| NleError::Archive(format!("Resolve 0x81 zstd init failed: {e}")))?;
            nle_core::read_to_end_bounded(
                &mut decoder,
                MAX_RESOLVE_BLOB_BYTES,
                "Resolve 0x81 zstd blob",
            )
        }
        flag => Err(NleError::InvalidFormat(format!(
            "Unsupported Resolve blob envelope flag 0x{flag:02x}"
        ))),
    }
}

/// Unwrap Resolve's hex-encoded 9-byte envelope (`0x80` raw or `0x81` zstd).
pub fn decode_wrapper_hex(hex: &str) -> NleResult<Vec<u8>> {
    let raw = hex_decode(hex)?;
    decode_wrapper_bytes(&raw)
}

/// Wrap bytes in a minimal RFC 8878-compliant Zstandard frame (raw uncompressed block(s)).
/// Decoded natively by both `libzstd` (DaVinci Resolve 21) and `ruzstd` (our reader).
pub fn encode_zstd_raw_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + payload.len());
    // RFC 8878 §3.1.1: Magic_Number (0xFD2FB528 LE)
    out.extend_from_slice(&[0x28, 0xB5, 0x2F, 0xFD]);
    // Frame_Header_Descriptor: FCS_Field_Size=2 (4-byte LE u32), Single_Segment_Flag=1
    out.push(0xA0);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    const MAX_BLOCK: usize = 128 * 1024;
    if payload.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00]); // Last_Block=1, Block_Type=0 (Raw), Size=0
    } else {
        let chunks: Vec<&[u8]> = payload.chunks(MAX_BLOCK).collect();
        for (idx, chunk) in chunks.iter().enumerate() {
            let last: u32 = if idx + 1 == chunks.len() { 1 } else { 0 };
            let hdr: u32 = last | ((chunk.len() as u32) << 3);
            out.push((hdr & 0xFF) as u8);
            out.push(((hdr >> 8) & 0xFF) as u8);
            out.push(((hdr >> 16) & 0xFF) as u8);
            out.extend_from_slice(chunk);
        }
    }
    out
}

/// Wrap raw protobuf bytes into Resolve's version-2 envelope bytes (`0x80` raw for small payloads
/// `< 80` bytes, `0x81` Zstandard frame for `>= 80` bytes — matching Resolve 21.2's native format).
pub fn encode_wrapper_bytes(payload: &[u8]) -> Vec<u8> {
    if payload.len() < 80 {
        let mut buf = Vec::with_capacity(9 + payload.len());
        buf.extend_from_slice(&2u32.to_be_bytes());
        buf.extend_from_slice(&((payload.len() + 1) as u32).to_be_bytes());
        buf.push(0x80);
        buf.extend_from_slice(payload);
        buf
    } else {
        let z = encode_zstd_raw_frame(payload);
        let mut buf = Vec::with_capacity(9 + z.len());
        buf.extend_from_slice(&2u32.to_be_bytes());
        buf.extend_from_slice(&((z.len() + 1) as u32).to_be_bytes());
        buf.push(0x81);
        buf.extend_from_slice(&z);
        buf
    }
}

/// Wrap raw protobuf bytes into Resolve's version-2 hex envelope.
pub fn encode_wrapper_hex(payload: &[u8]) -> String {
    hex_encode(&encode_wrapper_bytes(payload))
}

/// Unwrap Resolve's 1-byte flag-prefixed raw blob (`[0x80][protobuf]` or `[0x81][zstd]`),
/// used by `BtVideoInfo/Radiometry` and `Sm2TimeMap/KeyframesBA`.
pub fn decode_flag_prefixed_bytes(raw: &[u8]) -> NleResult<Vec<u8>> {
    if raw.is_empty() {
        return Err(NleError::InvalidFormat(
            "Resolve flag-prefixed blob is empty".into(),
        ));
    }
    match raw[0] {
        0x80 => Ok(raw[1..].to_vec()),
        0x81 => {
            let mut decoder = ruzstd::StreamingDecoder::new(&raw[1..])
                .map_err(|e| NleError::Archive(format!("Resolve 0x81 zstd init failed: {e}")))?;
            nle_core::read_to_end_bounded(
                &mut decoder,
                MAX_RESOLVE_BLOB_BYTES,
                "Resolve 0x81 flag-prefixed zstd blob",
            )
        }
        flag => Err(NleError::InvalidFormat(format!(
            "Unsupported Resolve flag-prefixed blob flag 0x{flag:02x}"
        ))),
    }
}

/// Unwrap Resolve's 1-byte flag-prefixed hex blob (`[0x80][protobuf]` or `[0x81][zstd]`),
/// used by `BtVideoInfo/Radiometry` and `KeyframesBA`.
pub fn decode_flag_prefixed_hex(hex: &str) -> NleResult<Vec<u8>> {
    let raw = hex_decode(hex)?;
    decode_flag_prefixed_bytes(&raw)
}

/// Wrap raw protobuf bytes with a single `0x80` uncompressed flag byte and encode as hex.
pub fn encode_flag_prefixed_hex(payload: &[u8]) -> String {
    let mut buf = Vec::with_capacity(1 + payload.len());
    buf.push(0x80);
    buf.extend_from_slice(payload);
    hex_encode(&buf)
}

// ── Resolve Keyed-Dict (FieldsBlob / TracksBA / Sm2TimeMap) ────────────

pub type KeyedFields = BTreeMap<String, (u32, Vec<u8>)>;

/// Advance `offset` past one serialized Qt QVariant payload of type `kind` (after the 5-byte `[kind][is_null]` header).
/// Returns `(payload_start, payload_end)` slices suitable for storing the raw payload bytes.
fn scan_qvariant_payload(
    data: &[u8],
    offset: &mut usize,
    kind: u32,
    depth: usize,
) -> NleResult<(usize, usize)> {
    if depth > 16 {
        return Err(NleError::InvalidFormat(
            "Keyed field QVariant nesting exceeded limit".into(),
        ));
    }
    match kind {
        1 => {
            let start = *offset;
            let end = start
                .checked_add(1)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| NleError::InvalidFormat("Truncated QVariant bool".into()))?;
            *offset = end;
            Ok((start, end))
        }
        2 | 3 => {
            let start = *offset;
            let end = start
                .checked_add(4)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| NleError::InvalidFormat("Truncated QVariant int".into()))?;
            *offset = end;
            Ok((start, end))
        }
        // 4=LongLong, 5=ULongLong, 6=Double, 135=QMetaType::Float (serialized as 8-byte double in Qt QDataStream)
        4 | 5 | 6 | 135 => {
            let start = *offset;
            let end = start
                .checked_add(8)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| NleError::InvalidFormat("Truncated QVariant 64-bit value".into()))?;
            *offset = end;
            Ok((start, end))
        }
        10 | 12 => {
            let vl_end = (*offset)
                .checked_add(4)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| {
                    NleError::InvalidFormat("Truncated keyed field value length".into())
                })?;
            let raw_l = u32::from_be_bytes(data[*offset..vl_end].try_into().unwrap());
            let start = vl_end;
            let len = if raw_l == u32::MAX { 0 } else { raw_l as usize };
            let end = start
                .checked_add(len)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| NleError::InvalidFormat("Invalid keyed field value bounds".into()))?;
            *offset = end;
            Ok((start, end))
        }
        // Qt QVariant::StringList: [u32be count][count × ([u32be byte_len][utf16be bytes])]
        11 => {
            let start = *offset;
            let cnt_end = start
                .checked_add(4)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| NleError::InvalidFormat("Truncated QStringList count".into()))?;
            let scnt = u32::from_be_bytes(data[start..cnt_end].try_into().unwrap()) as usize;
            let mut cur = cnt_end;
            for _ in 0..scnt {
                let sl_end = cur
                    .checked_add(4)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| {
                        NleError::InvalidFormat("Truncated QStringList item length".into())
                    })?;
                let slen = u32::from_be_bytes(data[cur..sl_end].try_into().unwrap());
                cur = sl_end;
                if slen != u32::MAX {
                    cur = cur
                        .checked_add(slen as usize)
                        .filter(|&e| e <= data.len())
                        .ok_or_else(|| {
                            NleError::InvalidFormat("Truncated QStringList item bytes".into())
                        })?;
                }
            }
            *offset = cur;
            Ok((start, cur))
        }
        // Qt QVariant::List: [u32be count][count × ([u32be item_kind][u8 is_null][item payload])]
        9 => {
            let start = *offset;
            let cnt_end = start
                .checked_add(4)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| NleError::InvalidFormat("Truncated QVariantList count".into()))?;
            let lcnt = u32::from_be_bytes(data[start..cnt_end].try_into().unwrap()) as usize;
            let mut cur = cnt_end;
            for _ in 0..lcnt {
                let hdr_end = cur
                    .checked_add(5)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| {
                        NleError::InvalidFormat("Truncated QVariantList item header".into())
                    })?;
                let item_kind = u32::from_be_bytes(data[cur..cur + 4].try_into().unwrap());
                let item_null = data[cur + 4];
                cur = hdr_end;
                if item_null == 0 {
                    let _ = scan_qvariant_payload(data, &mut cur, item_kind, depth + 1)?;
                }
            }
            *offset = cur;
            Ok((start, cur))
        }
        // Qt QVariant::Map: [u32be count][count × ([u32be key_len][utf16be key][u32be val_kind][u8 is_null][val payload])]
        8 => {
            let start = *offset;
            let cnt_end = start
                .checked_add(4)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| NleError::InvalidFormat("Truncated QVariantMap count".into()))?;
            let mcnt = u32::from_be_bytes(data[start..cnt_end].try_into().unwrap()) as usize;
            let mut cur = cnt_end;
            for _ in 0..mcnt {
                let kl_end = cur
                    .checked_add(4)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| {
                        NleError::InvalidFormat("Truncated QVariantMap key length".into())
                    })?;
                let raw_klen = u32::from_be_bytes(data[cur..kl_end].try_into().unwrap());
                let klen = if raw_klen == u32::MAX {
                    0
                } else {
                    raw_klen as usize
                };
                let hdr_end = kl_end
                    .checked_add(klen)
                    .and_then(|e| e.checked_add(5))
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| {
                        NleError::InvalidFormat("Truncated QVariantMap entry header".into())
                    })?;
                let val_kind =
                    u32::from_be_bytes(data[kl_end + klen..kl_end + klen + 4].try_into().unwrap());
                let val_null = data[kl_end + klen + 4];
                cur = hdr_end;
                if val_null == 0 {
                    let _ = scan_qvariant_payload(data, &mut cur, val_kind, depth + 1)?;
                }
            }
            *offset = cur;
            Ok((start, cur))
        }
        _ => Err(NleError::InvalidFormat(format!(
            "Unsupported keyed field type {kind}"
        ))),
    }
}

/// Decode Resolve's version-1 keyed-dict binary format (`[1: u32be][count: u32be] ...`).
pub fn decode_keyed_fields(data: &[u8]) -> NleResult<Vec<(String, u32, Vec<u8>)>> {
    if data.len() < 8 {
        return Err(NleError::InvalidFormat(
            "Keyed fields blob too short".into(),
        ));
    }
    let version = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    if version != 1 {
        return Err(NleError::InvalidFormat(format!(
            "Unsupported keyed fields version {version}"
        )));
    }
    let count = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let mut offset = 8usize;
    let mut entries = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let len_end = offset
            .checked_add(4)
            .filter(|&e| e <= data.len())
            .ok_or_else(|| NleError::InvalidFormat("Truncated keyed field key length".into()))?;
        let key_len = u32::from_be_bytes(data[offset..len_end].try_into().unwrap()) as usize;
        offset = len_end;
        let key_end = offset
            .checked_add(key_len)
            .and_then(|e| e.checked_add(5))
            .filter(|&e| e <= data.len());
        if !key_len.is_multiple_of(2) || key_end.is_none() {
            return Err(NleError::InvalidFormat(
                "Invalid keyed field key bounds".into(),
            ));
        }
        let key = decode_utf16be(&data[offset..offset + key_len])?;
        offset += key_len;
        let kind = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap());
        let is_null = data[offset + 4];
        offset += 5;
        if is_null != 0 {
            entries.push((key, kind, Vec::new()));
            continue;
        }
        let (val_start, val_end) = scan_qvariant_payload(data, &mut offset, kind, 0)?;
        entries.push((key, kind, data[val_start..val_end].to_vec()));
    }
    Ok(entries)
}

/// Encode a Qt `QVariantList` (`kind = 9`) whose elements are `QByteArray` (`kind = 12`) blobs.
pub fn encode_qvariant_bytearray_list(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(items.len() as u32).to_be_bytes());
    for item in items {
        out.extend_from_slice(&12u32.to_be_bytes());
        out.push(0u8);
        out.extend_from_slice(&(item.len() as u32).to_be_bytes());
        out.extend_from_slice(item);
    }
    out
}

/// Encode Resolve's version-1 keyed-dict binary format preserving insertion order.
pub fn encode_keyed_fields(entries: &[(String, u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for (key, kind, value) in entries {
        let key_bytes = encode_utf16be(key);
        out.extend_from_slice(&(key_bytes.len() as u32).to_be_bytes());
        out.extend_from_slice(&key_bytes);
        out.extend_from_slice(&kind.to_be_bytes());
        if matches!(*kind, 1 | 2 | 3 | 4 | 5 | 6 | 8 | 9 | 11 | 135) && value.is_empty() {
            out.push(1u8);
            continue;
        }
        out.push(0u8);
        if *kind == 10 || *kind == 12 {
            out.extend_from_slice(&(value.len() as u32).to_be_bytes());
        }
        out.extend_from_slice(value);
    }
    out
}

pub fn replace_subslice(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if i + needle.len() <= haystack.len() && &haystack[i..i + needle.len()] == needle {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}
