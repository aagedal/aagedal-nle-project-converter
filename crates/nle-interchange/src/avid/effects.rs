//! Avid Media Composer effect, mask/tracker, Titler+, color correction, audio volume/pan, and transition decoders.

use super::aobj::{
    AObjDoc, AttrValue, CtrlObj, PrclPoint, PritObj, PritValue, PvolObj, TkfxObj, TnfxObj,
    TrackerBundle, parse_avup_payload, parse_ctrl, parse_prit, parse_prls, parse_tracker_manager,
};
use nle_core::{
    BezierVertex, ColorWheel, EffectCategory, EffectInstance, EffectParameter, LumetriData,
    MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer, ScalarKeyframe, TextAlignment, TextStyle,
    TitleData, TitleKind, TrackKind, Transition, linear_to_db,
};

/// Avid fixed-point unity gain (`2^29 = 536_870_912` = 1.0 linear = 0.0 dB).
pub const AVID_UNITY_GAIN_RAW: f64 = 536_870_912.0;

/// Avid Titler+ AVX2 effect plugin GUID.
pub const AVID_TITLER_PLUS_GUID: &str = "e4eebb07-afaa-4122-bfa8-0a838bb40a8c";

/// Known Avid `EFF2_RGB_COLOR_CORRECTION` parameter UUIDs (observed in Media Composer 26.8).
const AVID_CC_BRIGHTNESS_OFFSET_UUID: &str = "016edd14-cc9e-4bbd-91f7-670f2e5d2515";
const AVID_CC_GAMMA_UUID: &str = "312db8ed-a40f-42f4-b57b-df89f720a324";
/// Non-grade internal bookkeeping UUIDs in `EFF2_RGB_COLOR_CORRECTION` (flags, version, timestamp, curve placeholder).
const AVID_CC_META_UUIDS: &[&str] = &[
    "91d210ea-b6ce-4a95-bf31-522c9c23f30a",
    "8af7a5dc-367b-4919-afc7-5ca00a5bd558",
    "eae3e18f-c933-4670-b9c3-606b6d69f44b",
    "a91ade36-8f7a-4633-995e-a6aa96c09218",
    "2848905f-7730-49a9-a16f-34ce3cbe3721",
    "4b6ab71e-34a3-4c24-8530-6693e2f8a2eb",
    "484f9a96-686d-440e-9360-990be1936e1d",
];

/// Convert Avid 3.29 fixed-point audio gain (`0x2000_0000` = 0 dB) into decibels.
pub fn avid_gain_raw_to_db(raw: u32) -> f64 {
    if raw == 0 {
        return nle_core::AUDIO_SILENCE_DB;
    }
    let linear = raw as f64 / AVID_UNITY_GAIN_RAW;
    let db = linear_to_db(linear);
    if db.abs() < 1e-4 { 0.0 } else { db }
}

/// Convert Avid `PVOL` pan raw value (`0x0000` = full left, `0x4000` = center, `0x8000` = full right)
/// into canonical `-100.0..=100.0`.
pub fn avid_pan_raw_to_canonical(raw: u32) -> f64 {
    let pct = ((raw as f64 - 16384.0) / 16384.0) * 100.0;
    let clamped = pct.clamp(-100.0, 100.0);
    if clamped.abs() < 0.05 { 0.0 } else { clamped }
}

/// Decoded audio gain, pan, and volume keyframe curves from a `PVOL` wrapper.
#[derive(Debug, Clone, Default)]
pub struct DecodedPvolAudio {
    pub volume_db: f64,
    pub pan: f64,
    pub volume_keyframes: Vec<ScalarKeyframe>,
}

pub fn decode_pvol_audio(
    doc: &AObjDoc,
    pvol: &PvolObj,
    clip_fps: f64,
    clip_len_frames: i64,
) -> DecodedPvolAudio {
    let fps = clip_fps.max(1.0);
    let static_db = if pvol.has_gain {
        avid_gain_raw_to_db(pvol.gain_raw)
    } else {
        0.0
    };

    let mut pan = if pvol.has_pan {
        avid_pan_raw_to_canonical(pvol.pan_raw)
    } else {
        0.0
    };
    // Check `_PAN_1_1` attribute (32768 = center in 0..65536) if PVOL pan was inactive
    if !pvol.has_pan
        && let Some(attrs) = doc.parse_attr(pvol.cpnt.attrs_ref)
        && let Some(p11) = attrs.get("_PAN_1_1").and_then(AttrValue::as_i32)
    {
        let p_norm = ((p11 as f64 - 32768.0) / 32768.0 * 100.0).clamp(-100.0, 100.0);
        if p_norm.abs() >= 0.05 {
            pan = p_norm;
        }
    }

    // Look for `CTRL` audio volume automation sub-track (`control_code == 1000` or any CTRL)
    let mut kfs: Vec<ScalarKeyframe> = Vec::new();
    for tr in &pvol.trkg.tracks {
        let ctrl_ref = if tr.control_track_ref != 0 {
            tr.control_track_ref
        } else {
            tr.component_ref
        };
        if ctrl_ref == 0 {
            continue;
        }
        let Some(obj) = doc.get(ctrl_ref) else {
            continue;
        };
        if &obj.class_id != b"CTRL" {
            continue;
        }
        // Control code 1000 = Volume Gain (skip pan control codes if different)
        if let Some(code) = tr.control_code
            && code != 1000
        {
            continue;
        }
        if let Ok(ctrl) = parse_ctrl(&obj.body, doc.endian) {
            extract_ctrl_keyframes(&ctrl, static_db, fps, clip_len_frames, &mut kfs);
        }
    }

    // If animated volume keyframes exist, static_db is already folded into every keyframe;
    // set clip.volume_db to the first keyframe value (or static_db if empty).
    let volume_db = if let Some(first) = kfs.first() {
        first.value
    } else {
        static_db
    };

    DecodedPvolAudio {
        volume_db,
        pan,
        volume_keyframes: kfs,
    }
}

fn extract_ctrl_keyframes(
    ctrl: &CtrlObj,
    static_db: f64,
    fps: f64,
    clip_len_frames: i64,
    out: &mut Vec<ScalarKeyframe>,
) {
    let max_frame = clip_len_frames.max(1) as f64;
    for pt in &ctrl.points {
        if pt.frame < -0.5 || pt.frame > max_frame + 0.5 {
            continue;
        }
        let clamped_frame = pt.frame.clamp(0.0, max_frame);
        let kf_db = avid_gain_raw_to_db(pt.value_raw);
        let total_db = (kf_db + static_db).clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
        out.push(ScalarKeyframe {
            time_sec: clamped_frame / fps,
            value: total_db,
            interpolation: Default::default(),
        });
    }
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-4);
}

/// Check whether a `TKFX` represents an Avid Titler+ (or legacy Avid Title) generator.
pub fn is_title_effect(doc: &AObjDoc, tkfx: &TkfxObj) -> bool {
    if let Some(eff) = tkfx.cpnt.effect_id.as_deref() {
        let lower = eff.to_ascii_lowercase();
        if lower == AVID_TITLER_PLUS_GUID
            || lower.contains("titler")
            || lower.contains("title")
            || lower.contains("marquee")
        {
            return true;
        }
    }
    if let Some(attrs) = doc.parse_attr(tkfx.cpnt.attrs_ref) {
        if attrs.contains_key("_TTEXT") {
            return true;
        }
        if let Some(cls) = attrs.get("_EFFECT_PLUGIN_CLASS").and_then(AttrValue::as_str)
            && cls.eq_ignore_ascii_case("Title")
        {
            return true;
        }
        if let Some(name) = attrs.get("_EFFECT_PLUGIN_NAME").and_then(AttrValue::as_str)
            && name.to_ascii_lowercase().contains("title")
        {
            return true;
        }
    }
    false
}

/// Decode an Avid Titler+ `TKFX` into canonical `TitleData`.
pub fn parse_titler_plus(doc: &AObjDoc, tkfx: &TkfxObj) -> Option<TitleData> {
    let attrs = doc.parse_attr(tkfx.cpnt.attrs_ref).unwrap_or_default();

    // 1. Try full AVX2 Titler+ database from PRLS -> PRIT -> AVUP
    let mut avup_text: Option<String> = None;
    let mut style = TextStyle::default();
    if tkfx.prls_ref != 0
        && let Some(prls_obj) = doc.get(tkfx.prls_ref)
        && let Ok(prit_refs) = parse_prls(&prls_obj.body, doc.endian)
    {
        for pr in prit_refs {
            let Some(p_obj) = doc.get(pr) else { continue };
            let Ok(prit) = parse_prit(&p_obj.body, doc.endian) else {
                continue;
            };
            if let PritValue::Ref(avup_ref) = prit.value
                && let Some(a_obj) = doc.get(avup_ref)
                && &a_obj.class_id == b"AVUP"
                && let Ok(payload) = parse_avup_payload(&a_obj.body, doc.endian)
                && let Ok(db_str) = std::str::from_utf8(payload)
                && db_str.contains("Version = AvidAVX")
            {
                let (extracted_text, extracted_style) = parse_titler_plus_database(db_str);
                if let Some(t) = extracted_text
                    && !t.is_empty()
                {
                    avup_text = Some(t);
                }
                style = extracted_style;
                break;
            }
        }
    }

    // 2. Fallback / cross-check with `_TTEXT` attribute (`\x00\x00T+: Hello World æøå \x00`)
    let attr_text = attrs
        .get("_TTEXT")
        .and_then(AttrValue::as_bytes)
        .and_then(decode_avid_ttext);

    let text = avup_text
        .or(attr_text)
        .unwrap_or_else(|| "Title".to_string());

    Some(TitleData {
        text,
        kind: TitleKind::Basic,
        style,
    })
}

fn decode_avid_ttext(bytes: &[u8]) -> Option<String> {
    // Strip leading NUL bytes and trailing NUL bytes
    let start = bytes.iter().position(|&b| b != 0)?;
    let end = bytes
        .iter()
        .rposition(|&b| b != 0)
        .map(|i| i + 1)
        .unwrap_or(start);
    let raw = String::from_utf8_lossy(&bytes[start..end]);
    let stripped = raw
        .strip_prefix("T+: ")
        .or_else(|| raw.strip_prefix("T+:"))
        .unwrap_or(&raw)
        .trim_end_matches(' ')
        .trim_end_matches('\n');
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_string())
    }
}

/// Parse Avid Titler+ `Version = AvidAVX1003000000` plaintext database for text & styling.
fn parse_titler_plus_database(db: &str) -> (Option<String>, TextStyle) {
    let mut style = TextStyle::default();
    let mut text_chars = String::new();
    let mut in_flow = false;
    let mut in_char = false;
    let mut in_column = false;
    let mut in_prop_cache = false;
    let mut prop_cache_depth = 0_usize;
    let mut prop_key: Option<String> = None;

    // Default style values (populated from Style/PropCache)
    let mut font_name: Option<String> = None;
    let mut font_size_norm: Option<f64> = None;
    let mut color_r: Option<f64> = None;
    let mut color_g: Option<f64> = None;
    let mut color_b: Option<f64> = None;
    let mut pos_x: Option<f64> = None;
    let mut pos_y: Option<f64> = None;
    let mut shadow_enabled = false;
    let mut bg_enabled = false;
    let mut bg_r = 0.0_f64;
    let mut bg_g = 0.0_f64;
    let mut bg_b = 0.0_f64;

    // 0-indexed `PropCache` entries `(key, value)` matching `Prop = <idx>:<Name>` in `PropLists`.
    let mut prop_cache: Vec<(String, String)> = Vec::new();
    let mut in_prop_lists = false;
    let mut in_scene = false;
    let mut flow_prop_list_idx: Option<usize> = None;
    let mut first_char_prop_list_idx: Option<usize> = None;
    let mut prop_lists: Vec<Vec<(usize, String)>> = Vec::new();
    let mut current_list: Option<Vec<(usize, String)>> = None;

    for raw_line in db.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("Scene = {") {
            in_scene = true;
            in_prop_lists = false;
            in_prop_cache = false;
            continue;
        }
        if !in_scene {
            if line.starts_with("PropCache = {") {
                in_prop_cache = true;
                prop_cache_depth = 1;
                prop_key = None;
                continue;
            }
            if in_prop_cache {
                if line.ends_with(" = {") {
                    prop_cache_depth += 1;
                    if prop_cache_depth == 2 {
                        let lhs = line.strip_suffix(" = {").unwrap_or("").trim().to_string();
                        prop_cache.push((lhs.clone(), String::new()));
                        prop_key = Some(lhs);
                    }
                    continue;
                }
                if line == "}" {
                    prop_cache_depth = prop_cache_depth.saturating_sub(1);
                    if prop_cache_depth == 1 {
                        prop_key = None;
                    } else if prop_cache_depth == 0 {
                        in_prop_cache = false;
                    }
                    continue;
                }
                if prop_cache_depth == 2
                    && let Some(val_raw) = line.strip_prefix("Value = ")
                    && let Some(last) = prop_cache.last_mut()
                    && last.1.is_empty()
                {
                    let val = val_raw
                        .trim()
                        .trim_start_matches('{')
                        .trim_end_matches('}')
                        .to_string();
                    last.1 = val.clone();
                    match last.0.as_str() {
                        "Text.Font.Name" if font_name.is_none() && !val.is_empty() => {
                            font_name = Some(val);
                        }
                        "Text.Font.Size" if font_size_norm.is_none() => {
                            font_size_norm = val.parse::<f64>().ok().filter(|v| v.is_finite());
                        }
                        "Shadow.Enable" if val.eq_ignore_ascii_case("True") => {
                            shadow_enabled = true;
                        }
                        "Global.BG.Enable" if val.eq_ignore_ascii_case("True") => {
                            bg_enabled = true;
                        }
                        "Global.BG.Color.Red" => {
                            if let Ok(v) = val.parse::<f64>()
                                && v.is_finite()
                            {
                                bg_r = v;
                            }
                        }
                        "Global.BG.Color.Green" => {
                            if let Ok(v) = val.parse::<f64>()
                                && v.is_finite()
                            {
                                bg_g = v;
                            }
                        }
                        "Global.BG.Color.Blue" => {
                            if let Ok(v) = val.parse::<f64>()
                                && v.is_finite()
                            {
                                bg_b = v;
                            }
                        }
                        _ => {}
                    }
                }
                continue;
            }

            if line.starts_with("List = {") {
                in_prop_lists = true;
                current_list = Some(Vec::new());
                continue;
            }
            if in_prop_lists {
                if line == "}" {
                    if let Some(list) = current_list.take() {
                        prop_lists.push(list);
                    }
                    continue;
                }
                if let Some(rest) = line.strip_prefix("Prop = ")
                    && let Some((idx_s, pname)) = rest.split_once(':')
                    && let Ok(idx) = idx_s.trim().parse::<usize>()
                    && let Some(list) = current_list.as_mut()
                {
                    list.push((idx, pname.trim().to_string()));
                }
                continue;
            }

            // Capture Style defaults before PropCache in case PropCache is absent
            if let Some(lhs) = line.strip_suffix(" = {")
                && !matches!(
                    lhs,
                    "Database" | "Style" | "Properties" | "OutputInfo" | "RenderInfo" | "Resolution"
                )
            {
                prop_key = Some(lhs.to_string());
                continue;
            }
            if line == "}" {
                prop_key = None;
                continue;
            }
            if let Some(val_raw) = line.strip_prefix("Value = ")
                && let Some(ref key) = prop_key
            {
                let val = val_raw
                    .trim()
                    .trim_start_matches('{')
                    .trim_end_matches('}')
                    .to_string();
                match key.as_str() {
                    "Text.Font.Name" if font_name.is_none() && !val.is_empty() => {
                        font_name = Some(val);
                    }
                    "Text.Font.Size" if font_size_norm.is_none() => {
                        font_size_norm = val.parse::<f64>().ok().filter(|v| v.is_finite());
                    }
                    _ => {}
                }
            }
        } else {
            if line.starts_with("Flow = {") {
                in_flow = true;
                continue;
            }
            if in_flow && line.starts_with("Shape = {") {
                in_flow = false;
                continue;
            }
            if !in_flow {
                continue;
            }
            if line.starts_with("Column = {") {
                in_column = true;
                continue;
            }
            if in_column {
                if line == "}" {
                    in_column = false;
                } else if let Some(j) = line.strip_prefix("Justify = ") {
                    style.alignment = match j.trim() {
                        "Left" => TextAlignment::Left,
                        "Right" => TextAlignment::Right,
                        _ => TextAlignment::Center,
                    };
                }
                continue;
            }
            if line.starts_with("Character = {") {
                in_char = true;
                continue;
            }
            if in_char {
                if line == "}" {
                    in_char = false;
                } else if let Some(pl) = line.strip_prefix("PropList = ") {
                    if first_char_prop_list_idx.is_none()
                        && let Ok(idx) = pl.trim().parse::<usize>()
                    {
                        first_char_prop_list_idx = Some(idx);
                    }
                } else if let Some(code_raw) = line.strip_prefix("Code = ") {
                    push_titler_token(code_raw.trim(), &mut text_chars);
                }
                continue;
            }
            if let Some(text_raw) = line.strip_prefix("Text = ") {
                push_titler_token(text_raw.trim(), &mut text_chars);
                continue;
            }
            if flow_prop_list_idx.is_none()
                && let Some(pl) = line.strip_prefix("PropList = ")
                && let Ok(idx) = pl.trim().parse::<usize>()
            {
                flow_prop_list_idx = Some(idx);
            }
        }
    }

    let apply_prop_list = |pl_idx: usize,
                           font_name: &mut Option<String>,
                           font_size_norm: &mut Option<f64>,
                           color_r: &mut Option<f64>,
                           color_g: &mut Option<f64>,
                           color_b: &mut Option<f64>,
                           pos_x: &mut Option<f64>,
                           pos_y: &mut Option<f64>,
                           shadow_enabled: &mut bool| {
        if let Some(list) = prop_lists.get(pl_idx) {
            for (pidx, pname) in list {
                if let Some((k, val)) = prop_cache.get(*pidx)
                    && k == pname
                {
                    match pname.as_str() {
                        "Text.Font.Name" if !val.is_empty() => *font_name = Some(val.clone()),
                        "Text.Font.Size" => {
                            if let Ok(v) = val.parse::<f64>()
                                && v.is_finite()
                            {
                                *font_size_norm = Some(v);
                            }
                        }
                        "Material.Main.Base.Red" => {
                            *color_r = val.parse::<f64>().ok().filter(|v| v.is_finite())
                        }
                        "Material.Main.Base.Green" => {
                            *color_g = val.parse::<f64>().ok().filter(|v| v.is_finite())
                        }
                        "Material.Main.Base.Blue" => {
                            *color_b = val.parse::<f64>().ok().filter(|v| v.is_finite())
                        }
                        "Transform.Position.X" => {
                            *pos_x = val.parse::<f64>().ok().filter(|v| v.is_finite())
                        }
                        "Transform.Position.Y" => {
                            *pos_y = val.parse::<f64>().ok().filter(|v| v.is_finite())
                        }
                        "Shadow.Enable" => *shadow_enabled = val.eq_ignore_ascii_case("True"),
                        _ => {}
                    }
                }
            }
        }
    };

    if let Some(idx) = flow_prop_list_idx {
        apply_prop_list(
            idx,
            &mut font_name,
            &mut font_size_norm,
            &mut color_r,
            &mut color_g,
            &mut color_b,
            &mut pos_x,
            &mut pos_y,
            &mut shadow_enabled,
        );
    }
    if let Some(idx) = first_char_prop_list_idx {
        apply_prop_list(
            idx,
            &mut font_name,
            &mut font_size_norm,
            &mut color_r,
            &mut color_g,
            &mut color_b,
            &mut pos_x,
            &mut pos_y,
            &mut shadow_enabled,
        );
    }

    style.font_family = font_name;
    if let Some(sz) = font_size_norm
        && sz > 0.0
    {
        // Avid Titler+ Text.Font.Size is a fraction of 1080p frame height (e.g. 0.08333 -> 90pt).
        style.font_size = Some((sz * 1080.0).clamp(12.0, 400.0));
    }
    if color_r.is_some() || color_g.is_some() || color_b.is_some() {
        let r = (color_r.unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (color_g.unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (color_b.unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
        style.color_rgb = Some([r, g, b]);
    }
    if let Some(px) = pos_x {
        // Titler+ X is centered at 0.0 (approx -0.89..+0.89 in 16:9); map to canonical [0..1]
        style.position_x = Some((0.5 + px * 0.5).clamp(0.0, 1.0));
    }
    if let Some(py) = pos_y {
        // Titler+ Y is +Y up around 0.0 (-0.5..+0.5); canonical is +Y down [0..1]
        style.position_y = Some((0.5 - py).clamp(0.0, 1.0));
    }
    style.shadow_enabled = shadow_enabled;
    style.background_enabled = bg_enabled;
    if bg_enabled {
        style.background_rgb = Some([
            (bg_r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (bg_g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (bg_b.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]);
    }
    style.template_name = Some("Avid Titler+".to_string());

    let cleaned = text_chars.trim_end_matches('\n').trim_end_matches(' ');
    let final_text = if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    };
    (final_text, style)
}

fn push_titler_token(token: &str, out: &mut String) {
    if token == "0xA" || token == "0x0A" {
        out.push('\n');
    } else if token == "{ }" {
        out.push(' ');
    } else if let Some(inner) = token.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        out.push_str(inner);
    } else {
        out.push_str(token);
    }
}

/// Raw Bezier shape decoded from an Avid `BZFX` block inside `FXPS`.
#[derive(Debug, Clone)]
pub struct BzfxShape {
    pub shape_id: u32,
    pub opacity: f64,
    pub blur_h: f64,
    pub blur_v: f64,
    pub vertices: Vec<BezierVertex>,
}

/// Decode all unique `BZFX` shape definitions from an Avid `FXPS` object.
///
/// `FXPS` stores start and end keyframes that duplicate shapes with the same `shape_id`,
/// while multi-shape effects (Blur/Paint/AniMatte) emit multiple distinct `shape_id`s.
/// Scanning all `BZFX` blocks and deduplicating by `shape_id` preserves every distinct shape
/// at its first keyframe without duplicating start/end keyframe copies.
pub fn parse_fxps_bzfx_shapes(fxps_body: &[u8]) -> Vec<BzfxShape> {
    let mut shapes = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    let mut search_pos = 0usize;

    while search_pos + 4 <= fxps_body.len() {
        let Some(rel_bz) = fxps_body[search_pos..]
            .windows(4)
            .position(|w| w == b"BZFX")
        else {
            break;
        };
        let bz_pos = search_pos + rel_bz;
        let ch = &fxps_body[bz_pos..];
        if ch.len() < 0x120 {
            break;
        }

        let shape_id = u32::from_be_bytes(ch[0x10..0x14].try_into().unwrap());
        let opacity = f64::from_be_bytes(ch[0x23..0x2b].try_into().unwrap());
        let blur_h = f64::from_be_bytes(ch[0x45..0x4d].try_into().unwrap());
        let blur_v = f64::from_be_bytes(ch[0x4d..0x55].try_into().unwrap());
        let num_verts = u32::from_be_bytes(ch[0x118..0x11c].try_into().unwrap()) as usize;

        let mut vertices = Vec::with_capacity(num_verts.min(256));
        let mut vp = 0x120;
        for _ in 0..num_verts.min(256) {
            if vp + 58 > ch.len() {
                break;
            }
            let handle_mode = ch[vp + 9];
            let x = f64::from_be_bytes(ch[vp + 10..vp + 18].try_into().unwrap());
            let y = f64::from_be_bytes(ch[vp + 18..vp + 26].try_into().unwrap());
            let in_dx = f64::from_be_bytes(ch[vp + 26..vp + 34].try_into().unwrap());
            let in_dy = f64::from_be_bytes(ch[vp + 34..vp + 42].try_into().unwrap());
            let out_dx = f64::from_be_bytes(ch[vp + 42..vp + 50].try_into().unwrap());
            let out_dy = f64::from_be_bytes(ch[vp + 50..vp + 58].try_into().unwrap());

            if [x, y, in_dx, in_dy, out_dx, out_dy]
                .iter()
                .all(|v| v.is_finite())
            {
                // Normalize Avid [-500..+500] Paint/Blur coordinates into canonical [0..1] (+X right, +Y down)
                let xn = 0.5 + x / 1000.0;
                let yn = 0.5 + y / 1000.0;
                vertices.push(BezierVertex {
                    x: xn,
                    y: yn,
                    in_x: xn + in_dx / 1000.0,
                    in_y: yn + in_dy / 1000.0,
                    out_x: xn + out_dx / 1000.0,
                    out_y: yn + out_dy / 1000.0,
                    smooth: handle_mode != 0
                        && (in_dx.hypot(in_dy) > 1e-4 || out_dx.hypot(out_dy) > 1e-4),
                });
            }
            vp += 62;
        }

        if !vertices.is_empty() && seen_ids.insert(shape_id) {
            shapes.push(BzfxShape {
                shape_id,
                opacity: if opacity.is_finite() {
                    opacity.clamp(0.0, 100.0)
                } else {
                    100.0
                },
                blur_h: if blur_h.is_finite() {
                    blur_h.max(0.0)
                } else {
                    20.0
                },
                blur_v: if blur_v.is_finite() {
                    blur_v.max(0.0)
                } else {
                    20.0
                },
                vertices,
            });
        }

        search_pos = bz_pos + if num_verts > 0 { vp.min(ch.len()) } else { 4 };
    }

    shapes
}

/// Classify Bezier vertices into canonical `Ellipse`, `Quad`, or general `Bezier`.
fn classify_bzfx_geometry(verts: &[BezierVertex]) -> MaskGeometry {
    if verts.len() == 4 {
        let all_smooth = verts.iter().all(|v| v.smooth);
        let all_sharp = verts.iter().all(|v| !v.smooth);
        if all_smooth {
            // Check axis-aligned ellipse symmetry: v0 top, v1 right, v2 bottom, v3 left (or similar)
            let min_x = verts.iter().map(|v| v.x).fold(f64::INFINITY, f64::min);
            let max_x = verts.iter().map(|v| v.x).fold(f64::NEG_INFINITY, f64::max);
            let min_y = verts.iter().map(|v| v.y).fold(f64::INFINITY, f64::min);
            let max_y = verts.iter().map(|v| v.y).fold(f64::NEG_INFINITY, f64::max);
            let cx = (min_x + max_x) * 0.5;
            let cy = (min_y + max_y) * 0.5;
            let rx = ((max_x - min_x) * 0.5).max(1e-4);
            let ry = ((max_y - min_y) * 0.5).max(1e-4);
            let on_axes = verts.iter().all(|v| {
                let nx = (v.x - cx) / rx;
                let ny = (v.y - cy) / ry;
                (nx.abs() < 0.05 && (ny.abs() - 1.0).abs() < 0.05)
                    || (ny.abs() < 0.05 && (nx.abs() - 1.0).abs() < 0.05)
            });
            if on_axes {
                return MaskGeometry::Ellipse {
                    center_x: cx,
                    center_y: cy,
                    radius_x: rx,
                    radius_y: ry,
                    rotation_deg: 0.0,
                };
            }
        } else if all_sharp {
            return MaskGeometry::Quad {
                corners: [
                    (verts[0].x, verts[0].y),
                    (verts[1].x, verts[1].y),
                    (verts[2].x, verts[2].y),
                    (verts[3].x, verts[3].y),
                ],
            };
        }
    }
    MaskGeometry::Bezier {
        vertices: verts.to_vec(),
        closed: true,
    }
}

fn translate_geometry(geom: &MaskGeometry, dx: f64, dy: f64) -> MaskGeometry {
    match geom {
        MaskGeometry::Ellipse {
            center_x,
            center_y,
            radius_x,
            radius_y,
            rotation_deg,
        } => MaskGeometry::Ellipse {
            center_x: center_x + dx,
            center_y: center_y + dy,
            radius_x: *radius_x,
            radius_y: *radius_y,
            rotation_deg: *rotation_deg,
        },
        MaskGeometry::Quad { corners } => MaskGeometry::Quad {
            corners: [
                (corners[0].0 + dx, corners[0].1 + dy),
                (corners[1].0 + dx, corners[1].1 + dy),
                (corners[2].0 + dx, corners[2].1 + dy),
                (corners[3].0 + dx, corners[3].1 + dy),
            ],
        },
        MaskGeometry::Bezier { vertices, closed } => MaskGeometry::Bezier {
            vertices: vertices
                .iter()
                .map(|v| BezierVertex {
                    x: v.x + dx,
                    y: v.y + dy,
                    in_x: v.in_x + dx,
                    in_y: v.in_y + dy,
                    out_x: v.out_x + dx,
                    out_y: v.out_y + dy,
                    smooth: v.smooth,
                })
                .collect(),
            closed: *closed,
        },
        other => other.clone(),
    }
}

/// Evaluate a sorted `PrclPoint` curve at `frame` via O(log M) binary search + linear interpolation.
fn sample_prcl(pts: &[PrclPoint], frame: f64) -> Option<f64> {
    if pts.is_empty() {
        return None;
    }
    if frame <= pts[0].frame {
        return Some(pts[0].value);
    }
    let last = pts[pts.len() - 1];
    if frame >= last.frame {
        return Some(last.value);
    }
    let idx = pts.partition_point(|p| p.frame < frame);
    if idx == 0 {
        return Some(pts[0].value);
    }
    if idx >= pts.len() {
        return Some(last.value);
    }
    let p0 = pts[idx - 1];
    let p1 = pts[idx];
    let dt = p1.frame - p0.frame;
    if dt.abs() < 1e-9 {
        return Some(p1.value);
    }
    let a = (frame - p0.frame) / dt;
    Some(p0.value + (p1.value - p0.value) * a)
}

/// Build `MaskKeyframe`s and frame-0 geometry from an Avid `TrackerBundle`.
fn apply_tracker_to_mask(
    base_geom: MaskGeometry,
    tracker: &TrackerBundle,
    clip_fps: f64,
    clip_len_frames: i64,
) -> (MaskGeometry, Vec<MaskKeyframe>) {
    const MAX_AVID_TRACKER_FRAMES: i64 = 1_000_000;
    const MAX_AVID_TRACKER_KEYFRAMES: i64 = 10_000;
    let fps = clip_fps.max(1.0);
    let len = clip_len_frames.clamp(1, MAX_AVID_TRACKER_FRAMES);
    let Some(x_ref) = tracker.x_curve.first().map(|p| p.value) else {
        return (base_geom, Vec::new());
    };
    let Some(y_ref) = tracker.y_curve.first().map(|p| p.value) else {
        return (base_geom, Vec::new());
    };

    // Frame-0 delta (non-zero when the clip was trimmed on the left, leaving negative tracker frames!)
    let x0 = sample_prcl(&tracker.x_curve, 0.0).unwrap_or(x_ref);
    let y0 = sample_prcl(&tracker.y_curve, 0.0).unwrap_or(y_ref);
    let dx0 = x0 - x_ref;
    let dy0 = y0 - y_ref;
    let geom_at_0 = translate_geometry(&base_geom, dx0, dy0);
    let (cx0, cy0, rx0, ry0, rot0) = geom_at_0.bounding_center_and_radii();

    // Bound sampling to the curve's active domain and downsample very long clips to <= 10,000 keyframes
    // to prevent OOM amplification from crafted `TKFX.length = 1_000_000` headers.
    let curve_max_f = tracker
        .x_curve
        .last()
        .map(|p| p.frame)
        .unwrap_or(0.0)
        .max(tracker.y_curve.last().map(|p| p.frame).unwrap_or(0.0))
        .ceil()
        .max(0.0) as i64;
    let sample_end = len.min(curve_max_f.saturating_add(1).max(1));
    let step = ((sample_end + MAX_AVID_TRACKER_KEYFRAMES - 1) / MAX_AVID_TRACKER_KEYFRAMES).max(1);

    let mut keyframes = Vec::with_capacity(((sample_end / step) as usize).min(4096));
    let mut f = 0i64;
    while f < sample_end {
        let ff = f as f64;
        if let (Some(xf), Some(yf)) = (
            sample_prcl(&tracker.x_curve, ff),
            sample_prcl(&tracker.y_curve, ff),
        ) {
            let rel_dx = xf - x0;
            let rel_dy = yf - y0;
            keyframes.push(MaskKeyframe {
                time_sec: ff / fps,
                center_x: cx0 + rel_dx,
                center_y: cy0 + rel_dy,
                radius_x: rx0,
                radius_y: ry0,
                rotation_deg: rot0,
                feather: None,
                homography: Some([1.0, 0.0, rel_dx, 0.0, 1.0, rel_dy, 0.0, 0.0, 1.0]),
            });
        }
        f = f.saturating_add(step);
    }

    (geom_at_0, keyframes)
}

/// Decode an Avid Paint / Blur / Mosaic / AniMatte `TKFX` into a canonical `EffectInstance` with tracked masks.
pub fn parse_paint_blur_effect(
    doc: &AObjDoc,
    tkfx: &TkfxObj,
    effect_idx: usize,
    clip_fps: f64,
    clip_len_frames: i64,
) -> Option<EffectInstance> {
    let eff_id = tkfx.cpnt.effect_id.as_deref().unwrap_or("");
    let attrs = doc.parse_attr(tkfx.cpnt.attrs_ref).unwrap_or_default();
    let display_name = attrs
        .get("_EFFECT_PLUGIN_NAME")
        .and_then(AttrValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Blur Effect")
        .to_string();

    let shapes = doc
        .get(tkfx.fxps_ref)
        .filter(|o| &o.class_id == b"FXPS")
        .map(|o| parse_fxps_bzfx_shapes(&o.body))
        .unwrap_or_default();

    let trackers = if tkfx.tkmn_ref != 0 {
        parse_tracker_manager(doc, tkfx.tkmn_ref)
    } else {
        Vec::new()
    };

    // If this Blur Effect has no drawn BZFX shapes and no trackers (e.g. an empty base Blur Effect shell),
    // skip emitting an empty duplicate effect if another Blur Effect on the clip carries the shapes.
    let mut masks = Vec::new();
    let mut blur_h = 20.0;
    let mut blur_v = 20.0;
    let mut opacity = 100.0;

    for (si, shape) in shapes.iter().enumerate() {
        if si == 0 {
            blur_h = shape.blur_h;
            blur_v = shape.blur_v;
            opacity = shape.opacity;
        }
        let base_geom = classify_bzfx_geometry(&shape.vertices);
        let matched_tracker = trackers
            .iter()
            .find(|t| t.shape_id != 0 && t.shape_id == shape.shape_id)
            .or_else(|| trackers.get(si));

        let (geometry, keyframes) = if let Some(tr) = matched_tracker {
            apply_tracker_to_mask(base_geom, tr, clip_fps, clip_len_frames)
        } else {
            (base_geom, Vec::new())
        };

        let mask_name = matched_tracker
            .map(|t| format!("Avid Blur Mask ({})", t.point_name))
            .unwrap_or_else(|| format!("Avid Blur Mask {}", si + 1));

        masks.push(MaskLayer {
            name: mask_name,
            blend_mode: MaskBlendMode::Add,
            inverted: false,
            enabled: true,
            opacity: shape.opacity,
            feather: 0.0,
            expansion: 0.0,
            geometry,
            keyframes,
        });
    }

    let is_mosaic = eff_id.to_ascii_lowercase().contains("mosaic");
    let blurriness = ((blur_h + blur_v) * 0.5).max(1.0);
    let mut parameters = vec![
        EffectParameter {
            id: "blurriness".into(),
            name: "Blurriness".into(),
            value: format!("{blurriness:.2}"),
            is_animated: false,
        },
        EffectParameter {
            id: "horizontal_blur".into(),
            name: "Horizontal Blur".into(),
            value: format!("{blur_h:.2}"),
            is_animated: false,
        },
        EffectParameter {
            id: "vertical_blur".into(),
            name: "Vertical Blur".into(),
            value: format!("{blur_v:.2}"),
            is_animated: false,
        },
        EffectParameter {
            id: "opacity".into(),
            name: "Opacity".into(),
            value: format!("{opacity:.1}"),
            is_animated: false,
        },
    ];
    if !trackers.is_empty() {
        parameters.push(EffectParameter {
            id: "tracked_points".into(),
            name: "Tracker Points".into(),
            value: trackers
                .iter()
                .map(|t| format!("{} ({} samples)", t.point_name, t.x_curve.len()))
                .collect::<Vec<_>>()
                .join(", "),
            is_animated: true,
        });
    }

    let is_animated = masks.iter().any(|m| m.is_tracked());
    Some(EffectInstance {
        id: format!("avid-fx-{effect_idx}"),
        match_name: eff_id.to_string(),
        display_name,
        category: if is_mosaic {
            EffectCategory::Stylize
        } else {
            EffectCategory::Blur
        },
        media_kind: TrackKind::Video,
        enabled: true,
        is_intrinsic: false,
        is_animated,
        parameters,
        masks,
    })
}

/// Decode an Avid `EFF2_RGB_COLOR_CORRECTION` `TKFX` into canonical `LumetriData`.
pub fn parse_color_correction(
    doc: &AObjDoc,
    tkfx: &TkfxObj,
    order: usize,
) -> Option<LumetriData> {
    let mut prits: Vec<PritObj> = Vec::new();
    if tkfx.prls_ref != 0
        && let Some(prls_obj) = doc.get(tkfx.prls_ref)
        && let Ok(refs) = parse_prls(&prls_obj.body, doc.endian)
    {
        for r in refs {
            if let Some(o) = doc.get(r)
                && let Ok(p) = parse_prit(&o.body, doc.endian)
            {
                prits.push(p);
            }
        }
    }

    let mut lumetri = LumetriData {
        order,
        display_name: "Avid Color Correction".to_string(),
        ..Default::default()
    };

    for p in &prits {
        let PritValue::Float(val) = p.value else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        match p.uuid.as_str() {
            AVID_CC_BRIGHTNESS_OFFSET_UUID => {
                // Avid Color Correction Brightness/Setup offset (-100..+100, neutral 0.0)
                // -> Premiere Lumetri Exposure stops (~ +/-2 stops across -100..+100)
                if val.abs() > 1e-6 {
                    lumetri.exposure = Some((val / 50.0).clamp(-4.0, 4.0));
                }
            }
            AVID_CC_GAMMA_UUID => {
                // Avid Color Correction Gamma (0.1..10.0, neutral 1.0)
                // -> Canonical Midtones/Gamma wheel luma (`0.5` = neutral)
                if (val - 1.0).abs() > 1e-6 {
                    let luma = (0.5 + (val - 1.0) * 0.4).clamp(0.0, 1.0);
                    lumetri.midtones_wheel = Some(ColorWheel {
                        hue_deg: 0.0,
                        luma,
                        saturation: 0.0,
                    });
                }
            }
            other if !AVID_CC_META_UUIDS.contains(&other) && val.abs() > 1e-6 => {
                lumetri
                    .unmapped_controls
                    .push(format!("Avid CC param {other}={val:.4}"));
            }
            _ => {}
        }
    }

    if lumetri.has_primary_adjustments() || !lumetri.unmapped_controls.is_empty() {
        Some(lumetri)
    } else {
        None
    }
}

/// Decode an Avid `TNFX` (Transition Effect) into canonical `Transition`.
pub fn parse_transition(
    doc: &AObjDoc,
    tnfx: &TnfxObj,
    cut_frame: i64,
    track_kind: TrackKind,
) -> Option<Transition> {
    let length = tnfx.trkg.length as i64;
    if length <= 0 {
        return None;
    }
    let cut_point = (tnfx.cut_point as i64).clamp(0, length);
    let start_frame = (cut_frame - cut_point).max(0);
    let end_frame = start_frame + length;

    let alignment = if cut_point == 0 {
        "start"
    } else if cut_point == length {
        "end"
    } else {
        "center"
    }
    .to_string();

    let eff_raw = tnfx.cpnt.effect_id.as_deref().unwrap_or("");
    let attrs = doc.parse_attr(tnfx.cpnt.attrs_ref).unwrap_or_default();
    let plugin_name = attrs
        .get("_EFFECT_PLUGIN_NAME")
        .and_then(AttrValue::as_str)
        .unwrap_or("");

    let lower = format!("{eff_raw} {plugin_name}").to_ascii_lowercase();
    let (name, effect_id) = if track_kind == TrackKind::Audio || lower.contains("audio") {
        (
            "Constant Power".to_string(),
            "AE.ADBE Constant Power".to_string(),
        )
    } else if lower.contains("dip") {
        (
            "Dip to Black".to_string(),
            "AE.ADBE Dip to Black".to_string(),
        )
    } else if lower.contains("wipe") {
        ("Wipe".to_string(), "AE.ADBE Edge Wipe".to_string())
    } else {
        (
            "Cross Dissolve".to_string(),
            "AE.ADBE Cross Dissolve".to_string(),
        )
    };

    Some(Transition {
        name,
        effect_id,
        start_frame,
        end_frame,
        alignment,
        ..Default::default()
    })
}
