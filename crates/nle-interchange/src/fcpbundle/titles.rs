use super::bplist::{PlistValue, parse_bplist_nskeyed};
use super::color::parse_nscolor_rgb;
use super::graph::EventGraph;
use super::masks::parse_ozml_curve_value_and_kfs;
use nle_core::{SolidColorData, TextAlignment, TextStyle, TitleData, TitleKind};
use roxmltree::Document;

pub(super) fn extract_bundle_caption_text_and_style(
    graph: &EventGraph,
    caption_pk: i64,
    fallback_text: &str,
) -> (String, Option<TextStyle>) {
    let mut lines: Vec<String> = Vec::new();
    let mut style: Option<TextStyle> = None;

    for blk_pk in graph.named_child_items(caption_pk, "captionTextBlocks") {
        let Some(blk_node) = graph.nodes.get(&blk_pk) else {
            continue;
        };
        let Some(blk_pl) = &blk_node.plist else {
            continue;
        };
        let justification = blk_pl.get("justification").and_then(PlistValue::as_i64);
        let Some(dict) = blk_pl.get("avCaptionsDictionary") else {
            continue;
        };
        let arr = dict
            .get("AVCaptionArray")
            .or_else(|| dict.get("FFEncodedAVCaptionArray"))
            .and_then(PlistValue::as_array);
        let Some(arr) = arr else {
            continue;
        };
        for item in arr {
            let Some(attr_str) = item.get("attributedString") else {
                continue;
            };
            if let Some(s) = attr_str
                .get("NSString")
                .and_then(PlistValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                lines.push(s.replace("\r\n", "\n").replace('\r', "\n"));
            }
            if style.is_none() {
                let mut st = TextStyle::default();
                if let Some(j) = justification {
                    st.alignment = match j {
                        1 => TextAlignment::Left,
                        2 => TextAlignment::Right,
                        _ => TextAlignment::Center,
                    };
                }
                if let Some(attrs) = attr_str.get("NSAttributes") {
                    if let Some(rgb) = attrs.get("NSColor").and_then(parse_nscolor_rgb) {
                        st.color_rgb = Some(rgb);
                    }
                    if let Some(bg) = attrs.get("NSBackgroundColor").and_then(parse_nscolor_rgb) {
                        st.background_enabled = true;
                        st.background_rgb = Some(bg);
                    }
                    if let Some(font) = attrs.get("NSFont") {
                        if let Some(fname) = font
                            .get("NSName")
                            .and_then(PlistValue::as_str)
                            .filter(|s| !s.is_empty() && !s.starts_with('.'))
                        {
                            st.font_family = Some(fname.to_string());
                        }
                        if let Some(sz) = font
                            .get("NSSize")
                            .and_then(PlistValue::as_f64)
                            .filter(|s| s.is_finite() && *s > 1.0)
                        {
                            // Apple SRT captions often store a nominal UI preview size (13pt);
                            // scale only non-default sizes directly, otherwise leave default.
                            if (sz - 13.0).abs() > 0.5 {
                                st.font_size = Some((sz * 10.0).round() / 10.0);
                            }
                        }
                    }
                }
                style = Some(st);
            }
        }
    }

    let text = if lines.is_empty() {
        fallback_text.to_string()
    } else {
        lines.join("\n")
    };
    (text, style)
}

pub(super) fn extract_bundle_solid_color(graph: &EventGraph, motion_pk: i64) -> SolidColorData {
    if let Some(node) = graph.nodes.get(&motion_pk)
        && let Some(pl) = node.plist.as_ref()
        && let Some(bytes) = pl.get("channelData").and_then(PlistValue::as_bytes)
        && let Some(sc) = parse_ozml_solid_color(bytes)
    {
        return sc;
    }
    for vpk in graph.named_child_items(motion_pk, "effectValues") {
        let Some(vnode) = graph.nodes.get(&vpk) else {
            continue;
        };
        if vnode.ztype != "FFMotionEffectValue" {
            continue;
        }
        if let Some(bytes) = vnode
            .plist
            .as_ref()
            .and_then(|p| p.get("data"))
            .and_then(PlistValue::as_bytes)
            && let Some(sc) = parse_ozml_solid_color(bytes)
        {
            return sc;
        }
    }
    SolidColorData::default()
}

pub(super) fn parse_ozml_solid_color(xml_bytes: &[u8]) -> Option<SolidColorData> {
    let xml = String::from_utf8_lossy(xml_bytes);
    let cleaned = nle_core::strip_safe_xml_doctype(&xml).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;

    fn channel_val(p: roxmltree::Node<'_, '_>) -> Option<f64> {
        let (static_v, kfs) = parse_ozml_curve_value_and_kfs(p);
        if let Some(v) = static_v {
            return Some(v);
        }
        if let Some(&(_, v)) = kfs.first() {
            return Some(v);
        }
        let curve = p
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"))?;
        if let Some(kf_v) = curve
            .descendants()
            .find(|n| n.is_element() && n.has_tag_name("keyframe"))
            .and_then(|kf| {
                kf.children()
                    .find(|n| n.is_element() && n.has_tag_name("value"))
                    .and_then(|v| v.text())
                    .or_else(|| kf.attribute("value"))
            })
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
        {
            return Some(kf_v);
        }
        curve
            .attribute("default")
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    }

    let to_u8 = |v: f64| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("").trim();
        if !pname.eq_ignore_ascii_case("Color") {
            continue;
        }
        // 1. Standard Motion OZML Color parameter with Red / Green / Blue (/ Alpha) sub-parameters
        let mut r: Option<f64> = None;
        let mut g: Option<f64> = None;
        let mut b: Option<f64> = None;
        let mut a: Option<f64> = None;
        for sub in param
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("parameter"))
        {
            let sname = sub.attribute("name").unwrap_or("").trim();
            if sname.eq_ignore_ascii_case("Red") {
                r = channel_val(sub);
            } else if sname.eq_ignore_ascii_case("Green") {
                g = channel_val(sub);
            } else if sname.eq_ignore_ascii_case("Blue") {
                b = channel_val(sub);
            } else if sname.eq_ignore_ascii_case("Alpha") {
                a = channel_val(sub);
            }
        }
        if let (Some(rv), Some(gv), Some(bv)) = (r, g, b) {
            return Some(SolidColorData {
                color_rgb: [to_u8(rv), to_u8(gv), to_u8(bv)],
                alpha: a.unwrap_or(1.0).clamp(0.0, 1.0),
            });
        }
        // 2. Direct whitespace-separated `"r g b [a]"` attribute on `<curve>` or `<parameter>`
        let raw_vec = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"))
            .and_then(|c| c.attribute("value"))
            .or_else(|| param.attribute("value"));
        if let Some(raw) = raw_vec {
            let nums: Vec<f64> = raw
                .split_whitespace()
                .filter_map(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .collect();
            if nums.len() >= 3 {
                return Some(SolidColorData {
                    color_rgb: [to_u8(nums[0]), to_u8(nums[1]), to_u8(nums[2])],
                    alpha: nums.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0),
                });
            }
        }
    }
    None
}

pub(super) fn extract_bundle_title_data(
    graph: &EventGraph,
    motion_pk: i64,
    display_name: &str,
    template_name: &str,
) -> TitleData {
    let mut text: Option<String> = None;
    let mut style = TextStyle {
        template_name: Some(template_name.to_string()),
        ..Default::default()
    };

    for vpk in graph.named_child_items(motion_pk, "effectValues") {
        let Some(vnode) = graph.nodes.get(&vpk) else {
            continue;
        };
        if vnode.ztype != "FFMotionEffectValue" {
            continue;
        }
        let Some(vpl) = &vnode.plist else {
            continue;
        };
        let key = vpl.get("key").and_then(PlistValue::as_str).unwrap_or("");
        let Some(data) = vpl.get("data").and_then(PlistValue::as_bytes) else {
            continue;
        };
        if key == "XMLTitles" || data.starts_with(b"bplist00") {
            if let Some(nested) = parse_bplist_nskeyed(data)
                && let Some(dict) = nested.as_dict()
            {
                let mut indexed: Vec<(i64, String)> = dict
                    .iter()
                    .filter_map(|(k, v)| {
                        let s = v.as_str()?.trim();
                        if s.is_empty() {
                            return None;
                        }
                        let idx = k.parse::<i64>().unwrap_or(i64::MAX);
                        Some((idx, s.to_string()))
                    })
                    .collect();
                indexed.sort_by_key(|(idx, _)| *idx);
                if !indexed.is_empty() && text.is_none() {
                    text = Some(
                        indexed
                            .into_iter()
                            .map(|(_, s)| s)
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            }
        } else if let Ok(xml) = std::str::from_utf8(data)
            && (xml.contains("ozxmlscene") || xml.contains("<text>"))
        {
            parse_ozml_title_xml(xml, &mut text, &mut style);
        }
    }

    let final_text = text
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| display_name.to_string());

    TitleData {
        text: final_text.replace("\r\n", "\n").replace('\r', "\n"),
        kind: TitleKind::Basic,
        style,
    }
}

pub(super) fn parse_ozml_title_xml(xml: &str, text_out: &mut Option<String>, style: &mut TextStyle) {
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };

    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        match node.tag_name().name() {
            "text" => {
                if text_out.is_none() {
                    let s = node.text().unwrap_or("").trim();
                    if !s.is_empty() {
                        *text_out = Some(s.to_string());
                    }
                }
            }
            "font" => {
                if style.font_family.is_none() {
                    let f = node.text().unwrap_or("").trim();
                    if !f.is_empty() {
                        style.font_family = Some(f.to_string());
                    }
                }
            }
            "parameter" => {
                let pname = node.attribute("name").unwrap_or("");
                match pname {
                    "Size" if style.font_size.is_none() => {
                        if let Some(sz) = node
                            .attribute("value")
                            .or_else(|| node.attribute("default"))
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|s| s.is_finite() && *s > 1.0 && *s < 2000.0)
                        {
                            style.font_size = Some((sz * 10.0).round() / 10.0);
                        }
                    }
                    "Alignment" => {
                        if let Some(v) = node
                            .attribute("value")
                            .or_else(|| node.attribute("default"))
                            .and_then(|s| s.parse::<i32>().ok())
                        {
                            style.alignment = match v {
                                0 => TextAlignment::Left,
                                2 => TextAlignment::Right,
                                _ => TextAlignment::Center,
                            };
                        }
                    }
                    "Text Color" | "Color" if style.color_rgb.is_none() => {
                        let parent_name = node
                            .parent_element()
                            .and_then(|p| p.attribute("name"))
                            .unwrap_or("");
                        if pname == "Text Color" || parent_name == "Face" {
                            let mut r = None;
                            let mut g = None;
                            let mut b = None;
                            for ch in node.children().filter(|c| c.is_element()) {
                                let cname = ch.attribute("name").unwrap_or("");
                                let val = ch
                                    .attribute("value")
                                    .or_else(|| ch.attribute("default"))
                                    .and_then(|s| s.parse::<f64>().ok());
                                match cname {
                                    "Red" => r = val,
                                    "Green" => g = val,
                                    "Blue" => b = val,
                                    _ => {}
                                }
                            }
                            if r.is_some() || g.is_some() || b.is_some() {
                                let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                                style.color_rgb = Some([
                                    to_u8(r.unwrap_or(1.0)),
                                    to_u8(g.unwrap_or(1.0)),
                                    to_u8(b.unwrap_or(1.0)),
                                ]);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

