//! Pure-Rust parser for Avid Media Composer `DomainDJBO` / `AObjDoc` binary files (`.avb`, `.avp`).

use nle_core::{NleError, NleResult};
use std::collections::BTreeMap;

/// Byte order of an `AObjDoc` container (`IIII` = little-endian, `MMMM` = big-endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Little,
    Big,
}

/// Cursor helper over a byte slice with configurable endianness and strict bounds checking.
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    endian: Endian,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], endian: Endian) -> Self {
        Self {
            data,
            pos: 0,
            endian,
        }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn is_eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn peek_u8(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub fn slice_from(&self, offset: usize) -> &'a [u8] {
        self.data.get(offset..).unwrap_or(&[])
    }

    pub fn rest(&self) -> &'a [u8] {
        self.slice_from(self.pos)
    }

    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos.min(self.data.len());
    }

    pub fn skip(&mut self, n: usize) -> NleResult<()> {
        if self.remaining() < n {
            return Err(NleError::InvalidFormat(format!(
                "Unexpected EOF in Avid object: need {n} bytes at offset {}",
                self.pos
            )));
        }
        self.pos += n;
        Ok(())
    }

    pub fn read_bytes(&mut self, n: usize) -> NleResult<&'a [u8]> {
        if self.remaining() < n {
            return Err(NleError::InvalidFormat(format!(
                "Unexpected EOF in Avid object: need {n} bytes at offset {}",
                self.pos
            )));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn read_u8(&mut self) -> NleResult<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    pub fn read_u16(&mut self) -> NleResult<u16> {
        let b: [u8; 2] = self.read_bytes(2)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => u16::from_le_bytes(b),
            Endian::Big => u16::from_be_bytes(b),
        })
    }

    pub fn read_i16(&mut self) -> NleResult<i16> {
        let b: [u8; 2] = self.read_bytes(2)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => i16::from_le_bytes(b),
            Endian::Big => i16::from_be_bytes(b),
        })
    }

    pub fn read_u32(&mut self) -> NleResult<u32> {
        let b: [u8; 4] = self.read_bytes(4)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => u32::from_le_bytes(b),
            Endian::Big => u32::from_be_bytes(b),
        })
    }

    pub fn read_i32(&mut self) -> NleResult<i32> {
        let b: [u8; 4] = self.read_bytes(4)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => i32::from_le_bytes(b),
            Endian::Big => i32::from_be_bytes(b),
        })
    }

    pub fn read_u64(&mut self) -> NleResult<u64> {
        let b: [u8; 8] = self.read_bytes(8)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => u64::from_le_bytes(b),
            Endian::Big => u64::from_be_bytes(b),
        })
    }

    pub fn read_i64(&mut self) -> NleResult<i64> {
        let b: [u8; 8] = self.read_bytes(8)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => i64::from_le_bytes(b),
            Endian::Big => i64::from_be_bytes(b),
        })
    }

    pub fn read_f32(&mut self) -> NleResult<f32> {
        let b: [u8; 4] = self.read_bytes(4)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => f32::from_le_bytes(b),
            Endian::Big => f32::from_be_bytes(b),
        })
    }

    pub fn read_f64(&mut self) -> NleResult<f64> {
        let b: [u8; 8] = self.read_bytes(8)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => f64::from_le_bytes(b),
            Endian::Big => f64::from_be_bytes(b),
        })
    }

    pub fn read_opt_string(&mut self) -> NleResult<Option<String>> {
        let n = self.read_u16()?;
        if n == 0xffff {
            return Ok(None);
        }
        let bytes = self.read_bytes(n as usize)?;
        Ok(Some(decode_avid_str(bytes)))
    }

    pub fn read_string_u16(&mut self) -> NleResult<String> {
        let n = self.read_u16()? as usize;
        let bytes = self.read_bytes(n)?;
        Ok(decode_avid_str(bytes))
    }

    /// Read a chunk header (`0x02 <version>`).
    pub fn read_chunk_header(&mut self) -> NleResult<u8> {
        let tag = self.read_u8()?;
        if tag != 0x02 {
            return Err(NleError::InvalidFormat(format!(
                "Expected Avid chunk marker 0x02 at offset {}, got 0x{tag:02x}",
                self.pos - 1
            )));
        }
        self.read_u8()
    }

    /// Read zero or more tagged properties (`0x01 <prop_id> (<type_byte> <val>)+`).
    pub fn read_tagged_props(&mut self) -> NleResult<BTreeMap<u8, Vec<TaggedValue>>> {
        let mut props = BTreeMap::new();
        while self.peek_u8() == Some(0x01) {
            self.pos += 1;
            let pid = self.read_u8()?;
            let mut vals = Vec::new();
            while let Some(t) = self.peek_u8() {
                if matches!(t, 0x01..=0x03) {
                    break;
                }
                self.pos += 1;
                match t {
                    0x41 => {
                        let len = self.read_u32()? as usize;
                        vals.push(TaggedValue::Bytes(self.read_bytes(len)?.to_vec()));
                    }
                    0x42 | 0x44 => vals.push(TaggedValue::U8(self.read_u8()?)),
                    0x45 => vals.push(TaggedValue::U16(self.read_u16()?)),
                    0x46 => vals.push(TaggedValue::I16(self.read_i16()?)),
                    0x47 => vals.push(TaggedValue::U32(self.read_u32()?)),
                    0x48 => vals.push(TaggedValue::I32(self.read_i32()?)),
                    0x49 => vals.push(TaggedValue::I64(self.read_i64()?)),
                    0x4a => vals.push(TaggedValue::F32(self.read_f32()?)),
                    0x4b => vals.push(TaggedValue::F64(self.read_f64()?)),
                    0x4c => {
                        // In Avid FILE/MSML/Bins, 'L' is a UTF-8/MacRoman string with either u16 or u32 length
                        // depending on context, OR a u64. Let's disambiguate safely:
                        // If remaining >= 8 and next bytes look like a length-prefixed path, handle in FILE parser;
                        // in generic tagged props, check if u32 len fits cleanly before 0x01/0x02/0x03.
                        if self.remaining() >= 4 {
                            let save = self.pos;
                            let len32 = self.read_u32()? as usize;
                            if len32 > 0
                                && len32 <= self.remaining()
                                && self
                                    .data
                                    .get(self.pos + len32)
                                    .is_some_and(|b| matches!(b, 0x01..=0x03))
                            {
                                let raw = self.read_bytes(len32)?.to_vec();
                                vals.push(TaggedValue::Bytes(raw));
                                continue;
                            }
                            self.pos = save;
                            let len16 = self.read_u16()? as usize;
                            if len16 > 0
                                && len16 <= self.remaining()
                                && self
                                    .data
                                    .get(self.pos + len16)
                                    .is_some_and(|b| matches!(b, 0x01..=0x03))
                            {
                                let raw = self.read_bytes(len16)?.to_vec();
                                vals.push(TaggedValue::Bytes(raw));
                                continue;
                            }
                            self.pos = save;
                        }
                        vals.push(TaggedValue::U64(self.read_u64()?));
                    }
                    0x4e => {
                        let s = self.read_string_u16()?;
                        vals.push(TaggedValue::Str(s));
                    }
                    _ => {
                        // Stop gracefully on unrecognized tagged type to avoid corrupting outer stream.
                        self.pos = self.pos.saturating_sub(1);
                        return Ok(props);
                    }
                }
            }
            props.insert(pid, vals);
        }
        Ok(props)
    }
}

pub fn decode_avid_str(bytes: &[u8]) -> String {
    let trimmed = bytes.split(|&b| b == 0).next().unwrap_or(bytes);
    match std::str::from_utf8(trimmed) {
        Ok(s) => s.to_string(),
        Err(_) => String::from_utf8_lossy(trimmed).into_owned(),
    }
}

#[derive(Debug, Clone)]
pub enum TaggedValue {
    Bytes(Vec<u8>),
    U8(u8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
    F32(f32),
    F64(f64),
    Str(String),
}

impl TaggedValue {
    pub fn as_u32(&self) -> Option<u32> {
        match *self {
            Self::U32(v) => Some(v),
            Self::I32(v) if v >= 0 => Some(v as u32),
            Self::U16(v) => Some(v as u32),
            Self::U8(v) => Some(v as u32),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<String> {
        match self {
            Self::Str(s) => Some(s.clone()),
            Self::Bytes(b) => Some(decode_avid_str(b)),
            _ => None,
        }
    }
}

/// Raw object record inside an `AObjDoc`.
#[derive(Debug, Clone)]
pub struct RawObject {
    pub class_id: [u8; 4],
    pub body: Vec<u8>,
}

impl RawObject {
    pub fn class_str(&self) -> &str {
        std::str::from_utf8(&self.class_id).unwrap_or("????")
    }
}

/// Parsed `DomainDJBO` / `AObjDoc` binary file (`.avb` bin or `.avp` project).
#[derive(Debug, Clone)]
pub struct AObjDoc {
    pub endian: Endian,
    pub timestamp: String,
    pub app_version: String,
    pub root_type: [u8; 4],
    /// 1-indexed object table (`objects[0]` is a dummy placeholder so `objects[id]` matches Avid refs).
    pub objects: Vec<RawObject>,
}

impl AObjDoc {
    pub fn parse(data: &[u8]) -> NleResult<Self> {
        if data.len() < 48 {
            return Err(NleError::InvalidFormat(
                "File too small to be an Avid AObjDoc (.avb / .avp)".into(),
            ));
        }

        // Domain prefix: u16(6) + "Domain" + "DJBO" (LE) or "OBJD" (BE)
        let domain_len_le = u16::from_le_bytes([data[0], data[1]]) as usize;
        let domain_len_be = u16::from_be_bytes([data[0], data[1]]) as usize;
        let (endian, domain_len) = if domain_len_le == 6 && data.get(2..8) == Some(b"Domain") {
            (Endian::Little, 6)
        } else if domain_len_be == 6 && data.get(2..8) == Some(b"Domain") {
            (Endian::Big, 6)
        } else {
            return Err(NleError::InvalidFormat(
                "Invalid Avid AObjDoc header (missing 'Domain' signature)".into(),
            ));
        };

        let mut r = Reader::new(data, endian);
        r.skip(2 + domain_len)?;
        let magic = r.read_bytes(4)?;
        if magic != b"DJBO" && magic != b"OBJD" {
            return Err(NleError::InvalidFormat(format!(
                "Invalid Avid AObjDoc magic: {:?}",
                magic
            )));
        }

        let doc_type = r.read_string_u16()?;
        if doc_type != "AObjDoc" {
            return Err(NleError::InvalidFormat(format!(
                "Unsupported Avid document type '{doc_type}' (expected 'AObjDoc')"
            )));
        }
        let _version = r.read_u8()?;
        let timestamp = r.read_string_u16()?;
        let _obj_count1 = r.read_u32()?;
        let _obj_count2 = r.read_u32()?;
        let byte_order = r.read_bytes(4)?;
        let endian = match byte_order {
            b"IIII" => Endian::Little,
            b"MMMM" => Endian::Big,
            _ => endian,
        };
        r.endian = endian;

        // 8-byte file id/timestamp
        r.skip(8)?;
        let mut root_type: [u8; 4] = r.read_bytes(4)?.try_into().unwrap();
        if endian == Endian::Little {
            root_type.reverse();
        }
        // Optional ATve version block
        let mut app_version = String::new();
        if r.remaining() >= 4 {
            let mut next_tag: [u8; 4] = r.slice_from(r.pos())[..4].try_into().unwrap();
            if endian == Endian::Little {
                next_tag.reverse();
            }
            if &next_tag == b"ATve" {
                r.skip(4)?;
                app_version = r.read_string_u16()?.trim().to_string();
                // Followed by 16 reserved/zero bytes
                if r.remaining() >= 16 {
                    r.skip(16)?;
                }
            }
        }

        let mut objects = Vec::with_capacity(64);
        objects.push(RawObject {
            class_id: *b"NONE",
            body: Vec::new(),
        });

        while r.remaining() >= 8 {
            let mut class_id: [u8; 4] = r.read_bytes(4)?.try_into().unwrap();
            if endian == Endian::Little {
                class_id.reverse();
            }
            let length = r.read_u32()? as usize;
            if length > r.remaining() {
                break;
            }
            let body = r.read_bytes(length)?.to_vec();
            objects.push(RawObject { class_id, body });
        }

        Ok(Self {
            endian,
            timestamp,
            app_version,
            root_type,
            objects,
        })
    }

    pub fn get(&self, id: u32) -> Option<&RawObject> {
        if id == 0 {
            return None;
        }
        self.objects.get(id as usize)
    }

    pub fn iter_objects(&self) -> impl Iterator<Item = (u32, &RawObject)> {
        self.objects
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, o)| (i as u32, o))
    }

    pub fn parse_attr(&self, id: u32) -> Option<BTreeMap<String, AttrValue>> {
        let obj = self.get(id)?;
        if &obj.class_id != b"ATTR" {
            return None;
        }
        parse_attr_body(&obj.body, self.endian).ok()
    }
}

/// Attribute value stored in an Avid `ATTR` object.
#[derive(Debug, Clone)]
pub enum AttrValue {
    Int(i32),
    Str(String),
    Ref(u32),
    Bytes(Vec<u8>),
}

impl AttrValue {
    pub fn as_i32(&self) -> Option<i32> {
        match *self {
            Self::Int(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_ref(&self) -> Option<u32> {
        match *self {
            Self::Ref(r) => Some(r),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(b) => Some(b.as_slice()),
            _ => None,
        }
    }
}

pub fn parse_attr_body(body: &[u8], endian: Endian) -> NleResult<BTreeMap<String, AttrValue>> {
    let mut r = Reader::new(body, endian);
    let _ver = r.read_chunk_header()?;
    let count = r.read_u32()? as usize;
    let mut map = BTreeMap::new();
    for _ in 0..count {
        if r.remaining() < 6 {
            break;
        }
        let kind = r.read_u32()?;
        let name = r.read_string_u16()?;
        let val = match kind {
            1 => AttrValue::Int(r.read_i32()?),
            2 => AttrValue::Str(r.read_string_u16()?),
            3 => AttrValue::Ref(r.read_u32()?),
            4 => {
                let len = r.read_u32()? as usize;
                AttrValue::Bytes(r.read_bytes(len)?.to_vec())
            }
            _ => break,
        };
        map.insert(name, val);
    }
    Ok(map)
}

/// Common base chunk (`CPNT`) shared by `CMPO`, `SEQU`, `SCLP`, `FILL`, `TCCP`, `TNFX`, `TKFX`, `PVOL`, `PRCL`, `CTRL`.
#[derive(Debug, Clone)]
pub struct CpntBase {
    pub left_length: u32,
    pub right_length: u32,
    /// Avid media kind (`1` = Video, `2` = Audio, `3` = Timecode, `7` = Edgecode/Data, `10` = Param, `16` = Data).
    pub media_kind: u16,
    pub edit_rate: f64,
    pub name: Option<String>,
    pub effect_id: Option<String>,
    pub attrs_ref: u32,
    pub session_ref: u32,
    pub precomp_ref: u32,
    pub props: BTreeMap<u8, Vec<TaggedValue>>,
}

pub fn read_cpnt(r: &mut Reader<'_>) -> NleResult<CpntBase> {
    let _ver = r.read_chunk_header()?;
    let left_length = r.read_u32()?;
    let right_length = r.read_u32()?;
    let media_kind = r.read_u16()?;
    let rate_int = r.read_u32()? as f64;
    let rate_frac = r.read_u16()? as f64 / 65536.0;
    let name = r.read_opt_string()?;
    let effect_id = r.read_opt_string()?;
    let attrs_ref = r.read_u32()?;
    let session_ref = r.read_u32()?;
    let precomp_ref = r.read_u32()?;
    let props = r.read_tagged_props()?;
    Ok(CpntBase {
        left_length,
        right_length,
        media_kind,
        edit_rate: rate_int + rate_frac,
        name,
        effect_id,
        attrs_ref,
        session_ref,
        precomp_ref,
        props,
    })
}

/// One track entry inside a `TRKG` (TrackGroup) chunk.
#[derive(Debug, Clone, Default)]
pub struct TrackEntry {
    pub flags: u16,
    pub label: Option<u16>,
    pub attrs_ref: u32,
    pub session_attr_ref: u32,
    pub component_ref: u32,
    pub filler_proxy_ref: u32,
    pub sub_track_ref: u32,
    pub control_track_ref: u32,
    pub control_code: Option<u16>,
}

/// Parsed `TRKG` (TrackGroup) chunk shared by `CMPO`, `TKFX`, `PVOL`, `TNFX`.
#[derive(Debug, Clone)]
pub struct TrkgData {
    pub mc_mode: u8,
    pub length: u32,
    pub tracks: Vec<TrackEntry>,
    pub props: BTreeMap<u8, Vec<TaggedValue>>,
}

pub fn read_trkg(r: &mut Reader<'_>) -> NleResult<TrkgData> {
    let _ver = r.read_chunk_header()?;
    let mc_mode = r.read_u8()?;
    let length = r.read_u32()?;
    let _unk = r.read_u32()?;
    let num_tracks = r.read_u32()? as usize;
    let mut tracks = Vec::with_capacity(num_tracks.min(128));
    for _ in 0..num_tracks {
        let flags = r.read_u16()?;
        let mut t = TrackEntry {
            flags,
            ..Default::default()
        };
        // Control tracks (bit 0x0020, e.g. PVOL volume automation CTRL) encode:
        //   u32 control_track_ref followed by u16 control_code (1000 = volume gain)
        // whereas regular tracks encode bit 0x0004 (u16 label) first.
        if (flags & 0x0020) != 0 {
            if (flags & 0x0200) != 0 {
                t.attrs_ref = r.read_u32()?;
            }
            if (flags & 0x0002) != 0 {
                t.session_attr_ref = r.read_u32()?;
            }
            t.control_track_ref = r.read_u32()?;
            if (flags & 0x0004) != 0 {
                t.control_code = Some(r.read_u16()?);
            }
            if (flags & 0x0001) != 0 {
                t.component_ref = r.read_u32()?;
            }
            if (flags & 0x0008) != 0 {
                t.filler_proxy_ref = r.read_u32()?;
            }
            if (flags & 0x0010) != 0 {
                t.sub_track_ref = r.read_u32()?;
            }
        } else {
            if (flags & 0x0004) != 0 {
                t.label = Some(r.read_u16()?);
            }
            if (flags & 0x0200) != 0 {
                t.attrs_ref = r.read_u32()?;
            }
            if (flags & 0x0002) != 0 {
                t.session_attr_ref = r.read_u32()?;
            }
            if (flags & 0x0001) != 0 {
                t.component_ref = r.read_u32()?;
            }
            if (flags & 0x0008) != 0 {
                t.filler_proxy_ref = r.read_u32()?;
            }
            if (flags & 0x0010) != 0 {
                t.sub_track_ref = r.read_u32()?;
            }
        }
        tracks.push(t);
    }
    let props = r.read_tagged_props()?;
    Ok(TrkgData {
        mc_mode,
        length,
        tracks,
        props,
    })
}

/// Avid `CMPO` (Composition / MasterClip / SourceClip / Effect mob).
#[derive(Debug, Clone)]
pub struct CmpoObj {
    pub obj_id: u32,
    pub cpnt: CpntBase,
    pub trkg: TrkgData,
    pub mob_id: [u8; 8],
    pub last_modified: u32,
    /// `1` = Composition/Sequence, `2` = MasterClip, `3` = SourceClip/FileMob.
    pub mob_type: u8,
    /// `0` = normal, `3` = precompute/effect/title.
    pub usage_code: u32,
    pub descriptor_ref: u32,
}

pub fn parse_cmpo(obj_id: u32, body: &[u8], endian: Endian) -> NleResult<CmpoObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let trkg = read_trkg(&mut r)?;
    let _ver = r.read_chunk_header()?;
    let mob_id: [u8; 8] = r.read_bytes(8)?.try_into().unwrap();
    let last_modified = r.read_u32()?;
    let mob_type = r.read_u8()?;
    let usage_code = r.read_u32()?;
    let descriptor_ref = r.read_u32()?;
    Ok(CmpoObj {
        obj_id,
        cpnt,
        trkg,
        mob_id,
        last_modified,
        mob_type,
        usage_code,
        descriptor_ref,
    })
}

/// Avid `SEQU` (Sequence of sequential components on a track).
#[derive(Debug, Clone)]
pub struct SequObj {
    pub cpnt: CpntBase,
    pub components: Vec<u32>,
}

pub fn parse_sequ(body: &[u8], endian: Endian) -> NleResult<SequObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let _ver = r.read_chunk_header()?;
    let count = r.read_u32()? as usize;
    let mut components = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        components.push(r.read_u32()?);
    }
    Ok(SequObj { cpnt, components })
}

/// Avid `SCLP` (SourceClip referencing a MasterMob or SourceMob).
#[derive(Debug, Clone)]
pub struct SclpObj {
    pub cpnt: CpntBase,
    pub length: u32,
    pub mob_id: [u8; 8],
    pub track_id: u16,
    pub start_time: i32,
}

pub fn parse_sclp(body: &[u8], endian: Endian) -> NleResult<SclpObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let _clip_ver = r.read_chunk_header()?;
    let length = r.read_u32()?;
    let _clip_props = r.read_tagged_props()?;
    let _sclp_ver = r.read_chunk_header()?;
    let mob_id: [u8; 8] = r.read_bytes(8)?.try_into().unwrap();
    let track_id = r.read_u16()?;
    let start_time = r.read_i32()?;
    Ok(SclpObj {
        cpnt,
        length,
        mob_id,
        track_id,
        start_time,
    })
}

/// Avid `FILL` (Filler / gap).
#[derive(Debug, Clone)]
pub struct FillObj {
    pub cpnt: CpntBase,
    pub length: u32,
}

pub fn parse_fill(body: &[u8], endian: Endian) -> NleResult<FillObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let _clip_ver = r.read_chunk_header()?;
    let length = r.read_u32()?;
    Ok(FillObj { cpnt, length })
}

/// Avid `TCCP` (Timecode Component).
#[derive(Debug, Clone)]
pub struct TccpObj {
    pub cpnt: CpntBase,
    pub length: u32,
    pub start_tc: i32,
    pub fps: u16,
    pub drop_frame: bool,
}

pub fn parse_tccp(body: &[u8], endian: Endian) -> NleResult<TccpObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let _clip_ver = r.read_chunk_header()?;
    let length = r.read_u32()?;
    let _clip_props = r.read_tagged_props()?;
    let _tc_ver = r.read_chunk_header()?;
    let start_tc = r.read_i32()?;
    let fps = r.read_u16()?;
    let drop_frame = r.read_u8()? != 0;
    Ok(TccpObj {
        cpnt,
        length,
        start_tc,
        fps,
        drop_frame,
    })
}

/// Avid `TNFX` (Transition Effect).
#[derive(Debug, Clone)]
pub struct TnfxObj {
    pub cpnt: CpntBase,
    pub trkg: TrkgData,
    pub cut_point: u32,
    pub fxps_ref: u32,
    pub prls_ref: u32,
}

pub fn parse_tnfx(body: &[u8], endian: Endian) -> NleResult<TnfxObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let trkg = read_trkg(&mut r)?;
    // TNFX has a 0x02 0x01 chunk with u32 cut_point, then 0x02 0x05/0x06 TKFX-like chunk
    let mut cut_point = trkg.length / 2;
    let mut fxps_ref = 0;
    let mut prls_ref = 0;
    if r.peek_u8() == Some(0x02) {
        let _v = r.read_chunk_header()?;
        if r.remaining() >= 4 {
            cut_point = r.read_u32()?;
        }
        let _ = r.read_tagged_props();
    }
    if r.peek_u8() == Some(0x02) {
        let _v = r.read_chunk_header()?;
        // Same TKFX payload layout (24 bytes before u32 fxps_ref)
        if r.remaining() >= 28 {
            r.skip(24)?;
            fxps_ref = r.read_u32()?;
        }
    }
    // Check CPNT props or session_ref for PRLS ref
    if cpnt.session_ref != 0 {
        prls_ref = cpnt.session_ref;
    }
    Ok(TnfxObj {
        cpnt,
        trkg,
        cut_point,
        fxps_ref,
        prls_ref,
    })
}

/// Avid `TKFX` (Track Effect wrapping a clip, nested effects, or filler for generators/titles).
#[derive(Debug, Clone)]
pub struct TkfxObj {
    pub cpnt: CpntBase,
    pub trkg: TrkgData,
    pub fxps_ref: u32,
    pub tkmn_ref: u32,
    pub prls_ref: u32,
}

pub fn parse_tkfx(body: &[u8], endian: Endian, doc: &AObjDoc) -> NleResult<TkfxObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let trkg = read_trkg(&mut r)?;
    let mut fxps_ref = 0;
    let mut tkmn_ref = 0;
    if r.peek_u8() == Some(0x02) {
        let _ver = r.read_chunk_header()?;
        // 24 bytes header before fxps_ref:
        // u32 (0x0f), u32 (0x0f), u32 (2), u32 (0), u16 (0), u16 (1), u16 (1), u8 (0), u8 (1)
        if r.remaining() >= 28 {
            r.skip(24)?;
            fxps_ref = r.read_u32()?;
            if r.remaining() >= 2 {
                r.skip(2)?;
            }
            if let Ok(tk_props) = r.read_tagged_props()
                && let Some(vals) = tk_props.get(&2)
                && let Some(r_id) = vals.first().and_then(TaggedValue::as_u32)
                && doc.get(r_id).is_some_and(|o| &o.class_id == b"TKMN")
            {
                tkmn_ref = r_id;
            }
        }
    }
    // Locate PRLS reference: Avid stores it in CPNT.props[1] or CPNT.session_ref or TRKG.
    let mut prls_ref = 0;
    for candidate in [cpnt.session_ref, cpnt.precomp_ref] {
        if doc.get(candidate).is_some_and(|o| &o.class_id == b"PRLS") {
            prls_ref = candidate;
            break;
        }
    }
    if prls_ref == 0 {
        for vals in cpnt.props.values() {
            for v in vals {
                if let Some(id) = v.as_u32()
                    && doc.get(id).is_some_and(|o| &o.class_id == b"PRLS")
                {
                    prls_ref = id;
                    break;
                }
            }
        }
    }
    // Also check TRKG track sub_track/attrs/session refs if still not found
    if prls_ref == 0 {
        // In Media Composer 26.8, PRLS is also stored in CPNT.left_length? Wait: check offset 62 in TKFX!
        // Let's check: in TKFX #404, CPNT ends at ~58, and `CPNT.props[1]` is `0x01 0x01 0x48 <i32>`!
        // Wait: in TKFX #404, `CPNT.left_length` was 0, `session_ref` was 0, where was 199 (0xc7) at offset 62?
        // It's inside `CPNT.props[1]`! Let's double check by scanning all u32 in CPNT/TRKG props and track refs.
        if prls_ref == 0 {
            for t in &trkg.tracks {
                for cand in [t.attrs_ref, t.session_attr_ref, t.sub_track_ref] {
                    if doc.get(cand).is_some_and(|o| &o.class_id == b"PRLS") {
                        prls_ref = cand;
                        break;
                    }
                }
            }
        }
    }
    // Final fallback: in Media Composer AVX2 TKFX, `CPNT.props[1]` holds `PRLS` when non-zero;
    // if `CPNT.props` had `u32` ref in `TRKG.props`, check there too.
    if prls_ref == 0 {
        for vals in trkg.props.values() {
            for v in vals {
                if let Some(id) = v.as_u32()
                    && doc.get(id).is_some_and(|o| &o.class_id == b"PRLS")
                {
                    prls_ref = id;
                    break;
                }
            }
        }
    }
    // In `TKFX`, CPNT's `attrs_ref` is the ATTR object; immediately before `attrs_ref` in object ID order,
    // wait: earlier we saw `PRLS #199` at byte offset 62 of `TKFX #404`! Where is byte offset 62?
    // CPNT is: 2 + 10 + 6 + 2(name=ffff) + (2 + 25 eff='EFF2_RGB_COLOR_CORRECTION') = 47,
    // then attrs_ref(47..51), session_ref(51..55), precomp_ref(55..59), then `01 01 48 <4 bytes>` = 59..66 -> offset 62 IS `CPNT.props[1]`!
    // Wait: why did `cpnt.props` check above work? Because `vals.first().as_u32()` WILL match `CPNT.props[1]` (`TaggedValue::I32(199)` -> `Some(199)`)!

    Ok(TkfxObj {
        cpnt,
        trkg,
        fxps_ref,
        tkmn_ref,
        prls_ref,
    })
}

/// Avid `PVOL` (Audio Pan Volume wrapper with optional `CTRL` automation track).
#[derive(Debug, Clone)]
pub struct PvolObj {
    pub cpnt: CpntBase,
    pub trkg: TrkgData,
    /// Fixed-point clip gain where `0x2000_0000` (2^29) = 0.0 dB unity.
    pub gain_raw: u32,
    /// Fixed-point clip pan where `0x4000` (16384) = center (`0x0000` = L, `0x8000` = R).
    pub pan_raw: u32,
    pub has_gain: bool,
    pub has_pan: bool,
}

pub fn parse_pvol(body: &[u8], endian: Endian) -> NleResult<PvolObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let trkg = read_trkg(&mut r)?;
    // Skip TKFX chunk (02 06 ...)
    if r.peek_u8() == Some(0x02) {
        let _ver = r.read_chunk_header()?;
        if r.remaining() >= 30 {
            r.skip(30)?;
            let _ = r.read_tagged_props();
        }
    }
    let mut gain_raw = 0x2000_0000_u32;
    let mut pan_raw = 0x4000_u32;
    let mut has_gain = false;
    let mut has_pan = false;
    if r.peek_u8() == Some(0x02) {
        let _ver = r.read_chunk_header()?;
        if r.remaining() >= 11 {
            gain_raw = r.read_u32()?;
            pan_raw = r.read_u32()?;
            let _f0 = r.read_u8()?;
            has_gain = r.read_u8()? != 0;
            has_pan = r.read_u8()? != 0;
        }
    }
    Ok(PvolObj {
        cpnt,
        trkg,
        gain_raw,
        pan_raw,
        has_gain,
        has_pan,
    })
}

/// One keyframe point inside an Avid `CTRL` audio automation curve.
#[derive(Debug, Clone, Copy)]
pub struct CtrlPoint {
    pub frame: f64,
    pub value_raw: u32,
}

/// Avid `CTRL` (Audio Volume / Pan automation control curve).
#[derive(Debug, Clone)]
pub struct CtrlObj {
    pub cpnt: CpntBase,
    pub length: u32,
    pub interpolation: u32,
    pub points: Vec<CtrlPoint>,
}

pub fn parse_ctrl(body: &[u8], endian: Endian) -> NleResult<CtrlObj> {
    let mut r = Reader::new(body, endian);
    let cpnt = read_cpnt(&mut r)?;
    let _clip_ver = r.read_chunk_header()?;
    let length = r.read_u32()?;
    let _clip_props = r.read_tagged_props()?;
    let _ctrl_ver = r.read_chunk_header()?;
    let interpolation = r.read_u32()?;
    let num_pts = r.read_u32()? as usize;
    let mut points = Vec::with_capacity(num_pts.min(4096));
    for _ in 0..num_pts {
        if r.remaining() < 23 {
            break;
        }
        let num = r.read_i32()?;
        let den = r.read_u32()?;
        let _unk = r.read_u32()?;
        let vfmt = r.read_u8()?;
        let value_raw = match vfmt {
            1 => r.read_u32()?,
            _ => r.read_u32()?,
        };
        let _tail = r.read_bytes(6)?;
        let frame = if den > 0 {
            num as f64 / den as f64
        } else {
            num as f64
        };
        points.push(CtrlPoint { frame, value_raw });
    }
    Ok(CtrlObj {
        cpnt,
        length,
        interpolation,
        points,
    })
}

/// Avid `PRLS` (Parameter List referencing `PRIT` objects).
pub fn parse_prls(body: &[u8], endian: Endian) -> NleResult<Vec<u32>> {
    let mut r = Reader::new(body, endian);
    let _ver = r.read_chunk_header()?;
    let count = r.read_u32()? as usize;
    let mut refs = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        refs.push(r.read_u32()?);
    }
    Ok(refs)
}

#[derive(Debug, Clone)]
pub enum PritValue {
    Int(i32),
    Float(f64),
    Ref(u32),
    Unknown(u16),
}

/// Avid `PRIT` (Parameter Item inside `PRLS`).
#[derive(Debug, Clone)]
pub struct PritObj {
    pub uuid: String,
    pub value: PritValue,
    pub name: Option<String>,
    pub is_constant: bool,
    pub curve_ref: u32,
}

pub fn parse_prit(body: &[u8], endian: Endian) -> NleResult<PritObj> {
    let mut r = Reader::new(body, endian);
    let _ver = r.read_chunk_header()?;
    let ub: [u8; 16] = r.read_bytes(16)?.try_into().unwrap();
    let uuid = match endian {
        Endian::Little => uuid::Uuid::from_bytes_le(ub),
        Endian::Big => uuid::Uuid::from_bytes(ub),
    }
    .to_string();
    let vtype = r.read_u16()?;
    let value = match vtype {
        1 => PritValue::Int(r.read_i32()?),
        2 => PritValue::Float(r.read_f64()?),
        4 => PritValue::Ref(r.read_u32()?),
        other => {
            let _ = r.skip(4);
            PritValue::Unknown(other)
        }
    };
    let name = r.read_opt_string()?;
    let is_constant = r.read_u8()? != 0;
    let curve_ref = r.read_u32()?;
    Ok(PritObj {
        uuid,
        value,
        name,
        is_constant,
        curve_ref,
    })
}

/// One point on an Avid `PRCL` (ParamClip) animated curve (e.g. Tracker X/Y curves).
#[derive(Debug, Clone, Copy)]
pub struct PrclPoint {
    /// Clip-local frame time (`num / den`; can be negative when left-trimmed!).
    pub frame: f64,
    pub value: f64,
}

/// Avid `PRCL` (ParamClip curve).
#[derive(Debug, Clone)]
pub struct PrclObj {
    pub length: u32,
    pub value_type: u32,
    pub points: Vec<PrclPoint>,
}

pub fn parse_prcl(body: &[u8], endian: Endian) -> NleResult<PrclObj> {
    let mut r = Reader::new(body, endian);
    let _cpnt = read_cpnt(&mut r)?;
    let _clip_ver = r.read_chunk_header()?;
    let length = r.read_u32()?;
    let _clip_props = r.read_tagged_props()?;
    let _prcl_ver = r.read_chunk_header()?;
    let value_type = r.read_u32()?;
    let _flags = r.read_u16()?;
    let num_pts = r.read_u32()? as usize;
    let mut points = Vec::with_capacity(num_pts.min(16384));
    for _ in 0..num_pts {
        if r.remaining() < 22 {
            break;
        }
        let num = r.read_i32()?;
        let den = r.read_u32()?;
        let _pt_type = r.read_u32()?;
        let value = r.read_f64()?;
        let _extra = r.read_u16()?;
        let frame = if den > 0 {
            num as f64 / den as f64
        } else {
            num as f64
        };
        if frame.is_finite() && value.is_finite() {
            points.push(PrclPoint { frame, value });
        }
    }
    points.sort_by(|a, b| {
        a.frame
            .partial_cmp(&b.frame)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(PrclObj {
        length,
        value_type,
        points,
    })
}

/// Avid `AVUP` (AVX2 user parameter blob — e.g. Avid Titler+ plaintext database).
pub fn parse_avup_payload(body: &[u8], endian: Endian) -> NleResult<&[u8]> {
    // 02 01 "II" <16-byte GUID> <u32 outer_len> <u32 payload_len> <payload...> 03
    let mut r = Reader::new(body, endian);
    let _ver = r.read_chunk_header()?;
    r.skip(2)?; // "II" or "MM"
    r.skip(16)?; // GUID
    let _outer_len = r.read_u32()?;
    let payload_len = r.read_u32()? as usize;
    let avail = r.remaining().min(payload_len);
    Ok(&body[r.pos()..r.pos() + avail])
}

/// Avid Tracker Manager (`TKMN`) -> `TKDS` (data set) + `TKPS` (point associations).
#[derive(Debug, Clone)]
pub struct TrackerBundle {
    pub shape_id: u32,
    pub point_name: String,
    pub x_curve: Vec<PrclPoint>,
    pub y_curve: Vec<PrclPoint>,
}

pub fn parse_tracker_manager(doc: &AObjDoc, tkmn_ref: u32) -> Vec<TrackerBundle> {
    let mut out = Vec::new();
    let Some(tkmn) = doc.get(tkmn_ref) else {
        return out;
    };
    if &tkmn.class_id != b"TKMN" {
        return out;
    }
    let mut r = Reader::new(&tkmn.body, doc.endian);
    if r.read_chunk_header().is_err() {
        return out;
    }
    let Ok(tkds_ref) = r.read_u32() else {
        return out;
    };
    let Ok(tkps_ref) = r.read_u32() else {
        return out;
    };

    // Parse TKDS -> list of TKDA refs
    let mut tkda_refs = Vec::new();
    if let Some(tkds) = doc.get(tkds_ref)
        && &tkds.class_id == b"TKDS"
    {
        let mut dr = Reader::new(&tkds.body, doc.endian);
        if dr.read_chunk_header().is_ok()
            && let Ok(cnt) = dr.read_u32()
        {
            for _ in 0..cnt.min(64) {
                if let Ok(rf) = dr.read_u32() {
                    tkda_refs.push(rf);
                }
            }
        }
    }

    // Parse TKPS -> list of TKPA refs (each links a BZFX shape_id to a tracker index)
    let mut shape_ids_by_tracker: Vec<(u32, usize)> = Vec::new();
    if let Some(tkps) = doc.get(tkps_ref)
        && &tkps.class_id == b"TKPS"
    {
        let mut pr = Reader::new(&tkps.body, doc.endian);
        if pr.read_chunk_header().is_ok()
            && let Ok(hdr_len) = pr.read_u16()
            && pr.skip(hdr_len as usize).is_ok()
            && let Ok(cnt) = pr.read_u32()
        {
            for _ in 0..cnt.min(64) {
                if let Ok(tkpa_ref) = pr.read_u32()
                    && let Some(tkpa) = doc.get(tkpa_ref)
                    && &tkpa.class_id == b"TKPA"
                    && tkpa.body.len() >= 18
                {
                    let mut ar = Reader::new(&tkpa.body, doc.endian);
                    if ar.skip(14).is_ok()
                        && let Ok(shape_id) = ar.read_u32()
                    {
                        shape_ids_by_tracker.push((shape_id, 0));
                    }
                }
            }
        }
    }

    // Parse each TKDA -> point_name + PRCL refs (first two PRCLs are X and Y)
    for (idx, tkda_ref) in tkda_refs.iter().enumerate() {
        let Some(tkda) = doc.get(*tkda_ref) else {
            continue;
        };
        if &tkda.class_id != b"TKDA" {
            continue;
        }
        let mut tr = Reader::new(&tkda.body, doc.endian);
        if tr.read_chunk_header().is_err() {
            continue;
        }
        let Ok(hdr_len) = tr.read_u16() else {
            continue;
        };
        let hdr_start = tr.pos();
        // Extract point name inside header (offset +18 from hdr_start: u16 len + ASCII)
        let mut point_name = format!("Tracker {}", idx + 1);
        if hdr_len >= 22 {
            tr.set_pos(hdr_start + 18);
            if let Ok(s) = tr.read_string_u16()
                && !s.trim().is_empty()
            {
                point_name = s;
            }
        }
        // Jump past header: after hdr_start + hdr_len comes 4 bytes + u16 n_prcl + n_prcl * u32!
        // In TKDA #34: hdr_start=4, hdr_len=0x38 (56) -> 4+56=60 (0x3c),
        // bytes 0x3c..0x40 = `00 00 01 00`, 0x40..0x42 = `0b 00` (11), 0x42.. = 11 u32 PRCL refs!
        let list_off = hdr_start + hdr_len as usize + 4;
        if list_off + 2 > tkda.body.len() {
            continue;
        }
        tr.set_pos(list_off);
        let Ok(n_prcl) = tr.read_u16() else {
            continue;
        };
        let mut prcl_refs = Vec::new();
        for _ in 0..n_prcl.min(32) {
            if let Ok(rf) = tr.read_u32() {
                prcl_refs.push(rf);
            }
        }
        if prcl_refs.len() < 2 {
            continue;
        }
        let x_curve = doc
            .get(prcl_refs[0])
            .filter(|o| &o.class_id == b"PRCL")
            .and_then(|o| parse_prcl(&o.body, doc.endian).ok())
            .map(|p| p.points)
            .unwrap_or_default();
        let y_curve = doc
            .get(prcl_refs[1])
            .filter(|o| &o.class_id == b"PRCL")
            .and_then(|o| parse_prcl(&o.body, doc.endian).ok())
            .map(|p| p.points)
            .unwrap_or_default();
        if x_curve.is_empty() || y_curve.is_empty() {
            continue;
        }
        let shape_id = shape_ids_by_tracker
            .iter()
            .find(|(_, ti)| *ti == idx)
            .or_else(|| shape_ids_by_tracker.get(idx))
            .map(|(sid, _)| *sid)
            .unwrap_or(0);
        out.push(TrackerBundle {
            shape_id,
            point_name,
            x_curve,
            y_curve,
        });
    }

    out
}

/// Avid `CDCI` (Compressed Digital Color Image video media descriptor).
#[derive(Debug, Clone)]
pub struct CdciInfo {
    pub locator_ref: u32,
    pub edit_rate: f64,
    pub length: u32,
    pub width: u32,
    pub height: u32,
    pub interlaced: bool,
    pub codec_tag: Option<String>,
}

pub fn parse_cdci(body: &[u8], endian: Endian) -> NleResult<CdciInfo> {
    let mut r = Reader::new(body, endian);
    // MDES base (02 03): u8 unk, u32 locator_ref, u32 unk, u8 unk
    let _mdes_ver = r.read_chunk_header()?;
    let _u0 = r.read_u8()?;
    let locator_ref = r.read_u32()?;
    let _u1 = r.read_u32()?;
    let _u2 = r.read_u8()?;
    let _ = r.read_tagged_props();

    // MDFL base (02 03): u32 rate_int, u16 rate_frac, u32 length, u32 unk, u16 unk
    let _mdfl_ver = r.read_chunk_header()?;
    let rate_int = r.read_u32()? as f64;
    let rate_frac = r.read_u16()? as f64 / 65536.0;
    let length = r.read_u32()?;
    let _u3 = r.read_u32()?;
    let _u4 = r.read_u16()?;
    let _ = r.read_tagged_props();

    // DIDP / CDCI video dimensions (02 02):
    // stored_height (u32), stored_width (u32), sampled_height (u32), sampled_width (u32),
    // sampled_x (i32), sampled_y (i32), display_height (u32), display_width (u32),
    // display_x (i32), display_y (i32), frame_layout (u16)
    let _didp_ver = r.read_chunk_header()?;
    let stored_h = r.read_u32()?;
    let stored_w = r.read_u32()?;
    let _sampled_h = r.read_u32()?;
    let _sampled_w = r.read_u32()?;
    let _sx = r.read_i32()?;
    let _sy = r.read_i32()?;
    let disp_h = r.read_u32()?;
    let disp_w = r.read_u32()?;
    let _dx = r.read_i32()?;
    let _dy = r.read_i32()?;
    let frame_layout = r.read_u16()?;

    // Frame layout 1 = SeparateFields / 3 = MixedFields -> stored height is 1 field (e.g. 540 for 1080i)
    let interlaced = matches!(frame_layout, 1 | 3 | 4);
    let w = if disp_w > 0 { disp_w } else { stored_w };
    let raw_h = if disp_h > 0 { disp_h } else { stored_h };
    let h = if interlaced && raw_h <= 576 {
        raw_h * 2
    } else {
        raw_h
    };

    // Check for 4CC codec tag (e.g. "AVHD" / "DHVA", "DNxH", etc.) in the remaining bytes
    let codec_tag = if body.contains(&b'A') && body.windows(4).any(|w| w == b"DHVA" || w == b"AVHD")
    {
        Some("DNxHD / AVHD".to_string())
    } else {
        None
    };

    Ok(CdciInfo {
        locator_ref,
        edit_rate: rate_int + rate_frac,
        length,
        width: w,
        height: h,
        interlaced,
        codec_tag,
    })
}

/// Avid `PCMA` (PCM audio media descriptor).
#[derive(Debug, Clone)]
pub struct PcmaInfo {
    pub locator_ref: u32,
    pub sample_rate: u32,
    pub sample_count: u32,
}

pub fn parse_pcma(body: &[u8], endian: Endian) -> NleResult<PcmaInfo> {
    let mut r = Reader::new(body, endian);
    let _mdes_ver = r.read_chunk_header()?;
    let _u0 = r.read_u8()?;
    let locator_ref = r.read_u32()?;
    let _u1 = r.read_u32()?;
    let _u2 = r.read_u8()?;
    let _ = r.read_tagged_props();

    let _mdfl_ver = r.read_chunk_header()?;
    let sample_rate = r.read_u32()?;
    let _frac = r.read_u16()?;
    let sample_count = r.read_u32()?;
    Ok(PcmaInfo {
        locator_ref,
        sample_rate,
        sample_count,
    })
}

/// Extract locator ref from a plain `MDES` or `MDFL` descriptor.
pub fn parse_mdes_locator_ref(body: &[u8], endian: Endian) -> Option<u32> {
    let mut r = Reader::new(body, endian);
    r.read_chunk_header().ok()?;
    let _u0 = r.read_u8().ok()?;
    let loc = r.read_u32().ok()?;
    if loc > 0 { Some(loc) } else { None }
}

/// Extract file path from an Avid `FILE` locator object.
pub fn parse_file_locator(body: &[u8], endian: Endian) -> Option<String> {
    let mut r = Reader::new(body, endian);
    let _ver = r.read_chunk_header().ok()?;
    let _flags = r.read_u16().ok()?;
    let props = r.read_tagged_props().ok()?;
    // Prefer prop 2 (full UTF-8 path) then prop 1 (POSIX/UTF-8 path)
    for pid in [2_u8, 1_u8] {
        if let Some(vals) = props.get(&pid)
            && let Some(raw) = vals.first().and_then(TaggedValue::as_str)
        {
            let cleaned = raw.trim_matches('\0').trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

/// Parsed `.avp` project metadata (referenced `.avb` bin paths + project raster attributes).
#[derive(Debug, Clone, Default)]
pub struct AvpProjectInfo {
    pub raster_width: Option<u32>,
    pub project_type: Option<i32>,
    pub bin_paths: Vec<String>,
}

pub fn parse_avp_bytes(data: &[u8]) -> NleResult<AvpProjectInfo> {
    let doc = AObjDoc::parse(data)?;
    let mut info = AvpProjectInfo::default();
    for (_id, obj) in doc.iter_objects() {
        match &obj.class_id {
            b"FILE" => {
                if let Some(p) = parse_file_locator(&obj.body, doc.endian)
                    && p.to_ascii_lowercase().ends_with(".avb")
                    && !info.bin_paths.contains(&p)
                {
                    info.bin_paths.push(p);
                }
            }
            b"ATTR" => {
                if let Ok(attrs) = parse_attr_body(&obj.body, doc.endian) {
                    if let Some(w) = attrs.get("PRJ_HDRASTER_WIDTH").and_then(AttrValue::as_i32)
                        && w > 0
                    {
                        info.raster_width = Some(w as u32);
                    }
                    if let Some(pt) = attrs.get("PRJ_PROJ_TYPE").and_then(AttrValue::as_i32) {
                        info.project_type = Some(pt);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(info)
}

/// Parse an Avid `Settings.xml` file for format strings (e.g. `"1080i//50"`) if present.
pub fn parse_settings_format_hint(xml: &str) -> Option<(u32, u32, f64)> {
    // Look for `<AvProp ... name="OMFI:ATTB:StringAttribute" ...>1080i//50</AvProp>`
    let cleaned = nle_core::strip_safe_xml_doctype(xml).ok()?;
    let doc = roxmltree::Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;
    for node in doc.descendants() {
        if node.tag_name().name() == "AvProp"
            && let Some(text) = node.text()
            && let Some(parsed) = parse_avid_format_string(text)
        {
            return Some(parsed);
        }
    }
    None
}

/// Parse Avid format strings like `"HD 1080i/50"`, `"1080i//50"`, `"HD 1080p/25"`, `"UHD 2160p/23.976"`, `"HD 720p/59.94"`.
pub fn parse_avid_format_string(raw: &str) -> Option<(u32, u32, f64)> {
    let s = raw.trim().to_ascii_lowercase();
    let has_token = |needle: &str| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == needle)
    };
    let (w, h, interlaced) = if s.contains("2160") {
        (3840, 2160, false)
    } else if s.contains("1080i") {
        (1920, 1080, true)
    } else if s.contains("1080") {
        (1920, 1080, false)
    } else if s.contains("720") {
        (1280, 720, false)
    } else if has_token("pal") || has_token("576i") || has_token("576p") || has_token("576") {
        (720, 576, has_token("576i") || s.contains("pal/50") || s.contains("25i"))
    } else if has_token("ntsc") || has_token("486i") || has_token("486p") || has_token("486") {
        (720, 486, has_token("486i") || s.contains("ntsc/59") || s.contains("30i"))
    } else {
        return None;
    };

    // Extract trailing rate after '/'
    let fps = s
        .rsplit('/')
        .next()
        .and_then(|part| {
            let num: String = part
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            num.parse::<f64>().ok()
        })
        .map(|rate| {
            // Interlaced field rates (50i -> 25 fps, 59.94i / 60i -> 29.97 / 30 fps)
            if interlaced && rate >= 49.0 {
                rate * 0.5
            } else {
                rate
            }
        })
        .unwrap_or(25.0);

    Some((w, h, fps))
}
