use crate::binary::{ProtoField, ProtoValue, encode_protobuf, encode_wrapper_hex};
use nle_core::xml_escape;
use uuid::Uuid;

/// Determine Resolve `<Sm2TiTransition><Position>` (`1` = head of clip, `2` = cut between two
/// clips, `3` = tail of clip), independent of `<AlignmentType>` (`1` = Start on Edit, `2` = Center
/// on Edit, `3` = End on Edit).
pub(super) fn resolve_transition_position(
    tr: &nle_core::Transition,
    clips: &[nle_core::Clip],
    align_code: u32,
) -> u32 {
    let edit_frame = match align_code {
        1 => tr.start_frame,
        3 => tr.end_frame,
        _ => (tr.start_frame + tr.end_frame) / 2,
    };
    let tol: i64 = if align_code == 2 { 1 } else { 0 };

    let mut outgoing: Option<(usize, i64)> = None;
    let mut incoming: Option<(usize, i64)> = None;
    for (idx, c) in clips.iter().enumerate() {
        if c.end_frame <= c.start_frame {
            continue;
        }
        let out_dist = (c.end_frame - edit_frame).abs();
        if out_dist <= tol && outgoing.is_none_or(|(_, best)| out_dist < best) {
            outgoing = Some((idx, out_dist));
        }
        let in_dist = (c.start_frame - edit_frame).abs();
        if in_dist <= tol && incoming.is_none_or(|(_, best)| in_dist < best) {
            incoming = Some((idx, in_dist));
        }
    }

    match (outgoing, incoming) {
        (Some((out_i, _)), Some((in_i, _)))
            if out_i != in_i && clips[out_i].end_frame == clips[in_i].start_frame =>
        {
            2
        }
        (Some((_, out_d)), Some((_, in_d))) if out_d != in_d => {
            if out_d < in_d {
                3
            } else {
                1
            }
        }
        (None, Some(_)) => 1,
        (Some(_), None) => 3,
        _ => align_code,
    }
}

/// Parse optional Motion Blur strength (`0.0..=1.0`) from a transition name/effect_id.
/// Examples: `"Push (Motion Blur)"` -> `Some(1.0)`, `"Push Right (Motion Blur 60%)"` -> `Some(0.6)`,
/// `"Push (Motion Blur 0.75)"` -> `Some(0.75)`.
fn parse_transition_motion_blur(combined_lower: &str) -> Option<f64> {
    let idx = combined_lower.find("motion blur")?;
    let after = combined_lower[idx + "motion blur".len()..].trim_start_matches([' ', ':', '=', '(']);
    let num_str: String = after
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if num_str.is_empty() {
        return Some(1.0);
    }
    let rest = &after[num_str.len()..];
    if let Ok(val) = num_str.parse::<f64>() {
        let normalized = if rest.starts_with('%') || val > 1.0 {
            (val / 100.0).clamp(0.0, 1.0)
        } else {
            val.clamp(0.0, 1.0)
        };
        Some(normalized)
    } else {
        Some(1.0)
    }
}

/// Encode Resolve 21.2 `EffectFiltersBA` for native `Push` (`Filter 100`) or `Slide` (`Filter 98`)
/// with verified direction (`Param 85` for Push, `Param 86` for Slide; `1` = Right) and Motion Blur
/// (`Param 150`, `f64` in `0.0..=1.0`) plus the 36-byte linear progress curve (`Param 139`).
fn build_resolve_push_slide_effect_filters_hex(
    is_slide: bool,
    dur: i64,
    direction_enum: Option<u64>,
    motion_blur: Option<f64>,
) -> String {
    let dir_param_id = if is_slide { 86u64 } else { 85u64 };
    let filter_id = if is_slide { 98u64 } else { 100u64 };

    let dir_entry = match direction_enum.filter(|&d| d > 0) {
        Some(d) => encode_protobuf(&[
            ProtoField {
                number: 1,
                value: ProtoValue::Varint(dir_param_id),
            },
            ProtoField {
                number: 3,
                value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                    number: 1,
                    value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                        number: 4,
                        value: ProtoValue::Varint(d),
                    }])),
                }])),
            },
        ]),
        None => Vec::new(),
    };

    let blur_entry = match motion_blur.filter(|&b| b > 0.0) {
        Some(b) => encode_protobuf(&[
            ProtoField {
                number: 1,
                value: ProtoValue::Varint(150),
            },
            ProtoField {
                number: 3,
                value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                    number: 1,
                    value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                        number: 2,
                        value: ProtoValue::Fixed64(b.clamp(0.0, 1.0).to_le_bytes()),
                    }])),
                }])),
            },
        ]),
        None => Vec::new(),
    };

    let mut curve = Vec::with_capacity(36);
    curve.extend_from_slice(&[0xff, 0xff, 0xff, 0xe0]);
    curve.extend_from_slice(&0u32.to_le_bytes());
    curve.extend_from_slice(&0u16.to_le_bytes());
    curve.extend_from_slice(&0x000cu16.to_le_bytes());
    curve.extend_from_slice(&0.0f64.to_le_bytes());
    curve.extend_from_slice(&(dur.max(1) as u32).to_le_bytes());
    curve.extend_from_slice(&0u16.to_le_bytes());
    curve.extend_from_slice(&0x000cu16.to_le_bytes());
    curve.extend_from_slice(&1.0f64.to_le_bytes());

    let curve_entry = encode_protobuf(&[
        ProtoField {
            number: 1,
            value: ProtoValue::Varint(139),
        },
        ProtoField {
            number: 10,
            value: ProtoValue::Bytes(curve),
        },
    ]);

    // Push (Filter 100): 7 slots [dir(85), border, color, _, motion_blur(150), ease, curve(139)]
    // Slide (Filter 98): 8 slots [mode, dir(86), border, color, _, motion_blur(150), ease, curve(139)]
    let mut filter_fields = vec![
        ProtoField {
            number: 1,
            value: ProtoValue::Varint(filter_id),
        },
        ProtoField {
            number: 7,
            value: ProtoValue::Varint(2),
        },
    ];
    if is_slide {
        filter_fields.push(ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        });
    }
    filter_fields.extend([
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(dir_entry),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(blur_entry),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(curve_entry),
        },
    ]);

    let outer = encode_protobuf(&[ProtoField {
        number: 1,
        value: ProtoValue::Bytes(encode_protobuf(&filter_fields)),
    }]);
    encode_wrapper_hex(&outer)
}

fn encode_fusion_transition_fields_blob(template_path: &str) -> String {
    let f1 = encode_protobuf(&[ProtoField::bytes(4, template_path.as_bytes().to_vec())]);
    let f2: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x2c, 0x78, 0x9c, 0x63, 0x66, 0x60, 0x64, 0x00, 0x01, 0xe1, 0xf9, 0x13,
        0x0d, 0x18, 0x08, 0x00, 0x00, 0x32, 0xb5, 0x01, 0x78,
    ];
    encode_wrapper_hex(&encode_protobuf(&[
        ProtoField::bytes(1, f1),
        ProtoField::bytes(2, f2),
    ]))
}

pub(super) fn build_resolve_transition_xml(
    tr: &nle_core::Transition,
    clips: &[nle_core::Clip],
    tc_offset: i64,
    is_audio: bool,
) -> Option<(String, bool)> {
    let dur = tr.end_frame - tr.start_frame;
    if dur <= 0 {
        return None;
    }
    let id_lower = tr.effect_id.to_ascii_lowercase();
    let nm_lower = tr.name.to_ascii_lowercase();

    let (pretty_type, approximated, fusion_target): (&str, bool, Option<(&str, &str)>) = if is_audio
    {
        if id_lower.contains("exponential")
            || nm_lower.contains("exponential")
            || id_lower.contains("-3db")
            || nm_lower.contains("-3db")
            || id_lower.contains("-3 db")
            || nm_lower.contains("-3 db")
        {
            ("Cross Fade -3DB", false, None)
        } else if id_lower.contains("constant gain")
            || nm_lower.contains("constant gain")
            || id_lower.contains("0db")
            || nm_lower.contains("0db")
            || id_lower.contains("0 db")
            || nm_lower.contains("0 db")
            || id_lower.contains("custom fade")
            || nm_lower.contains("custom fade")
        {
            ("Cross Fade 0DB", false, None)
        } else if id_lower.contains("constant power")
            || nm_lower.contains("constant power")
            || id_lower.contains("+3db")
            || nm_lower.contains("+3db")
            || id_lower.contains("+3 db")
            || nm_lower.contains("+3 db")
            || id_lower.contains("cross fade")
            || nm_lower.contains("cross fade")
            || id_lower.contains("fade")
            || nm_lower.contains("fade")
        {
            ("Cross Fade +3DB", false, None)
        } else {
            ("Cross Fade +3DB", true, None)
        }
    } else if id_lower.contains("dip to black")
        || nm_lower.contains("dip to black")
        || id_lower.contains("dip to white")
        || nm_lower.contains("dip to white")
        || id_lower.contains("dip to color")
        || nm_lower.contains("dip to color")
        || id_lower.contains("fade to color")
        || nm_lower.contains("fade to color")
        || id_lower.contains("impact_blur_to_color")
        || id_lower.contains("impact_dip_to_black")
        || id_lower.contains("impact_dip_to_white")
    {
        ("Dip To Color Dissolve", false, None)
    } else if id_lower.contains("non-additive")
        || nm_lower.contains("non-additive")
        || id_lower.contains("non additive")
        || nm_lower.contains("non additive")
    {
        ("Non-Additive Dissolve", false, None)
    } else if id_lower.contains("additive dissolve") || nm_lower.contains("additive dissolve") {
        ("Additive Dissolve", false, None)
    } else if id_lower.contains("smooth cut")
        || nm_lower.contains("smooth cut")
        || id_lower.contains("morph cut")
        || nm_lower.contains("morph cut")
        || id_lower.contains("morphcut")
        || id_lower.contains("flow")
        || nm_lower.contains("flow")
    {
        ("Smooth Cut", false, None)
    } else if id_lower.contains("wipe") || nm_lower.contains("wipe") {
        ("Edge Wipe", false, None)
    } else if id_lower.contains("push") || nm_lower.contains("push") {
        ("Push", false, None)
    } else if id_lower.contains("slide") || nm_lower.contains("slide") {
        ("Slide", false, None)
    } else if id_lower.contains("blur dissolve")
        || nm_lower.contains("blur dissolve")
        || id_lower.contains("blur_dissolve")
    {
        ("Blur Dissolve", false, None)
    } else if id_lower.contains("zoom blur")
        || nm_lower.contains("zoom blur")
        || id_lower.contains("zoom_blur")
    {
        (
            "Fusion Transition",
            false,
            Some(("Zoom Blur", "Templates/Edit/Transitions/Zoom Blur")),
        )
    } else if id_lower.contains("cross dissolve")
        || nm_lower.contains("cross dissolve")
        || id_lower.contains("film dissolve")
        || nm_lower.contains("film dissolve")
        || id_lower.contains("dissolve")
        || nm_lower.contains("dissolve")
        || id_lower.contains("fade")
        || nm_lower.contains("fade")
    {
        ("Cross Dissolve", false, None)
    } else {
        ("Cross Dissolve", true, None)
    };

    let align_code = match tr.alignment.as_str() {
        "start" => 1,
        "end" => 3,
        _ => 2,
    };
    let pos_code = resolve_transition_position(tr, clips, align_code);
    let abs_start = tc_offset + tr.start_frame.max(0);
    let db_id = Uuid::new_v4();

    let ef_xml = if !is_audio && matches!(pretty_type, "Push" | "Slide") {
        let combined = format!("{nm_lower} {id_lower}");
        let explicit_dir = tr.parameters.get("direction").and_then(|d| {
            let trimmed = d.trim().to_ascii_lowercase();
            match trimmed.as_str() {
                "left" => Some(0u64),
                "right" => Some(1u64),
                "up" => Some(2u64),
                "down" => Some(3u64),
                other => other.parse::<u64>().ok().filter(|&v| v <= 3),
            }
        });
        let has_word = |w: &str| {
            combined
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == w)
        };
        let direction_enum = explicit_dir.or_else(|| {
            if has_word("right")
                || combined.contains("pushright")
                || combined.contains("slideright")
            {
                Some(1u64)
            } else if has_word("up")
                || combined.contains("pushup")
                || combined.contains("slideup")
            {
                Some(2u64)
            } else if has_word("down")
                || combined.contains("pushdown")
                || combined.contains("slidedown")
            {
                Some(3u64)
            } else {
                None
            }
        });
        let motion_blur = tr
            .parameters
            .get("motion_blur")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| {
                parse_transition_motion_blur(&combined).filter(|&v| v.is_finite() && v > 0.0)
            });
        if direction_enum.is_some_and(|d| d > 0) || motion_blur.is_some() {
            let ef_hex = build_resolve_push_slide_effect_filters_hex(
                pretty_type == "Slide",
                dur,
                direction_enum,
                motion_blur,
            );
            format!("<EffectFiltersBA>{ef_hex}</EffectFiltersBA>")
        } else {
            "<EffectFiltersBA/>".to_string()
        }
    } else {
        "<EffectFiltersBA/>".to_string()
    };

    let (fields_blob_xml, name_xml) = if let Some((disp_name, tpl_path)) = fusion_target {
        let fb_hex = encode_fusion_transition_fields_blob(tpl_path);
        let escaped_name = xml_escape(disp_name);
        (
            format!("<FieldsBlob>{fb_hex}</FieldsBlob>"),
            format!("<Name>{escaped_name}</Name>"),
        )
    } else {
        (
            "<FieldsBlob/>".to_string(),
            "<Name>Transition</Name>".to_string(),
        )
    };

    Some((
        format!(
            "<Sm2TiTransition DbId=\"{db_id}\">{fields_blob_xml}<PrettyType>{pretty_type}</PrettyType>{name_xml}<Start>{abs_start}</Start><Duration>{dur}</Duration><LinkedItemSync/><WasDisbanded>false</WasDisbanded><MarkersBA/><UiMemento>0</UiMemento><Flags>0</Flags><PriorityIndex>0</PriorityIndex>{ef_xml}<ImportExportMetadataBA/><RenderTextEnabled>true</RenderTextEnabled><RenderTextGanged>true</RenderTextGanged><RenderTextPrefixed>true</RenderTextPrefixed><AlignmentType>{align_code}</AlignmentType><Position>{pos_code}</Position></Sm2TiTransition>"
        ),
        approximated,
    ))
}

