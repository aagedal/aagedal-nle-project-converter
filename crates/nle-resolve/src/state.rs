use crate::binary::{
    ProtoField, ProtoValue, decode_keyed_fields, decode_protobuf, decode_wrapper_bytes,
    encode_protobuf, encode_utf16be, hex_decode, hex_encode, read_varint, write_varint,
};
use nle_core::{ColorConfig, Marker, MarkerScope, NleError, NleResult};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Premiere Pro label preset index (0..=15) -> Resolve clip color enum.
pub fn premiere_label_to_resolve_color(preset_index: u8) -> Option<u32> {
    match preset_index {
        0 => Some(15),
        1 => Some(13),
        2 => Some(11),
        3 => Some(5),
        4 => Some(12),
        5 => Some(9),
        6 => Some(8),
        7 => Some(10),
        8 => Some(4),
        9 => Some(3),
        10 => Some(2),
        11 => Some(14),
        12 => Some(6),
        13 => Some(1),
        14 => Some(7),
        15 => Some(16),
        _ => None,
    }
}

/// Resolve clip color enum (1..=16) -> Premiere Pro label preset index (0..=15).
pub fn resolve_color_to_premiere_label(resolve_color: u32) -> Option<u8> {
    match resolve_color {
        1 => Some(13),
        2 => Some(10),
        3 => Some(9),
        4 => Some(8),
        5 => Some(3),
        6 => Some(12),
        7 => Some(14),
        8 => Some(6),
        9 => Some(5),
        10 => Some(7),
        11 => Some(2),
        12 => Some(4),
        13 => Some(1),
        14 => Some(11),
        15 => Some(0),
        16 => Some(15),
        _ => None,
    }
}

/// Resolve `Sm2MpFolder/<ColorTag>` -> `(label_name, preset_index)` (ignoring `FOLDER_COLOR_NONE`).
pub fn resolve_folder_color_to_label(color_tag: &str) -> Option<(String, u8)> {
    let tag = color_tag.trim();
    if tag.is_empty() || tag.eq_ignore_ascii_case("FOLDER_COLOR_NONE") {
        return None;
    }
    let preset = match tag.to_ascii_uppercase().as_str() {
        "FOLDER_COLOR_ORANGE" => 13,
        "FOLDER_COLOR_APRICOT" => 10,
        "FOLDER_COLOR_YELLOW" => 9,
        "FOLDER_COLOR_LIME" => 8,
        "FOLDER_COLOR_OLIVE" => 3,
        "FOLDER_COLOR_GREEN" => 12,
        "FOLDER_COLOR_TEAL" => 14,
        "FOLDER_COLOR_NAVY" => 6,
        "FOLDER_COLOR_BLUE" => 5,
        "FOLDER_COLOR_PURPLE" => 7,
        "FOLDER_COLOR_VIOLET" => 2,
        "FOLDER_COLOR_PINK" => 4,
        "FOLDER_COLOR_TAN" => 1,
        "FOLDER_COLOR_BEIGE" => 11,
        "FOLDER_COLOR_BROWN" => 0,
        "FOLDER_COLOR_CHOCOLATE" => 15,
        _ => return Some((tag.to_string(), 7)),
    };
    Some((tag.to_string(), preset))
}

/// Canonical label preset index (`0..=15`) -> Resolve `Sm2MpFolder/<ColorTag>`.
pub fn label_preset_to_resolve_folder_color(preset: u8) -> &'static str {
    match premiere_label_to_resolve_color(preset) {
        Some(1) => "FOLDER_COLOR_ORANGE",
        Some(2) => "FOLDER_COLOR_APRICOT",
        Some(3) => "FOLDER_COLOR_YELLOW",
        Some(4) => "FOLDER_COLOR_LIME",
        Some(5) => "FOLDER_COLOR_OLIVE",
        Some(6) => "FOLDER_COLOR_GREEN",
        Some(7) => "FOLDER_COLOR_TEAL",
        Some(8) => "FOLDER_COLOR_NAVY",
        Some(9) => "FOLDER_COLOR_BLUE",
        Some(10) => "FOLDER_COLOR_PURPLE",
        Some(11) => "FOLDER_COLOR_VIOLET",
        Some(12) => "FOLDER_COLOR_PINK",
        Some(13) => "FOLDER_COLOR_TAN",
        Some(14) => "FOLDER_COLOR_BEIGE",
        Some(15) => "FOLDER_COLOR_BROWN",
        Some(16) => "FOLDER_COLOR_CHOCOLATE",
        _ => "FOLDER_COLOR_NONE",
    }
}

fn marker_color_bits(color: &str) -> u64 {
    match color.to_ascii_lowercase().as_str() {
        "cyan" | "teal" => 4,
        "green" => 8,
        "yellow" => 16,
        "red" => 32,
        "pink" => 64,
        "purple" => 128,
        "fuchsia" => 512,
        "rose" => 1024,
        "lavender" => 2048,
        "sky" => 4096,
        "mint" => 8192,
        "lemon" => 16384,
        "sand" | "orange" => 32768,
        "cocoa" => 65536,
        "cream" | "white" => 131072,
        _ => 2, // Blue default
    }
}

fn marker_color_from_bits(bits: u64) -> String {
    match bits {
        4 => "Cyan",
        8 => "Green",
        16 => "Yellow",
        32 => "Red",
        64 => "Pink",
        128 => "Purple",
        512 => "Fuchsia",
        1024 => "Rose",
        2048 => "Lavender",
        4096 => "Sky",
        8192 => "Mint",
        16384 => "Lemon",
        32768 => "Sand",
        65536 => "Cocoa",
        131072 => "Cream",
        _ => "Blue",
    }
    .to_string()
}

/// Decode Resolve `Sm2SequenceLockableBlob` / `Sm2TiItemLockableBlob` `FieldsBlob` hex
/// (supporting both `0x80` raw and `0x81` zstd) into `(markers, clip_color_enum)`.
pub fn decode_lockable_blob(
    fields_blob_hex: &str,
    scope: MarkerScope,
) -> (Vec<Marker>, Option<u32>) {
    let Ok(raw) = hex_decode(fields_blob_hex) else {
        return (Vec::new(), None);
    };
    let Ok(entries) = decode_keyed_fields(&raw) else {
        return (Vec::new(), None);
    };
    let Some(blob_data) = entries
        .into_iter()
        .find(|(k, _, _)| k == "BlobData")
        .map(|(_, _, v)| v)
    else {
        return (Vec::new(), None);
    };
    let Ok(proto_bytes) = decode_wrapper_bytes(&blob_data) else {
        return (Vec::new(), None);
    };
    let Ok(top_fields) = decode_protobuf(&proto_bytes) else {
        return (Vec::new(), None);
    };

    let mut markers = Vec::new();
    let mut clip_color: Option<u32> = None;

    for f in top_fields {
        match (f.number, f.value) {
            (2, ProtoValue::Bytes(container_bytes)) => {
                let Ok(c_fields) = decode_protobuf(&container_bytes) else {
                    continue;
                };
                for cf in c_fields {
                    if cf.number != 2 {
                        continue;
                    }
                    let ProtoValue::Bytes(entry_bytes) = cf.value else {
                        continue;
                    };
                    if let Some(m) = decode_marker_entry(&entry_bytes, scope) {
                        markers.push(m);
                    }
                }
            }
            (5, ProtoValue::Varint(v)) => {
                let c = (v / 2) as u32;
                if c > 0 {
                    clip_color = Some(c);
                }
            }
            _ => {}
        }
    }

    markers.sort_by_key(|m| m.frame);
    (markers, clip_color)
}

fn decode_marker_entry(entry_bytes: &[u8], scope: MarkerScope) -> Option<Marker> {
    let fields = decode_protobuf(entry_bytes).ok()?;
    let mut frame: Option<i64> = None;
    let mut wrapped: Option<Vec<u8>> = None;

    for f in fields {
        match (f.number, f.value) {
            (1, ProtoValue::Bytes(key_bytes)) => {
                if let Ok(kfields) = decode_protobuf(&key_bytes) {
                    for kf in kfields {
                        if kf.number == 1
                            && let ProtoValue::Varint(v) = kf.value
                        {
                            frame = Some((v / 2) as i64);
                        }
                    }
                }
            }
            (2, ProtoValue::Bytes(w)) => wrapped = Some(w),
            _ => {}
        }
    }

    let frame = frame?;
    let wrapped = wrapped?;
    if wrapped.len() < 8 {
        return None;
    }
    // 8-byte header [ver: u32be][len: u32be] followed by protobuf field 1 marker body
    let body_msg = decode_protobuf(&wrapped[8..]).ok()?;
    let body_bytes = body_msg
        .into_iter()
        .find_map(|f| match (f.number, f.value) {
            (1, ProtoValue::Bytes(b)) => Some(b),
            _ => None,
        })?;
    let body_fields = decode_protobuf(&body_bytes).ok()?;

    let mut color = "Blue".to_string();
    let mut keywords: Vec<String> = Vec::new();
    let mut strings: Vec<String> = Vec::new();
    for bf in body_fields {
        match (bf.number, bf.value) {
            (1, ProtoValue::Varint(bits)) => color = marker_color_from_bits(bits),
            (2, ProtoValue::Bytes(b)) => {
                let kw = String::from_utf8_lossy(&b).trim().to_string();
                if !kw.is_empty() && !keywords.contains(&kw) {
                    keywords.push(kw);
                }
            }
            (3, ProtoValue::Bytes(b)) => {
                strings.push(String::from_utf8_lossy(&b).into_owned());
            }
            _ => {}
        }
    }

    let comment = strings.first().cloned().unwrap_or_default();
    let duration_frames = strings
        .get(1)
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(1)
        .max(1);
    let name = strings.get(2).cloned().unwrap_or_default();

    Some(Marker {
        frame,
        duration_frames,
        name,
        comment,
        color,
        scope,
        keywords,
        ..Default::default()
    })
}

fn length_field(field_num: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(((field_num as u64) << 3) | 2, &mut out);
    write_varint(bytes.len() as u64, &mut out);
    out.extend_from_slice(bytes);
    out
}

/// Build the inner protobuf bytes for Resolve marker map field `2` (merging same-frame markers).
fn encode_markers_proto_field(markers: &[Marker]) -> Vec<u8> {
    let mut by_frame: BTreeMap<i64, Marker> = BTreeMap::new();
    for m in markers {
        let frame = m.frame.max(0);
        by_frame
            .entry(frame)
            .and_modify(|existing| {
                if !m.name.is_empty() && !existing.name.contains(&m.name) {
                    if existing.name.is_empty() {
                        existing.name = m.name.clone();
                    } else {
                        existing.name = format!("{} + {}", existing.name, m.name);
                    }
                }
                if !m.comment.is_empty() {
                    if existing.comment.is_empty() {
                        existing.comment = m.comment.clone();
                    } else {
                        existing.comment = format!("{}\n{}", existing.comment, m.comment);
                    }
                }
                existing.duration_frames = existing.duration_frames.max(m.duration_frames);
                for kw in &m.keywords {
                    let trimmed = kw.trim();
                    if !trimmed.is_empty() && !existing.keywords.iter().any(|k| k == trimmed) {
                        existing.keywords.push(trimmed.to_string());
                    }
                }
            })
            .or_insert_with(|| Marker { frame, ..m.clone() });
    }

    let mut entries = Vec::new();
    for (frame, m) in by_frame {
        let frame = frame as u64;
        let dur = m.duration_frames.max(1);
        let color_bits = marker_color_bits(&m.color);

        let mut body = Vec::new();
        write_varint(8, &mut body);
        write_varint(color_bits, &mut body);
        for kw in &m.keywords {
            let trimmed = kw.trim();
            if !trimmed.is_empty() {
                body.extend_from_slice(&length_field(2, trimmed.as_bytes()));
            }
        }
        body.extend_from_slice(&length_field(3, m.comment.as_bytes()));
        body.extend_from_slice(&length_field(3, dur.to_string().as_bytes()));
        body.extend_from_slice(&length_field(3, m.name.as_bytes()));

        let marker_msg = length_field(1, &body);
        let mut wrapped = Vec::with_capacity(8 + marker_msg.len());
        wrapped.extend_from_slice(&2u32.to_be_bytes());
        wrapped.extend_from_slice(&(marker_msg.len() as u32).to_be_bytes());
        wrapped.extend_from_slice(&marker_msg);

        let mut key_inner = Vec::new();
        write_varint(8, &mut key_inner);
        write_varint(frame * 2, &mut key_inner);
        let key = length_field(1, &key_inner);

        let mut entry = key;
        entry.extend_from_slice(&length_field(2, &wrapped));
        entries.extend_from_slice(&length_field(2, &entry));
    }

    length_field(2, &entries)
}

fn wrap_lockable_blob_hex(proto: &[u8]) -> String {
    let mut blob_data = Vec::with_capacity(9 + proto.len());
    blob_data.extend_from_slice(&10001u32.to_be_bytes());
    blob_data.extend_from_slice(&((proto.len() + 1) as u32).to_be_bytes());
    blob_data.push(0x80);
    blob_data.extend_from_slice(proto);

    let key = encode_utf16be("BlobData");
    let mut fields_blob = Vec::new();
    fields_blob.extend_from_slice(&1u32.to_be_bytes());
    fields_blob.extend_from_slice(&1u32.to_be_bytes());
    fields_blob.extend_from_slice(&(key.len() as u32).to_be_bytes());
    fields_blob.extend_from_slice(&key);
    fields_blob.extend_from_slice(&12u32.to_be_bytes());
    fields_blob.push(0);
    fields_blob.extend_from_slice(&(blob_data.len() as u32).to_be_bytes());
    fields_blob.extend_from_slice(&blob_data);
    hex_encode(&fields_blob)
}

/// Encode Resolve 21 sequence markers into `Sm2SequenceLockableBlob.FieldsBlob` hex.
/// DaVinci Resolve keys timeline markers by frame, so multiple markers landing on the
/// same frame are merged into one combined marker rather than silently overwriting each other.
pub fn encode_timeline_markers(markers: &[Marker]) -> String {
    let proto = encode_markers_proto_field(markers);
    wrap_lockable_blob_hex(&proto)
}

pub fn sequence_lockable_blob_xml(sequence_db_id: &str, markers: &[Marker]) -> String {
    let fields_blob = encode_timeline_markers(markers);
    let blob_id = Uuid::new_v4();
    let owner = nle_core::xml_escape(sequence_db_id);
    format!(
        "<Element><Sm2SequenceLockableBlob DbId=\"{blob_id}\"><FieldsBlob>{fields_blob}</FieldsBlob><BlobOwner>{owner}</BlobOwner><DbSavedTime>0</DbSavedTime></Sm2SequenceLockableBlob></Element>"
    )
}

/// Encode a Resolve `Sm2TiItemLockableBlob` combining optional per-clip markers (field 2)
/// and optional clip label color enum (field 5) into a single blob.
pub fn clip_item_lockable_blob_xml(
    clip_db_id: &str,
    markers: &[Marker],
    resolve_color: Option<u32>,
) -> Option<String> {
    if markers.is_empty() && resolve_color.is_none() {
        return None;
    }
    let mut proto = Vec::new();
    if !markers.is_empty() {
        proto.extend_from_slice(&encode_markers_proto_field(markers));
    }
    if let Some(color) = resolve_color {
        proto.extend_from_slice(&encode_protobuf(&[ProtoField::varint(
            5,
            (color as u64) * 2,
        )]));
    }
    let hex = wrap_lockable_blob_hex(&proto);
    let blob_id = Uuid::new_v4();
    let owner = nle_core::xml_escape(clip_db_id);
    Some(format!(
        "<Element><Sm2TiItemLockableBlob DbId=\"{blob_id}\"><FieldsBlob>{hex}</FieldsBlob><BlobOwner>{owner}</BlobOwner><DbSavedTime>0</DbSavedTime></Sm2TiItemLockableBlob></Element>"
    ))
}

pub fn clip_color_lockable_blob_xml(clip_db_id: &str, resolve_color: u32) -> String {
    clip_item_lockable_blob_xml(clip_db_id, &[], Some(resolve_color))
        .expect("resolve_color is Some")
}

/// Resolve standard MediaPoolItem metadata enum IDs (verified in Resolve Studio 21.2).
pub fn resolve_meta_enum_to_name(enum_id: u64) -> Option<&'static str> {
    match enum_id {
        24 => Some("Date Recorded"),
        64 => Some("Description"),
        65 => Some("Comments"),
        66 => Some("Scene"),
        67 => Some("Shot"),
        68 => Some("Take"),
        69 => Some("Angle"),
        74 => Some("Keywords"),
        77 => Some("Good Take"),
        78 => Some("Shoot Day"),
        80 => Some("Camera #"),
        81 => Some("Roll/Card"),
        82 => Some("Reel Number"),
        83 => Some("Clip Number"),
        85 => Some("Episode #"),
        86 => Some("Episode Name"),
        88 => Some("Location"),
        89 => Some("Unit Name"),
        93 => Some("Rating"),
        96 => Some("Camera Manufacturer"),
        97 => Some("Camera Type"),
        98 => Some("Camera Serial #"),
        100 => Some("Camera Notes"),
        104 => Some("Camera FPS"),
        105 => Some("Shutter Type"),
        107 => Some("ISO"),
        108 => Some("White Balance Kelvin"),
        109 => Some("White Balance Tint"),
        110 => Some("Camera Model"),
        112 => Some("Camera Firmware"),
        113 => Some("Color Space"),
        115 => Some("LUT Used"),
        116 => Some("Lens Type"),
        117 => Some("Lens Number"),
        118 => Some("Lens Notes"),
        134 => Some("Shutter Angle"),
        135 => Some("Shutter"),
        144 => Some("PAR Notes"),
        146 => Some("Aspect Ratio"),
        147 => Some("Gamma Notes"),
        148 => Some("Color Space Notes"),
        157 => Some("Colorist Notes"),
        211 => Some("Audio Notes"),
        304 => Some("Production Name"),
        336 => Some("Director"),
        _ => None,
    }
}

/// Map canonical clip metadata field name to Resolve's `BtMetadataLockableBlob` enum ID.
pub fn name_to_resolve_meta_enum(name: &str) -> Option<u64> {
    match name.trim().to_ascii_lowercase().as_str() {
        "date recorded" => Some(24),
        "description" => Some(64),
        "comments" | "comment" => Some(65),
        "scene" => Some(66),
        "shot" => Some(67),
        "take" => Some(68),
        "angle" => Some(69),
        "keywords" | "keyword" => Some(74),
        "good take" | "good" => Some(77),
        "shoot day" => Some(78),
        "camera #" | "camera" => Some(80),
        "roll/card" | "roll" | "camera roll" => Some(81),
        "reel number" | "reel #" => Some(82),
        "clip number" | "clip #" => Some(83),
        "episode #" | "episode number" => Some(85),
        "episode name" | "episode" => Some(86),
        "location" => Some(88),
        "unit name" | "unit" => Some(89),
        "rating" | "star rating" => Some(93),
        "camera manufacturer" => Some(96),
        "camera type" => Some(97),
        "camera serial #" => Some(98),
        "camera notes" => Some(100),
        "camera fps" => Some(104),
        "shutter type" => Some(105),
        "iso" => Some(107),
        "white balance kelvin" => Some(108),
        "white balance tint" => Some(109),
        "camera model" => Some(110),
        "camera firmware" => Some(112),
        "color space" => Some(113),
        "lut used" => Some(115),
        "lens type" => Some(116),
        "lens number" | "lens #" => Some(117),
        "lens notes" => Some(118),
        "shutter angle" => Some(134),
        "shutter" => Some(135),
        "par notes" => Some(144),
        "aspect ratio" | "aspect ratio notes" => Some(146),
        "gamma notes" => Some(147),
        "color space notes" => Some(148),
        "colorist notes" => Some(157),
        "audio notes" => Some(211),
        "production name" => Some(304),
        "director" => Some(336),
        _ => None,
    }
}

/// Normalize Resolve `Good Take` (`id=77`) values (`"1"` = true, `"2"` = false) for canonical IR.
fn normalize_resolve_good_take_read(raw: &str) -> String {
    match raw.trim() {
        "1" => "true".to_string(),
        "2" => "false".to_string(),
        other => other.to_string(),
    }
}

/// Encode canonical `Good Take` (`"true"`/`"false"`) into Resolve enum `77` (`"1"`/`"2"`).
fn normalize_resolve_good_take_write(val: &str) -> String {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => "1".to_string(),
        "false" | "2" | "0" | "no" => "2".to_string(),
        _ => val.trim().to_string(),
    }
}

/// Encode Resolve 21.2 `BtMetadataLockableBlob` XML for a Media Pool clip's standard metadata
/// (`f2` enum entries) and third-party/custom metadata (`f4` string key-value entries).
/// `info_db_id` must be the `DbId` of the clip's `<BtVideoInfo>` (or `<BtAudioInfo>` for audio-only).
pub fn media_metadata_lockable_blob_xml(
    info_db_id: &str,
    std_meta: &BTreeMap<String, String>,
    custom_meta: &BTreeMap<String, String>,
) -> Option<String> {
    if info_db_id.is_empty() || (std_meta.is_empty() && custom_meta.is_empty()) {
        return None;
    }

    let mut std_by_enum: BTreeMap<u64, String> = BTreeMap::new();
    let mut extra_third_party: BTreeMap<String, String> = custom_meta.clone();

    for (k, v) in std_meta {
        if v.is_empty() {
            continue;
        }
        if let Some(eid) = name_to_resolve_meta_enum(k) {
            let encoded = if eid == 77 {
                normalize_resolve_good_take_write(v)
            } else {
                v.clone()
            };
            std_by_enum.entry(eid).or_insert(encoded);
        } else if k.eq_ignore_ascii_case("log note") {
            std_by_enum.entry(65).or_insert_with(|| v.clone());
            extra_third_party
                .entry("Column.Intrinsic.LogNote".to_string())
                .or_insert_with(|| v.clone());
        } else if k.eq_ignore_ascii_case("hide") {
            extra_third_party
                .entry("Column.PropertyBool.Hide".to_string())
                .or_insert_with(|| v.clone());
        } else if k.eq_ignore_ascii_case("tape name") {
            // Native Resolve MAM/Premiere interop convention for tape/reel name in ThirdPartyMetadata.
            extra_third_party
                .entry("Column.Intrinsic.TapeName".to_string())
                .or_insert_with(|| v.clone());
        } else {
            // Preserve unmapped file metadata fields in ThirdPartyMetadata so nothing is lost.
            extra_third_party
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
    }

    if std_by_enum.is_empty() && extra_third_party.is_empty() {
        return None;
    }

    let mut inner = Vec::new();
    for (eid, val) in &std_by_enum {
        let entry = encode_protobuf(&[
            ProtoField::varint(1, *eid),
            ProtoField::bytes(2, val.as_bytes().to_vec()),
        ]);
        inner.extend_from_slice(&length_field(2, &entry));
    }
    for (k, v) in &extra_third_party {
        if k.is_empty() {
            continue;
        }
        let entry = encode_protobuf(&[
            ProtoField::bytes(1, k.as_bytes().to_vec()),
            ProtoField::bytes(2, v.as_bytes().to_vec()),
        ]);
        inner.extend_from_slice(&length_field(4, &entry));
    }

    // 8-byte BtMetadata header: [1_000_001 (0x000f4241): u32be][inner_len: u32be]
    let mut wrapped_inner = Vec::with_capacity(8 + inner.len());
    wrapped_inner.extend_from_slice(&1_000_001u32.to_be_bytes());
    wrapped_inner.extend_from_slice(&(inner.len() as u32).to_be_bytes());
    wrapped_inner.extend_from_slice(&inner);

    let proto = length_field(2, &wrapped_inner);
    let mut blob_data = Vec::with_capacity(9 + proto.len());
    blob_data.extend_from_slice(&10001u32.to_be_bytes());
    blob_data.extend_from_slice(&((proto.len() + 1) as u32).to_be_bytes());
    blob_data.push(0x80);
    blob_data.extend_from_slice(&proto);

    let key = encode_utf16be("BlobData");
    let mut fields_blob = Vec::new();
    fields_blob.extend_from_slice(&1u32.to_be_bytes());
    fields_blob.extend_from_slice(&1u32.to_be_bytes());
    fields_blob.extend_from_slice(&(key.len() as u32).to_be_bytes());
    fields_blob.extend_from_slice(&key);
    fields_blob.extend_from_slice(&12u32.to_be_bytes());
    fields_blob.push(0);
    fields_blob.extend_from_slice(&(blob_data.len() as u32).to_be_bytes());
    fields_blob.extend_from_slice(&blob_data);

    let hex = hex_encode(&fields_blob);
    let blob_id = Uuid::new_v4();
    let owner = nle_core::xml_escape(info_db_id);
    Some(format!(
        "<Element><BtMetadataLockableBlob DbId=\"{blob_id}\"><FieldsBlob>{hex}</FieldsBlob><BlobOwner>{owner}</BlobOwner><DbSavedTime>0</DbSavedTime></BtMetadataLockableBlob></Element>"
    ))
}

fn decode_bt_metadata_inner(
    wrapped: &[u8],
    std_meta: &mut BTreeMap<String, String>,
    custom_meta: &mut BTreeMap<String, String>,
) {
    if wrapped.len() < 8 {
        return;
    }
    let Ok(inner_fields) = decode_protobuf(&wrapped[8..]) else {
        return;
    };
    for inf in inner_fields {
        match (inf.number, inf.value) {
            (2, ProtoValue::Bytes(entry_bytes)) => {
                if let Ok(sub) = decode_protobuf(&entry_bytes) {
                    let mut eid: Option<u64> = None;
                    let mut val: Option<String> = None;
                    for sf in sub {
                        match (sf.number, sf.value) {
                            (1, ProtoValue::Varint(v)) => eid = Some(v),
                            (2, ProtoValue::Bytes(b)) => {
                                val = Some(String::from_utf8_lossy(&b).into_owned());
                            }
                            _ => {}
                        }
                    }
                    if let (Some(id), Some(v)) = (eid, val)
                        && !v.is_empty()
                        && let Some(name) = resolve_meta_enum_to_name(id)
                    {
                        let normalized = if id == 77 {
                            normalize_resolve_good_take_read(&v)
                        } else {
                            v
                        };
                        std_meta.insert(name.to_string(), normalized);
                    }
                }
            }
            (4, ProtoValue::Bytes(entry_bytes)) => {
                if let Ok(sub) = decode_protobuf(&entry_bytes) {
                    let mut k: Option<String> = None;
                    let mut v: Option<String> = None;
                    for sf in sub {
                        if let ProtoValue::Bytes(b) = sf.value {
                            match sf.number {
                                1 => k = Some(String::from_utf8_lossy(&b).into_owned()),
                                2 => v = Some(String::from_utf8_lossy(&b).into_owned()),
                                _ => {}
                            }
                        }
                    }
                    if let (Some(key), Some(val)) = (k, v)
                        && !key.is_empty()
                    {
                        if key == "Column.Intrinsic.TapeName" {
                            if !val.is_empty() {
                                std_meta.entry("Tape Name".to_string()).or_insert(val);
                            }
                        } else if key == "Column.Intrinsic.LogNote" {
                            if !val.is_empty() {
                                if std_meta.get("Comments").map(String::as_str)
                                    == Some(val.as_str())
                                {
                                    std_meta.remove("Comments");
                                }
                                std_meta.entry("Log Note".to_string()).or_insert(val);
                            }
                        } else if key == "Column.PropertyBool.Hide" {
                            if !val.is_empty() {
                                std_meta.entry("Hide".to_string()).or_insert(val);
                            }
                        } else {
                            custom_meta.insert(key, val);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Decode Resolve `BtMetadataLockableBlob` `FieldsBlob` hex (`0x80` raw or `0x81` zstd)
/// into `(standard_metadata, third_party_custom_metadata)`.
pub fn decode_media_metadata_blob(
    fields_blob_hex: &str,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut std_meta = BTreeMap::new();
    let mut custom_meta = BTreeMap::new();

    let Ok(raw) = hex_decode(fields_blob_hex) else {
        return (std_meta, custom_meta);
    };
    let Ok(entries) = decode_keyed_fields(&raw) else {
        return (std_meta, custom_meta);
    };
    let Some(blob_data) = entries
        .into_iter()
        .find(|(k, _, _)| k == "BlobData")
        .map(|(_, _, v)| v)
    else {
        return (std_meta, custom_meta);
    };
    let Ok(proto_bytes) = decode_wrapper_bytes(&blob_data) else {
        return (std_meta, custom_meta);
    };
    let Ok(top_fields) = decode_protobuf(&proto_bytes) else {
        return (std_meta, custom_meta);
    };

    for f in top_fields {
        if f.number != 2 {
            continue;
        }
        let ProtoValue::Bytes(wrapped) = f.value else {
            continue;
        };
        decode_bt_metadata_inner(&wrapped, &mut std_meta, &mut custom_meta);
    }

    (std_meta, custom_meta)
}

/// Decoded contents of a Resolve `Sm2MpItemLockableBlob` (`std_meta`, `custom_meta`,
/// `clip_color`, `source_clip_markers`).
pub type MpItemLockableBlobData = (
    BTreeMap<String, String>,
    BTreeMap<String, String>,
    Option<u32>,
    Vec<Marker>,
);

/// Decode Resolve `Sm2MpItemLockableBlob` `FieldsBlob` hex (`f2` source clip markers +
/// `f3` metadata blob + `f5` clip color) attached to MediaPool items such as
/// `Sm2MpMulticamClip`, `Sm2MpCompoundClip`, `Sm2MpVideoClip`, or `Sm2MpAudioClip`.
pub fn decode_mp_item_lockable_blob(fields_blob_hex: &str) -> MpItemLockableBlobData {
    let mut std_meta = BTreeMap::new();
    let mut custom_meta = BTreeMap::new();
    let mut clip_color: Option<u32> = None;
    let mut markers: Vec<Marker> = Vec::new();

    let Ok(raw) = hex_decode(fields_blob_hex) else {
        return (std_meta, custom_meta, clip_color, markers);
    };
    let Ok(entries) = decode_keyed_fields(&raw) else {
        return (std_meta, custom_meta, clip_color, markers);
    };
    let Some(blob_data) = entries
        .into_iter()
        .find(|(k, _, _)| k == "BlobData")
        .map(|(_, _, v)| v)
    else {
        return (std_meta, custom_meta, clip_color, markers);
    };
    let Ok(proto_bytes) = decode_wrapper_bytes(&blob_data) else {
        return (std_meta, custom_meta, clip_color, markers);
    };
    let Ok(top_fields) = decode_protobuf(&proto_bytes) else {
        return (std_meta, custom_meta, clip_color, markers);
    };

    for f in top_fields {
        match (f.number, f.value) {
            (2, ProtoValue::Bytes(container_bytes)) => {
                if let Ok(c_fields) = decode_protobuf(&container_bytes) {
                    for cf in c_fields {
                        if cf.number != 2 {
                            continue;
                        }
                        if let ProtoValue::Bytes(entry_bytes) = cf.value
                            && let Some(m) = decode_marker_entry(&entry_bytes, MarkerScope::Clip)
                        {
                            markers.push(m);
                        }
                    }
                }
            }
            (3, ProtoValue::Bytes(wrapped)) => {
                decode_bt_metadata_inner(&wrapped, &mut std_meta, &mut custom_meta);
            }
            (5, ProtoValue::Varint(v)) => {
                let c = (v / 2) as u32;
                if c > 0 {
                    clip_color = Some(c);
                }
            }
            _ => {}
        }
    }

    markers.sort_by_key(|m| m.frame);
    (std_meta, custom_meta, clip_color, markers)
}

/// Encode Resolve 21.2 `Sm2MpItemLockableBlob` XML for a Media Pool item's source clip markers
/// (`f2`) and/or clip color (`f5`).
/// `mp_item_db_id` must be the `DbId` of the `<Sm2MpVideoClip>` / `<Sm2MpAudioClip>`.
pub fn mp_item_lockable_blob_xml(
    mp_item_db_id: &str,
    markers: &[Marker],
    resolve_color: Option<u32>,
) -> Option<String> {
    let color = resolve_color.filter(|&c| c > 0);
    if mp_item_db_id.is_empty() || (markers.is_empty() && color.is_none()) {
        return None;
    }
    let mut proto = Vec::new();
    if !markers.is_empty() {
        proto.extend_from_slice(&encode_markers_proto_field(markers));
    }
    if let Some(rc) = color {
        proto.extend_from_slice(&encode_protobuf(&[ProtoField::varint(
            5,
            (rc as u64) * 2,
        )]));
    }
    let hex = wrap_lockable_blob_hex(&proto);
    let blob_id = Uuid::new_v4();
    let owner = nle_core::xml_escape(mp_item_db_id);
    Some(format!(
        "<Element><Sm2MpItemLockableBlob DbId=\"{blob_id}\"><FieldsBlob>{hex}</FieldsBlob><BlobOwner>{owner}</BlobOwner><DbSavedTime>0</DbSavedTime></Sm2MpItemLockableBlob></Element>"
    ))
}

/// Locate the byte range of the inner hex content of the first `<FieldsBlob>...</FieldsBlob>`
/// following `<SM_Config...>` in `project_xml` (without regex compilation).
fn find_sm_config_fields_blob_range(project_xml: &str) -> Option<(usize, usize)> {
    let sm_pos = project_xml.find("<SM_Config")?;
    let after_sm = sm_pos + "<SM_Config".len();
    let next_byte = project_xml.as_bytes().get(after_sm).copied()?;
    if !matches!(next_byte, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') {
        return None;
    }
    let sm_end = project_xml[after_sm..]
        .find("</SM_Config>")
        .map(|rel| after_sm + rel)
        .unwrap_or(project_xml.len());
    let sm_slice = &project_xml[after_sm..sm_end];
    let open_rel = sm_slice.find("<FieldsBlob>")?;
    let val_start = after_sm + open_rel + "<FieldsBlob>".len();
    let close_rel = project_xml[val_start..sm_end].find("</FieldsBlob>")?;
    let val_end = val_start + close_rel;
    if !project_xml[val_start..val_end]
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some((val_start, val_end))
}

pub fn append_lockable_blob(project_xml: &str, blob_xml: &str) -> NleResult<String> {
    let Some(pos) = project_xml.find("</LocableBlobSet>") else {
        return Err(NleError::InvalidFormat(
            "project.xml missing </LocableBlobSet>".into(),
        ));
    };
    let mut out = String::with_capacity(project_xml.len() + blob_xml.len());
    out.push_str(&project_xml[..pos]);
    out.push_str(blob_xml);
    out.push_str(&project_xml[pos..]);
    Ok(out)
}

/// Insert all `blobs` immediately before `</LocableBlobSet>` in a single pre-sized allocation (`O(N)`).
pub fn append_lockable_blobs(project_xml: &str, blobs: &[String]) -> NleResult<String> {
    if blobs.is_empty() {
        return Ok(project_xml.to_string());
    }
    let Some(pos) = project_xml.find("</LocableBlobSet>") else {
        return Err(NleError::InvalidFormat(
            "project.xml missing </LocableBlobSet>".into(),
        ));
    };
    let extra: usize = blobs.iter().map(|b| b.len()).sum();
    let mut out = String::with_capacity(project_xml.len() + extra);
    out.push_str(&project_xml[..pos]);
    for blob in blobs {
        out.push_str(blob);
    }
    out.push_str(&project_xml[pos..]);
    Ok(out)
}

/// Decode Resolve 21 `SM_Config` `SetupBA` color management fields (`f7` Color Science,
/// `f183` / `f268` Timeline / Output color space enum) into canonical `ColorConfig`.
pub fn read_project_color_config(project_xml: &str) -> ColorConfig {
    let Some((blob_start, blob_end)) = find_sm_config_fields_blob_range(project_xml) else {
        return ColorConfig::default();
    };
    if blob_start == blob_end {
        return ColorConfig::default();
    }
    let Ok(fields) = hex_decode(&project_xml[blob_start..blob_end]) else {
        return ColorConfig::default();
    };
    let Ok(keyed) = crate::binary::decode_keyed_fields(&fields) else {
        return ColorConfig::default();
    };
    let Some(setup_ba) = keyed
        .iter()
        .find(|(k, _, _)| k == "SetupBA")
        .map(|(_, _, v)| v.as_slice())
    else {
        return ColorConfig::default();
    };
    let Ok(raw_payload) = decode_wrapper_bytes(setup_ba) else {
        return ColorConfig::default();
    };
    let Ok(proto) = crate::binary::decode_protobuf(&raw_payload) else {
        return ColorConfig::default();
    };
    let mut f7_science: Option<u64> = None;
    let mut f183_space: Option<u64> = None;
    let mut f268_out: Option<u64> = None;
    for field in proto {
        if let crate::binary::ProtoValue::Varint(v) = field.value {
            match field.number {
                7 => f7_science = Some(v),
                183 => f183_space = Some(v),
                268 => f268_out = Some(v),
                _ => {}
            }
        }
    }
    match f7_science {
        Some(8) => ColorConfig {
            working_space: Some("ACEScct".to_string()),
            output_space: Some("Rec. 709".to_string()),
        },
        Some(2) if f183_space == Some(118) || f268_out == Some(118) => ColorConfig {
            working_space: Some("BT.2100 HLG".to_string()),
            output_space: Some("BT.2100 HLG".to_string()),
        },
        Some(10) => ColorConfig {
            working_space: Some("Rec. 709".to_string()),
            output_space: Some("Rec. 709".to_string()),
        },
        _ => ColorConfig {
            working_space: Some("Rec. 709".to_string()),
            output_space: Some("Rec. 709".to_string()),
        },
    }
}

/// Apply Resolve 21 color science preset blob (`default`, `acescct`, `hlg`) into `project.xml`.
pub fn configure_project_color_blob(
    members: &mut BTreeMap<String, Vec<u8>>,
    color_config: &ColorConfig,
) -> NleResult<()> {
    let default_blob = members.remove("pr2/setup_default.blob");
    let acescct_blob = members.remove("pr2/setup_acescct.blob");
    let hlg_blob = members.remove("pr2/setup_hlg.blob");

    let working = color_config
        .working_space
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .replace("rec. ", "rec.");
    let output = color_config
        .output_space
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .replace("rec. ", "rec.");

    let chosen = if working.contains("acescct") {
        acescct_blob
    } else if working.contains("2100 hlg") || output.contains("2100 hlg") {
        hlg_blob
    } else {
        default_blob
    };

    if let Some(blob) = chosen {
        let project_xml = String::from_utf8(
            members
                .get("project.xml")
                .cloned()
                .ok_or_else(|| NleError::InvalidFormat("Template missing project.xml".into()))?,
        )
        .map_err(|e| NleError::InvalidFormat(e.to_string()))?;

        if let Some((start, end)) = find_sm_config_fields_blob_range(&project_xml) {
            let hex = hex_encode(&blob);
            let mut updated = String::with_capacity(project_xml.len() - (end - start) + hex.len());
            updated.push_str(&project_xml[..start]);
            updated.push_str(&hex);
            updated.push_str(&project_xml[end..]);
            members.insert("project.xml".into(), updated.into_bytes());
        }
    }
    Ok(())
}

/// Map a canonical `Rational` frame rate to Resolve 21's `SequenceSetup` integer FPS code
/// (offset `76..84` and `SetupBA` field 15): Resolve stores truncated `floor(fps)` so NTSC
/// 1000/1001 rates (`23.976 -> 23`, `29.97 -> 29`, `47.952 -> 47`, `59.94 -> 59`, `119.88 -> 119`)
/// are distinct from integer rates (`24`, `30`, `48`, `60`, `120`).
pub fn resolve_setup_fps_code(fps: nle_core::Rational) -> u32 {
    let tb = fps.timebase().max(1) as u32;
    if fps.is_ntsc() {
        match tb {
            24 => 23,
            30 => 29,
            48 => 47,
            60 => 59,
            120 => 119,
            other => other.saturating_sub(1).max(1),
        }
    } else {
        tb
    }
}

/// Map `(fps, interlaced)` to Resolve 21's `SequenceSetup` Video Monitoring Format enum (offset `148..156`),
/// verified directly against live DaVinci Resolve Studio 21.2.1 (`TimelineFormats.drp`).
fn resolve_monitoring_format_code(fps: nle_core::Rational, interlaced: bool) -> u64 {
    let fps_code = resolve_setup_fps_code(fps);
    match (fps_code, interlaced) {
        (23, _) => 44,
        (24, _) => 43,
        (25, _) => 45,
        (29, _) => 46,
        (30, _) => 47,
        (47, _) => 55,
        (48, _) => 56,
        (50, true) => 40,
        (50, false) => 109,
        (59, true) => 37,
        (59, false) => 57,
        (60, _) => 58,
        (100, _) => 256,
        (119, _) => 257,
        (120, _) => 258,
        _ => 43,
    }
}

/// Decode Resolve 21's `SequenceSetup` binary blob for `(drop_frame, interlaced)`.
/// - Offset `84..92` (`u64be`): Drop-Frame flag (`0` = NDF, `1` = DF)
/// - Offset `100..108` (`u64be`): Field Processing (`1` = Progressive, `2` = Interlaced)
pub fn decode_sequence_setup_blob(blob: &[u8]) -> (Option<bool>, bool) {
    if blob.len() < 108 {
        return (None, false);
    }
    let df_raw = u64::from_be_bytes(blob[84..92].try_into().unwrap());
    let field_raw = u64::from_be_bytes(blob[100..108].try_into().unwrap());
    let drop_frame = match df_raw {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let interlaced = field_raw == 2;
    (drop_frame, interlaced)
}

/// Build Resolve 21's `SequenceSetup` blob for custom per-timeline resolution, frame rate,
/// drop-frame timecode, and interlaced field processing.
pub fn build_sequence_setup_blob(
    width: u32,
    height: u32,
    fps: nle_core::Rational,
    drop_frame: Option<bool>,
    interlaced: bool,
) -> Vec<u8> {
    const BASE_HEX: &str = "00000000000000030000000000216e6200000000000000000000000000000064000000000000000600000000000004380000000000000780000000000000000000000000000000000000803f00000000000000190000000000000000ffffffffffffffff0000000000000001fffffffffffffffe0000000000000001000000000000000000000000000000c40000000000000005000000000000006d00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000a00000000000000000000000000000000000000000000000000000000000004380000000000000780000000000000000000000000000000000000803fffffffffffffffff00000000000000010000000000000221000000000000000000000000000000000000000000000000000000000000000000000000000000000000003f0000003f000000000000004e080a100e1800200840a00172134e6f204f7574707574205472616e73666f726d880144900101c00108e80101880208a80201b00202b8029003c80208e0020ee80202800304a00301a8030eb00301";
    let mut buf = hex_decode(BASE_HEX).expect("valid SequenceSetup template");
    let w = (width.max(16) as u64).to_be_bytes();
    let h = (height.max(16) as u64).to_be_bytes();
    let fps_code = resolve_setup_fps_code(fps);
    let f = (fps_code as u64).to_be_bytes();
    let supports_df = fps.is_ntsc() && matches!(fps.timebase(), 30 | 60);
    let df_flag: u64 = if supports_df && drop_frame.unwrap_or(true) {
        1
    } else {
        0
    };
    let field_flag: u64 = if interlaced { 2 } else { 1 };
    let mon_fmt = resolve_monitoring_format_code(fps, interlaced);
    buf[40..48].copy_from_slice(&w);
    buf[48..56].copy_from_slice(&h);
    buf[76..84].copy_from_slice(&f);
    buf[84..92].copy_from_slice(&df_flag.to_be_bytes());
    buf[100..108].copy_from_slice(&field_flag.to_be_bytes());
    buf[148..156].copy_from_slice(&mon_fmt.to_be_bytes());
    buf[228..236].copy_from_slice(&w);
    buf[236..244].copy_from_slice(&h);
    buf
}

/// Patch Resolve 21 `SM_Config` `SetupBA` protobuf fields for default resolution, timeline & playback
/// frame rates, Input Scaling (Fit), and DaVinci YRGB Color Managed mode when using the default Rec.709 workflow.
pub fn patch_project_setup_defaults(
    project_xml: &str,
    width: u32,
    height: u32,
    fps_int: u32,
    playback_fps: f64,
    color_config: &ColorConfig,
) -> NleResult<String> {
    let Some((blob_start, blob_end)) = find_sm_config_fields_blob_range(project_xml) else {
        return Ok(project_xml.to_string());
    };
    if blob_start == blob_end {
        return Ok(project_xml.to_string());
    }
    let fields = hex_decode(&project_xml[blob_start..blob_end])?;
    let key = encode_utf16be("SetupBA");
    let mut first_field = Vec::new();
    first_field.extend_from_slice(&(key.len() as u32).to_be_bytes());
    first_field.extend_from_slice(&key);
    first_field.extend_from_slice(&12u32.to_be_bytes());
    first_field.push(0);

    let prefix_len = 8 + first_field.len();
    if fields.len() < prefix_len + 13 || &fields[8..prefix_len] != first_field.as_slice() {
        return Ok(project_xml.to_string());
    }
    let wrapped_len =
        u32::from_be_bytes(fields[prefix_len..prefix_len + 4].try_into().unwrap()) as usize;
    let Some(value_end) = prefix_len.checked_add(4).and_then(|s| s.checked_add(wrapped_len)) else {
        return Ok(project_xml.to_string());
    };
    if wrapped_len < 9 || value_end > fields.len() {
        return Ok(project_xml.to_string());
    }

    let Ok(raw_payload_vec) = decode_wrapper_bytes(&fields[prefix_len + 4..value_end]) else {
        return Ok(project_xml.to_string());
    };
    let raw_payload = raw_payload_vec.as_slice();
    let mut updates = BTreeMap::new();
    let mut f32_updates = BTreeMap::new();
    if width > 0 {
        updates.insert(2u32, (width as u64) * 2);
    }
    if height > 0 {
        updates.insert(3u32, (height as u64) * 2);
    }
    if fps_int > 0 {
        updates.insert(15u32, (fps_int as u64) * 2);
    }
    let pb_fps = if playback_fps.is_finite() && playback_fps > 0.0 {
        ((playback_fps * 1000.0).round() / 1000.0) as f32
    } else if fps_int > 0 {
        fps_int as f32
    } else {
        0.0
    };
    if pb_fps.is_finite() && pb_fps > 0.0 {
        // Verified DaVinci Resolve 21.2 SetupBA field 248 (wire type 5 / f32le):
        // Project Settings -> Master Settings -> Playback frame rate.
        f32_updates.insert(248u32, pb_fps);
    }

    // Enable DaVinci YRGB Color Managed (Automatic Color Management -> SDR Rec.709) by default
    // unless ACEScct or explicit HLG output was requested, so HDR/Log clips (e.g. BT.2100 PQ)
    // automatically tone-map into Rec.709 just like Premiere Pro's Auto Tone Map.
    let working = color_config
        .working_space
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .replace("rec. ", "rec.");
    let output = color_config
        .output_space
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .replace("rec. ", "rec.");
    let is_special_preset =
        working.contains("acescct") || working.contains("2100 hlg") || output.contains("2100 hlg");
    if !is_special_preset {
        // Verified DaVinci Resolve 21.2 YRGB Color Managed (Automatic, SDR Rec.709) SetupBA fields:
        updates.insert(7, 10);
        updates.insert(11, 2);
        updates.insert(183, 160);
        updates.insert(184, 0);
        updates.insert(190, 68);
        updates.insert(191, 1);
        updates.insert(195, 1);
        updates.insert(202, 8);
        updates.insert(203, 8);
        updates.insert(209, 1);
        updates.insert(210, 2);
        updates.insert(211, 400);
        updates.insert(212, 8);
        updates.insert(215, 8);
        updates.insert(225, 14);
        updates.insert(276, 26);
        updates.insert(307, 2);
    }

    let patched_payload = patch_proto_fields(raw_payload, &updates, &f32_updates)?;
    let mut wrapped = Vec::with_capacity(9 + patched_payload.len());
    wrapped.extend_from_slice(&1u32.to_be_bytes());
    wrapped.extend_from_slice(&((patched_payload.len() + 1) as u32).to_be_bytes());
    wrapped.push(0x80);
    wrapped.extend_from_slice(&patched_payload);

    let mut new_fields = Vec::new();
    new_fields.extend_from_slice(&fields[..prefix_len]);
    new_fields.extend_from_slice(&(wrapped.len() as u32).to_be_bytes());
    new_fields.extend_from_slice(&wrapped);
    new_fields.extend_from_slice(&fields[value_end..]);

    let hex = hex_encode(&new_fields);
    let mut out = String::with_capacity(project_xml.len() - (blob_end - blob_start) + hex.len());
    out.push_str(&project_xml[..blob_start]);
    out.push_str(&hex);
    out.push_str(&project_xml[blob_end..]);
    Ok(out)
}

fn patch_proto_fields(
    data: &[u8],
    varint_updates: &BTreeMap<u32, u64>,
    f32_updates: &BTreeMap<u32, f32>,
) -> NleResult<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    let mut pos = 0usize;
    let mut seen_varint = std::collections::HashSet::new();
    let mut seen_f32 = std::collections::HashSet::new();
    while pos < data.len() {
        let start = pos;
        let key = read_varint(data, &mut pos)?;
        let number = (key >> 3) as u32;
        let wire = (key & 7) as u8;
        let val_start = pos;
        match wire {
            0 => {
                let _ = read_varint(data, &mut pos)?;
            }
            1 => {
                pos = pos
                    .checked_add(8)
                    .ok_or_else(|| NleError::InvalidFormat("SetupBA field overflow".into()))?;
            }
            2 => {
                let len = usize::try_from(read_varint(data, &mut pos)?)
                    .map_err(|_| NleError::InvalidFormat("SetupBA field length overflow".into()))?;
                let payload_start = pos;
                pos = pos
                    .checked_add(len)
                    .ok_or_else(|| NleError::InvalidFormat("SetupBA field overflow".into()))?;
                if pos > data.len() {
                    return Err(NleError::InvalidFormat("Truncated SetupBA field".into()));
                }
                // Patch Resolve Input Scaling (f235) from Center Crop (0x2B) to Scale Entire Image to Fit (0x6D)
                // so ZoomX=1.0 matches our motion transform math (zoom = (scale / 100) / fit) and Resolve's default.
                if number == 235
                    && len >= 16
                    && data[payload_start..payload_start + 16]
                        == [0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 0x2B]
                {
                    out.extend_from_slice(&data[start..payload_start + 15]);
                    out.push(0x6D);
                    out.extend_from_slice(&data[payload_start + 16..pos]);
                    continue;
                }
                out.extend_from_slice(&data[start..pos]);
                continue;
            }
            5 => {
                pos = pos
                    .checked_add(4)
                    .ok_or_else(|| NleError::InvalidFormat("SetupBA field overflow".into()))?;
            }
            _ => return Err(NleError::InvalidFormat("Invalid SetupBA wire type".into())),
        }
        if pos > data.len() {
            return Err(NleError::InvalidFormat("Truncated SetupBA field".into()));
        }
        if let Some(&new_val) = varint_updates.get(&number)
            && wire == 0
        {
            if seen_varint.insert(number) {
                out.extend_from_slice(&data[start..val_start]);
                write_varint(new_val, &mut out);
            }
            continue;
        }
        if let Some(&new_val) = f32_updates.get(&number)
            && wire == 5
        {
            if seen_f32.insert(number) {
                out.extend_from_slice(&data[start..val_start]);
                out.extend_from_slice(&new_val.to_le_bytes());
            }
            continue;
        }
        out.extend_from_slice(&data[start..pos]);
    }
    for (&number, &new_val) in varint_updates {
        if !seen_varint.contains(&number) {
            write_varint((number as u64) << 3, &mut out);
            write_varint(new_val, &mut out);
        }
    }
    for (&number, &new_val) in f32_updates {
        if !seen_f32.contains(&number) {
            write_varint(((number as u64) << 3) | 5, &mut out);
            out.extend_from_slice(&new_val.to_le_bytes());
        }
    }
    Ok(out)
}
