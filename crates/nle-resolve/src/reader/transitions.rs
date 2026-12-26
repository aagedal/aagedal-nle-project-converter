use crate::binary::{
    ProtoValue, decode_keyed_fields, decode_protobuf, decode_utf16be, decode_wrapper_hex,
};
use std::collections::BTreeMap;

/// Decode Resolve 21.2 transition parameters from `<Sm2TiTransition><EffectFiltersBA>`:
/// - `Filter 100` (Push) / `Filter 98` (Slide): `direction` (`Param 85`/`86`), `motion_blur` (`Param 150`),
///   `border` (`Param 66`), `feather` (`Param 69`), `ease` (`Param 73`).
/// - `Filter 18` (Cross Dissolve): `dissolve_start` (`Param 62`), `dissolve_end` (`Param 63`), `ease` (`Param 73`).
/// - `Filter 78` (Smooth Cut): `smooth_mode` (`Param 90`).
/// - `Filter 80` (Cross Fade): `fade_curve_in` (`Param 74`), `fade_curve_out` (`Param 75`).
pub(super) fn decode_resolve_transition_params(hex: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(raw) = decode_wrapper_hex(hex) else {
        return out;
    };
    let Ok(outer) = decode_protobuf(&raw) else {
        return out;
    };
    for f in outer {
        if f.number != 1 {
            continue;
        }
        let ProtoValue::Bytes(filter_bytes) = f.value else {
            continue;
        };
        let Ok(filter_fields) = decode_protobuf(&filter_bytes) else {
            continue;
        };
        let filter_id = filter_fields.iter().find_map(|x| match (x.number, &x.value) {
            (1, ProtoValue::Varint(id)) => Some(*id),
            _ => None,
        });
        for pf in filter_fields {
            if pf.number != 9 {
                continue;
            }
            let ProtoValue::Bytes(param_bytes) = pf.value else {
                continue;
            };
            if param_bytes.is_empty() {
                continue;
            }
            let Ok(param_fields) = decode_protobuf(&param_bytes) else {
                continue;
            };
            let param_id = param_fields.iter().find_map(|x| match (x.number, &x.value) {
                (1, ProtoValue::Varint(id)) => Some(*id),
                _ => None,
            });
            let f3_bytes = param_fields.iter().find_map(|x| match (x.number, &x.value) {
                (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            });
            let (Some(pid), Some(f3)) = (param_id, f3_bytes) else {
                continue;
            };
            let Ok(f3_msg) = decode_protobuf(f3) else {
                continue;
            };
            let Some(ProtoValue::Bytes(f31)) = f3_msg
                .iter()
                .find(|x| x.number == 1)
                .map(|x| &x.value)
            else {
                continue;
            };
            let Ok(val_msg) = decode_protobuf(f31) else {
                continue;
            };
            let get_varint = |fnum: u32| -> Option<u64> {
                val_msg.iter().find_map(|x| match (x.number, &x.value) {
                    (n, ProtoValue::Varint(v)) if n == fnum => Some(*v),
                    _ => None,
                })
            };
            let get_f64 = |fnum: u32| -> Option<f64> {
                val_msg.iter().find_map(|x| match (x.number, &x.value) {
                    (n, ProtoValue::Fixed64(b)) if n == fnum => {
                        let v = f64::from_le_bytes(*b);
                        v.is_finite().then_some(v)
                    }
                    _ => None,
                })
            };
            match (filter_id, pid) {
                (Some(98 | 100), 85 | 86) => {
                    if let Some(v) = get_varint(4) {
                        let dir = match v {
                            0 => "left",
                            1 => "right",
                            2 => "up",
                            3 => "down",
                            other => {
                                out.insert("direction".into(), other.to_string());
                                continue;
                            }
                        };
                        out.insert("direction".into(), dir.into());
                    }
                }
                (Some(98 | 100), 150) => {
                    if let Some(v) = get_f64(2)
                        && v > 0.0
                    {
                        out.insert("motion_blur".into(), format!("{:.4}", v.clamp(0.0, 1.0)));
                    }
                }
                (Some(98 | 100), 66) => {
                    if let Some(v) = get_f64(2)
                        && v > 0.0
                    {
                        out.insert("border".into(), format!("{v:.4}"));
                    }
                }
                (Some(98 | 100), 69) => {
                    if let Some(v) = get_varint(5).or_else(|| get_varint(4))
                        && v != 0
                    {
                        out.insert("feather".into(), "true".into());
                    }
                }
                (_, 73) => {
                    if let Some(v) = get_varint(4) {
                        let ease = match v {
                            1 => "in",
                            2 => "out",
                            3 => "in_out",
                            4 => "custom",
                            _ => "linear",
                        };
                        out.insert("ease".into(), ease.into());
                    }
                }
                (Some(18), 62) => {
                    if let Some(v) = get_varint(1) {
                        out.insert("dissolve_start".into(), v.to_string());
                    }
                }
                (Some(18), 63) => {
                    if let Some(v) = get_varint(1) {
                        out.insert("dissolve_end".into(), v.to_string());
                    }
                }
                (Some(78), 90) => {
                    if let Some(v) = get_varint(4) {
                        out.insert("smooth_mode".into(), v.to_string());
                    }
                }
                (Some(80), 74) => {
                    if let Some(v) = get_varint(4) {
                        out.insert("fade_curve_in".into(), v.to_string());
                    }
                }
                (Some(80), 75) => {
                    if let Some(v) = get_varint(4) {
                        out.insert("fade_curve_out".into(), v.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Decode Fusion Transition template path from `<Sm2TiTransition><FieldsBlob>`
/// (`f1.f4`, e.g. `"Templates/Edit/Transitions/Slide Right"`).
pub(super) fn decode_transition_template_id(hex: &str) -> Option<String> {
    let raw = decode_wrapper_hex(hex).ok()?;
    let outer = decode_protobuf(&raw).ok()?;
    for f in outer {
        if f.number == 1
            && let ProtoValue::Bytes(f1_bytes) = f.value
            && let Ok(inner) = decode_protobuf(&f1_bytes)
        {
            for sf in inner {
                if sf.number == 4
                    && let ProtoValue::Bytes(path_bytes) = sf.value
                    && let Ok(s) = String::from_utf8(path_bytes)
                {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Decode Resolve 21.2 clip `<FieldsBlob>` (supports `0x80` and `0x81` zstd) for:
/// - `active_angle` (UTF-8 camera/angle name at `f1.f3`, e.g. `"Camera 3"`)
/// - `link_group_id` (canonical group ID computed from `f1.f1.f1` keyed-dict of linked sibling DbIds)
pub(super) fn decode_clip_fields_blob(hex: &str, self_db_id: &str) -> (Option<String>, Option<String>) {
    let Ok(raw) = decode_wrapper_hex(hex) else {
        return (None, None);
    };
    let Ok(outer) = decode_protobuf(&raw) else {
        return (None, None);
    };
    let mut active_angle: Option<String> = None;
    let mut linked_ids: Vec<String> = Vec::new();

    for f in outer {
        if f.number == 1
            && let ProtoValue::Bytes(f1_bytes) = f.value
            && let Ok(inner) = decode_protobuf(&f1_bytes)
        {
            for sf in inner {
                match (sf.number, sf.value) {
                    (1, ProtoValue::Bytes(f11_bytes)) => {
                        if let Ok(sub) = decode_protobuf(&f11_bytes) {
                            for ssf in sub {
                                if ssf.number == 1
                                    && let ProtoValue::Bytes(dict_bytes) = ssf.value
                                    && let Ok(entries) = decode_keyed_fields(&dict_bytes)
                                {
                                    for (_, kind, val) in entries {
                                        if kind == 10
                                            && let Ok(id) = decode_utf16be(&val)
                                        {
                                            let id = id.trim().to_string();
                                            if !id.is_empty() {
                                                linked_ids.push(id);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    (3, ProtoValue::Bytes(angle_bytes)) => {
                        if let Ok(s) = String::from_utf8(angle_bytes) {
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                active_angle = Some(trimmed.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let link_group_id = if !linked_ids.is_empty() {
        if !self_db_id.is_empty() {
            linked_ids.push(self_db_id.to_string());
        }
        linked_ids.sort();
        linked_ids.dedup();
        linked_ids
            .first()
            .map(|min_id| format!("resolve-link-{min_id}"))
    } else {
        None
    };

    (active_angle, link_group_id)
}

