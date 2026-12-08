use base64::Engine;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AiMaskKind, AiMaskPrompt, BezierVertex, MaskBlendMode, MaskGeometry,
    MaskKeyframe, MaskLayer, decompose_homography_for_ellipse, mat3_apply_point, mat3_inv,
    mat3_mul, mat3_transpose,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap};

const PREMIERE_STATIC_KF_TIME: i64 = -91_445_760_000_000_000;

/// Index all non-empty base64 `ArbVideoComponentParam` `StartKeyframeValue` payloads by `BinaryHash`
/// so duplicated masked clips (whose `StartKeyframeValue` is empty with a matching `BinaryHash`)
/// resolve cleanly.
pub fn build_arb_binary_hash_index(root: Node<'_, '_>) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    for node in root.children().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        if !matches!(
            tag,
            "ArbVideoComponentParam" | "Block" | "CaptionDataClipTrack" | "Media"
        ) {
            continue;
        }
        for ch in node.children().filter(|n| n.is_element()) {
            if !matches!(
                ch.tag_name().name(),
                "StartKeyframeValue"
                    | "FormattedTextData"
                    | "CaptionDataTemplateStyle"
                    | "ImporterPrefs"
            ) {
                continue;
            }
            let Some(hash) = ch
                .attribute("BinaryHash")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let compact: String = ch
                .text()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if !compact.is_empty()
                && !map.contains_key(hash)
                && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&compact)
            {
                map.insert(hash.to_string(), bytes);
            }
        }
    }
    map
}

/// Decode Premiere Pro 2026 `AE.ADBE AEMask2` `Path` (`ParameterID = 7`) binary payload.
pub fn decode_aemask2_path(raw: &[u8]) -> Option<(Vec<BezierVertex>, bool)> {
    if raw.len() < 22 {
        return None;
    }
    let _ver = u32::from_le_bytes(raw[0..4].try_into().ok()?);
    let _num_paths = u32::from_le_bytes(raw[4..8].try_into().ok()?);
    let num_verts = u32::from_le_bytes(raw[17..21].try_into().ok()?) as usize;
    if num_verts == 0 || num_verts > 10_000 {
        return None;
    }
    let needed = num_verts.checked_mul(28)?.checked_add(21)?;
    if raw.len() < needed {
        return None;
    }
    let mut verts = Vec::with_capacity(num_verts);
    let mut off = 21;
    for _ in 0..num_verts {
        let flag = u32::from_le_bytes(raw[off..off + 4].try_into().ok()?);
        let x = f32::from_le_bytes(raw[off + 4..off + 8].try_into().ok()?) as f64;
        let y = f32::from_le_bytes(raw[off + 8..off + 12].try_into().ok()?) as f64;
        let in_x = f32::from_le_bytes(raw[off + 12..off + 16].try_into().ok()?) as f64;
        let in_y = f32::from_le_bytes(raw[off + 16..off + 20].try_into().ok()?) as f64;
        let out_x = f32::from_le_bytes(raw[off + 20..off + 24].try_into().ok()?) as f64;
        let out_y = f32::from_le_bytes(raw[off + 24..off + 28].try_into().ok()?) as f64;
        if ![x, y, in_x, in_y, out_x, out_y].iter().all(|v| v.is_finite()) {
            return None;
        }
        off += 28;
        verts.push(BezierVertex {
            x,
            y,
            in_x,
            in_y,
            out_x,
            out_y,
            smooth: flag != 0,
        });
    }
    let closed = raw.get(off).copied().unwrap_or(1) != 0;
    Some((verts, closed))
}

/// Encode vertices into Premiere Pro 2026 `AE.ADBE AEMask2` `Path` (`ParameterID = 7`) binary format.
pub fn encode_aemask2_path(verts: &[BezierVertex], closed: bool) -> Vec<u8> {
    let subpath_len = (8 + verts.len() * 28 + 1) as u32;
    let mut out = Vec::with_capacity(21 + verts.len() * 28 + 1);
    out.extend_from_slice(&2u32.to_le_bytes()); // version = 2
    out.extend_from_slice(&1u32.to_le_bytes()); // num_paths = 1
    out.push(0x56); // 'V' subpath header marker
    out.extend_from_slice(&subpath_len.to_le_bytes()); // subpath byte length (subver + nverts + verts + closed)
    out.extend_from_slice(&2u32.to_le_bytes()); // subpath version = 2
    out.extend_from_slice(&(verts.len() as u32).to_le_bytes());
    for v in verts {
        out.extend_from_slice(&(if v.smooth { 1u32 } else { 0u32 }).to_le_bytes());
        out.extend_from_slice(&(v.x as f32).to_le_bytes());
        out.extend_from_slice(&(v.y as f32).to_le_bytes());
        out.extend_from_slice(&(v.in_x as f32).to_le_bytes());
        out.extend_from_slice(&(v.in_y as f32).to_le_bytes());
        out.extend_from_slice(&(v.out_x as f32).to_le_bytes());
        out.extend_from_slice(&(v.out_y as f32).to_le_bytes());
    }
    out.push(if closed { 1 } else { 0 });
    out
}

/// Decoded Premiere Pro 2026 `AE.ADBE AEMask2` `Tracker` (`ParameterID = 6`) single keyframe payload.
#[derive(Debug, Clone)]
pub struct DecodedPremiereTrackerFrame {
    /// Row-major 3×3 full world transform matrix `m1` mapping raw `Path` normalized `[0..1]` coords to screen `[0..1]`.
    pub m1_row: [f64; 9],
    /// Row-major 3×3 tracker delta matrix `m2`.
    pub m2_row: [f64; 9],
    pub ref_pos: (f64, f64),
    pub ref_anchor: (f64, f64),
    pub ref_scale: (f64, f64),
    pub ref_rot: f64,
}

pub fn decode_aemask2_tracker_frame(raw: &[u8]) -> Option<DecodedPremiereTrackerFrame> {
    if raw.len() < 104 {
        return None;
    }
    let _ver = u32::from_le_bytes(raw[0..4].try_into().ok()?);
    let mut flts = [0.0f64; 25];
    for (i, dst) in flts.iter_mut().enumerate() {
        let off = 4 + i * 4;
        let v = f32::from_le_bytes(raw[off..off + 4].try_into().ok()?) as f64;
        if !v.is_finite() {
            return None;
        }
        *dst = v;
    }
    let m1_col: [f64; 9] = flts[0..9].try_into().ok()?;
    let m2_col: [f64; 9] = flts[9..18].try_into().ok()?;
    Some(DecodedPremiereTrackerFrame {
        m1_row: mat3_transpose(&m1_col),
        m2_row: mat3_transpose(&m2_col),
        ref_pos: (flts[18], flts[19]),
        ref_anchor: (flts[20], flts[21]),
        ref_scale: (flts[22], flts[23]),
        ref_rot: flts[24],
    })
}

/// Encode a canonical row-major normalized `[0..1]` homography `h_norm` into Premiere's 104-byte
/// `AEMask2` `Tracker` (`ParameterID = 6`) keyframe payload (with `base_pos = base_anchor = (cx, cy)`,
/// `scale = (1.0, 1.0)`, `rot = 0.0` so `m1 = h_norm`).
pub fn encode_aemask2_tracker_frame(h_norm_row: &[f64; 9], cx: f64, cy: f64) -> Vec<u8> {
    let m1_col = mat3_transpose(h_norm_row);
    // m2 applies h_norm right-multiplied by T(cx, cy), preserving projective denominator h[6]*cx + h[7]*cy + h[8]
    let t_center = [1.0, 0.0, cx, 0.0, 1.0, cy, 0.0, 0.0, 1.0];
    let m2_row = mat3_mul(h_norm_row, &t_center);
    let m2_col = mat3_transpose(&m2_row);

    let mut out = Vec::with_capacity(104);
    out.extend_from_slice(&1u32.to_le_bytes()); // version = 1
    for v in m1_col {
        out.extend_from_slice(&(v as f32).to_le_bytes());
    }
    for v in m2_col {
        out.extend_from_slice(&(v as f32).to_le_bytes());
    }
    for v in [cx, cy, cx, cy, 1.0, 1.0, 0.0] {
        out.extend_from_slice(&(v as f32).to_le_bytes());
    }
    out
}

/// Build the 3×3 row-major transform matrix in normalized `[0..1]` (`+Y` down) coordinates
/// corresponding to Premiere `AEMask2` `(Position, Anchor, ScaleWidth/100, ScaleHeight/100, RotationDeg)`.
fn premiere_mask_transform_matrix(
    pos: (f64, f64),
    anchor: (f64, f64),
    scale_w: f64,
    scale_h: f64,
    rot_deg: f64,
    frame_w: f64,
    frame_h: f64,
) -> [f64; 9] {
    let w = frame_w.max(1.0);
    let h = frame_h.max(1.0);
    // Translate(-anchor) -> Scale(scale_w, scale_h) -> Pixel-space Rotate(rot_deg) -> Translate(+pos)
    let t_neg = [1.0, 0.0, -anchor.0, 0.0, 1.0, -anchor.1, 0.0, 0.0, 1.0];
    let s = [scale_w, 0.0, 0.0, 0.0, scale_h, 0.0, 0.0, 0.0, 1.0];
    let (sin_r, cos_r) = rot_deg.to_radians().sin_cos();
    let to_px = [w, 0.0, 0.0, 0.0, h, 0.0, 0.0, 0.0, 1.0];
    let from_px = [1.0 / w, 0.0, 0.0, 0.0, 1.0 / h, 0.0, 0.0, 0.0, 1.0];
    let rot_px = [cos_r, -sin_r, 0.0, sin_r, cos_r, 0.0, 0.0, 0.0, 1.0];
    let r = mat3_mul(&from_px, &mat3_mul(&rot_px, &to_px));
    let t_pos = [1.0, 0.0, pos.0, 0.0, 1.0, pos.1, 0.0, 0.0, 1.0];
    mat3_mul(&t_pos, &mat3_mul(&r, &mat3_mul(&s, &t_neg)))
}

fn child_text_trim<'a>(node: Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .map(str::trim)
}

fn parse_scalar_start(param: Node<'_, '_>) -> Option<f64> {
    let skf = child_text_trim(param, "StartKeyframe")?;
    let val = skf.split(',').nth(1)?;
    val.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_bool_start(param: Node<'_, '_>) -> Option<bool> {
    let skf = child_text_trim(param, "StartKeyframe")?;
    let val = skf.split(',').nth(1)?.trim();
    if val.eq_ignore_ascii_case("true") {
        Some(true)
    } else if val.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn parse_point_start(param: Node<'_, '_>) -> Option<(f64, f64)> {
    let skf = child_text_trim(param, "StartKeyframe")?;
    let val = skf.split(',').nth(1)?.trim();
    let (xs, ys) = val.split_once(':')?;
    let x = xs.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    let y = ys.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some((x, y))
}

fn parse_scalar_keyframes_ticks(param: Node<'_, '_>) -> Vec<(i64, f64)> {
    let mut out = Vec::new();
    let Some(kfs) = child_text_trim(param, "Keyframes") else {
        return out;
    };
    for part in kfs.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let mut it = part.split(',');
        let (Some(ts), Some(vs)) = (it.next(), it.next()) else {
            continue;
        };
        if let (Ok(t), Ok(v)) = (ts.trim().parse::<i64>(), vs.trim().parse::<f64>())
            && v.is_finite()
        {
            out.push((t, v));
        }
    }
    out.sort_by_key(|(t, _)| *t);
    out
}

fn parse_point_keyframes_ticks(param: Node<'_, '_>) -> Vec<(i64, (f64, f64))> {
    let mut out = Vec::new();
    let Some(kfs) = child_text_trim(param, "Keyframes") else {
        return out;
    };
    for part in kfs.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let mut it = part.split(',');
        let (Some(ts), Some(vs)) = (it.next(), it.next()) else {
            continue;
        };
        let Some((xs, ys)) = vs.trim().split_once(':') else {
            continue;
        };
        if let (Ok(t), Ok(x), Ok(y)) = (
            ts.trim().parse::<i64>(),
            xs.trim().parse::<f64>(),
            ys.trim().parse::<f64>(),
        ) && x.is_finite()
            && y.is_finite()
        {
            out.push((t, (x, y)));
        }
    }
    out.sort_by_key(|(t, _)| *t);
    out
}

fn resolve_arb_start_bytes(
    param: Node<'_, '_>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
) -> Option<Vec<u8>> {
    let skv = param
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "StartKeyframeValue")?;
    let b64: String = skv
        .text()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if !b64.is_empty()
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&b64)
    {
        return Some(bytes);
    }
    if let Some(hash) = skv.attribute("BinaryHash").map(str::trim)
        && let Some(bytes) = arb_hash_index.get(hash)
    {
        return Some(bytes.clone());
    }
    None
}

fn parse_arb_keyframes_ticks(param: Node<'_, '_>) -> Vec<(i64, Vec<u8>)> {
    let mut out = Vec::new();
    let Some(kfs) = child_text_trim(param, "Keyframes") else {
        return out;
    };
    for part in kfs.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((ts, b64_raw)) = part.split_once(',') else {
            continue;
        };
        let b64: String = b64_raw.chars().filter(|c| !c.is_whitespace()).collect();
        if let (Ok(t), Ok(bytes)) = (
            ts.trim().parse::<i64>(),
            base64::engine::general_purpose::STANDARD.decode(&b64),
        ) {
            out.push((t, bytes));
        }
    }
    out.sort_by_key(|(t, _)| *t);
    out
}

fn sample_scalar_at(kfs: &[(i64, f64)], t: i64, default: f64) -> f64 {
    if kfs.is_empty() {
        return default;
    }
    if t <= kfs[0].0 {
        return kfs[0].1;
    }
    if t >= kfs[kfs.len() - 1].0 {
        return kfs[kfs.len() - 1].1;
    }
    for w in kfs.windows(2) {
        if t >= w[0].0 && t <= w[1].0 {
            let dt = (w[1].0 as i128 - w[0].0 as i128) as f64;
            if dt <= 0.0 {
                return w[0].1;
            }
            let alpha = (t as i128 - w[0].0 as i128) as f64 / dt;
            return w[0].1 + (w[1].1 - w[0].1) * alpha;
        }
    }
    kfs[0].1
}

fn sample_point_at(kfs: &[(i64, (f64, f64))], t: i64, default: (f64, f64)) -> (f64, f64) {
    if kfs.is_empty() {
        return default;
    }
    if t <= kfs[0].0 {
        return kfs[0].1;
    }
    if t >= kfs[kfs.len() - 1].0 {
        return kfs[kfs.len() - 1].1;
    }
    for w in kfs.windows(2) {
        if t >= w[0].0 && t <= w[1].0 {
            let dt = (w[1].0 as i128 - w[0].0 as i128) as f64;
            if dt <= 0.0 {
                return w[0].1;
            }
            let alpha = (t as i128 - w[0].0 as i128) as f64 / dt;
            return (
                w[0].1.0 + (w[1].1.0 - w[0].1.0) * alpha,
                w[0].1.1 + (w[1].1.1 - w[0].1.1) * alpha,
            );
        }
    }
    kfs[0].1
}

/// Extract trailing Object Mask prompt `(x, y)` pixel coordinates & tick timestamp from Premiere 2026
/// `User Interactions` (`ParameterID = 23`) FlatBuffers payload.
fn parse_object_mask_prompts(
    raw: &[u8],
    clip_in_ticks: i64,
    speed_factor: f64,
    frame_w: f64,
    frame_h: f64,
) -> Vec<AiMaskPrompt> {
    if raw.len() < 16 {
        return Vec::new();
    }
    // Verified Premiere 2026 layout: the last 8 bytes store `<f32 x_px><f32 y_px>`
    let x_px = f32::from_le_bytes(raw[raw.len() - 8..raw.len() - 4].try_into().unwrap()) as f64;
    let y_px = f32::from_le_bytes(raw[raw.len() - 4..].try_into().unwrap()) as f64;
    if !x_px.is_finite()
        || !y_px.is_finite()
        || x_px < 0.0
        || y_px < 0.0
        || x_px > frame_w * 4.0
        || y_px > frame_h * 4.0
    {
        return Vec::new();
    }

    // Best-effort scan for the interaction tick timestamp near the end of the FlatBuffers table
    let mut prompt_ticks = clip_in_ticks;
    let max_prompt_ticks = clip_in_ticks.saturating_add(ADOBE_TICKS_PER_SECOND * 3600);
    for off in (0..raw.len().saturating_sub(16)).step_by(4) {
        let v = i64::from_le_bytes(raw[off..off + 8].try_into().unwrap());
        if v >= clip_in_ticks && v <= max_prompt_ticks {
            prompt_ticks = v;
        }
    }
    let time_sec = ((prompt_ticks.saturating_sub(clip_in_ticks)) as f64
        / (ADOBE_TICKS_PER_SECOND as f64 * speed_factor.max(1e-4)))
    .max(0.0);

    vec![AiMaskPrompt {
        time_sec,
        x: (x_px / frame_w.max(1.0)).clamp(0.0, 1.0),
        y: (y_px / frame_h.max(1.0)).clamp(0.0, 1.0),
        positive: true,
    }]
}

/// Parse all `<SubComponents>` masks (`AE.ADBE AEMask2`) attached to a Premiere `VideoFilterComponent`.
pub fn parse_filter_masks<'a>(
    filter_node: Node<'a, 'a>,
    by_id: &HashMap<&'a str, Node<'a, 'a>>,
    arb_hash_index: &HashMap<String, Vec<u8>>,
    clip_in_ticks: i64,
    speed_factor: f64,
    frame_w: f64,
    frame_h: f64,
) -> Vec<MaskLayer> {
    let mut masks = Vec::new();
    let Some(sub_comps) = filter_node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "SubComponents")
    else {
        return masks;
    };

    for (idx, sub_ref) in sub_comps
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "SubComponent")
        .enumerate()
    {
        let Some(oid) = sub_ref.attribute("ObjectRef") else {
            continue;
        };
        let Some(&sub_node) = by_id.get(oid) else {
            continue;
        };
        let match_name = child_text_trim(sub_node, "MatchName").unwrap_or("");
        if !match_name.eq_ignore_ascii_case("AE.ADBE AEMask2")
            && !match_name.to_ascii_lowercase().contains("aemask")
        {
            continue;
        }

        let Some(comp) = sub_node
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "Component")
        else {
            continue;
        };
        let bypassed = child_text_trim(comp, "Bypass")
            .map(|s| s.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let display_name = child_text_trim(comp, "DisplayName")
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("Mask {}", idx + 1));

        let Some(params_el) = comp
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "Params")
        else {
            continue;
        };

        let mut mask_type: i64 = 0;
        let mut blend_code: i64 = 0;
        let mut inverted = false;
        let mut feather_px = 0.0;
        let mut opacity = 100.0;
        let mut expansion_px = 0.0;
        let mut pos_start = (0.5, 0.5);
        let mut anchor_start = (0.5, 0.5);
        let mut scale_w_start = 100.0;
        let mut scale_h_start = 100.0;
        let mut rot_start = 0.0;

        let mut pos_kfs = Vec::new();
        let mut anchor_kfs = Vec::new();
        let mut scale_w_kfs = Vec::new();
        let mut scale_h_kfs = Vec::new();
        let mut rot_kfs = Vec::new();
        let mut path_bytes: Option<Vec<u8>> = None;
        let mut tracker_kfs: Vec<(i64, Vec<u8>)> = Vec::new();
        let mut user_interactions_bytes: Option<Vec<u8>> = None;

        for pref in params_el
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "Param")
        {
            let Some(poid) = pref.attribute("ObjectRef") else {
                continue;
            };
            let Some(&pnode) = by_id.get(poid) else {
                continue;
            };
            let pid: i64 = child_text_trim(pnode, "ParameterID")
                .and_then(|s| s.parse().ok())
                .unwrap_or(-1);
            match pid {
                6 => {
                    tracker_kfs = parse_arb_keyframes_ticks(pnode);
                }
                7 => {
                    path_bytes = resolve_arb_start_bytes(pnode, arb_hash_index).or_else(|| {
                        parse_arb_keyframes_ticks(pnode)
                            .into_iter()
                            .next()
                            .map(|(_, b)| b)
                    });
                }
                9 => {
                    if let Some(p) = parse_point_start(pnode) {
                        pos_start = p;
                    }
                    pos_kfs = parse_point_keyframes_ticks(pnode);
                }
                10 => {
                    if let Some(a) = parse_point_start(pnode) {
                        anchor_start = a;
                    }
                    anchor_kfs = parse_point_keyframes_ticks(pnode);
                }
                12 => {
                    if let Some(r) = parse_scalar_start(pnode) {
                        rot_start = r;
                    }
                    rot_kfs = parse_scalar_keyframes_ticks(pnode);
                }
                14 => {
                    if let Some(f) = parse_scalar_start(pnode) {
                        feather_px = f;
                    }
                }
                15 => {
                    if let Some(o) = parse_scalar_start(pnode) {
                        opacity = o.clamp(0.0, 100.0);
                    }
                }
                16 => {
                    if let Some(e) = parse_scalar_start(pnode) {
                        expansion_px = e;
                    }
                }
                17 => {
                    if let Some(inv) = parse_bool_start(pnode) {
                        inverted = inv;
                    }
                }
                21 => {
                    if let Some(bm) = parse_scalar_start(pnode) {
                        blend_code = bm.round() as i64;
                    }
                }
                22 => {
                    if let Some(ty) = parse_scalar_start(pnode) {
                        mask_type = ty.round() as i64;
                    }
                }
                23 => {
                    user_interactions_bytes = resolve_arb_start_bytes(pnode, arb_hash_index);
                }
                26 => {
                    if let Some(sh) = parse_scalar_start(pnode) {
                        scale_h_start = sh;
                    }
                    scale_h_kfs = parse_scalar_keyframes_ticks(pnode);
                }
                27 => {
                    if let Some(sw) = parse_scalar_start(pnode) {
                        scale_w_start = sw;
                    }
                    scale_w_kfs = parse_scalar_keyframes_ticks(pnode);
                }
                _ => {}
            }
        }

        let mut blend_mode = match blend_code {
            1 => MaskBlendMode::Subtract,
            2 => MaskBlendMode::Intersect,
            _ => MaskBlendMode::Add,
        };
        if blend_mode == MaskBlendMode::Intersect && inverted {
            blend_mode = MaskBlendMode::Subtract;
            inverted = false;
        }

        let feather = (feather_px / frame_w.max(1.0)).clamp(0.0, 0.5);
        let expansion = (expansion_px / frame_w.max(1.0)).clamp(-0.5, 0.5);

        // AI Object Mask (Type = 4)
        if mask_type == 4 {
            let prompts = user_interactions_bytes
                .as_deref()
                .map(|b| {
                    parse_object_mask_prompts(b, clip_in_ticks, speed_factor, frame_w, frame_h)
                })
                .unwrap_or_default();
            masks.push(MaskLayer {
                name: if display_name == "Mask2" {
                    "Object Mask".to_string()
                } else {
                    display_name
                },
                blend_mode,
                inverted,
                enabled: !bypassed,
                opacity,
                feather,
                expansion,
                geometry: MaskGeometry::AiMask {
                    ai_kind: AiMaskKind::ObjectMask,
                    prompts,
                    subject_hint: None,
                },
                keyframes: Vec::new(),
            });
            continue;
        }

        let Some((raw_verts, closed)) = path_bytes.as_deref().and_then(decode_aemask2_path) else {
            continue;
        };

        // Compute base transform mapping raw Path vertices -> initial screen [0..1] coordinates
        let m_base = premiere_mask_transform_matrix(
            pos_start,
            anchor_start,
            scale_w_start / 100.0,
            scale_h_start / 100.0,
            rot_start,
            frame_w,
            frame_h,
        );
        let m_base_inv = mat3_inv(&m_base).unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

        let transformed_verts: Vec<BezierVertex> = raw_verts
            .iter()
            .map(|v| {
                let (x, y) = mat3_apply_point(&m_base, v.x, v.y);
                let (ix, iy) = mat3_apply_point(&m_base, v.in_x, v.in_y);
                let (ox, oy) = mat3_apply_point(&m_base, v.out_x, v.out_y);
                BezierVertex {
                    x,
                    y,
                    in_x: ix,
                    in_y: iy,
                    out_x: ox,
                    out_y: oy,
                    smooth: v.smooth,
                }
            })
            .collect();

        let geometry = if mask_type == 1 && transformed_verts.len() == 4 {
            // Ellipse: recover center & rotation-invariant radii in pixel space from the 4 cardinal vertices
            let cx = transformed_verts.iter().map(|v| v.x).sum::<f64>() * 0.25;
            let cy = transformed_verts.iter().map(|v| v.y).sum::<f64>() * 0.25;
            let fw = frame_w.max(1.0);
            let fh = frame_h.max(1.0);
            let dx1 = (transformed_verts[1].x - transformed_verts[3].x) * fw;
            let dy1 = (transformed_verts[1].y - transformed_verts[3].y) * fh;
            let dx2 = (transformed_verts[2].x - transformed_verts[0].x) * fw;
            let dy2 = (transformed_verts[2].y - transformed_verts[0].y) * fh;
            let rx = (dx1.hypot(dy1) * 0.5 / fw).max(1e-4);
            let ry = (dx2.hypot(dy2) * 0.5 / fh).max(1e-4);
            let rotation_deg = if dx1.hypot(dy1) > 1e-6 {
                dy1.atan2(dx1).to_degrees()
            } else {
                rot_start
            };
            MaskGeometry::Ellipse {
                center_x: cx,
                center_y: cy,
                radius_x: rx,
                radius_y: ry,
                rotation_deg,
            }
        } else if (mask_type == 2 || transformed_verts.iter().all(|v| !v.smooth))
            && transformed_verts.len() == 4
        {
            MaskGeometry::Quad {
                corners: [
                    (transformed_verts[0].x, transformed_verts[0].y),
                    (transformed_verts[1].x, transformed_verts[1].y),
                    (transformed_verts[2].x, transformed_verts[2].y),
                    (transformed_verts[3].x, transformed_verts[3].y),
                ],
            }
        } else {
            MaskGeometry::Bezier {
                vertices: transformed_verts,
                closed,
            }
        };

        let (cx0, cy0, rx0, ry0, rot0) =
            geometry.bounding_center_and_radii_in_frame(frame_w, frame_h);
        let ticks_to_sec = |t: i64| -> f64 {
            ((t.saturating_sub(clip_in_ticks)) as f64
                / (ADOBE_TICKS_PER_SECOND as f64 * speed_factor.max(1e-4)))
            .max(0.0)
        };

        // Merge tracked 3×3 matrices (Param 6) and any manual transform keyframes (Params 9/10/12/26/27)
        let mut kf_map: BTreeMap<i64, MaskKeyframe> = BTreeMap::new();
        let mut last_tracker_ticks: Option<i64> = None;

        for (t, bytes) in &tracker_kfs {
            let Some(tf) = decode_aemask2_tracker_frame(bytes) else {
                continue;
            };
            last_tracker_ticks = Some(*t);
            // kf[0] in Premiere often stores identity m1 (= no-op); compute relative homography.
            // Check all 9 entries (normalized by m[8]) so pure-shear / perspective frames aren't dropped.
            let m8 = tf.m1_row[8];
            let is_identity = m8.is_finite()
                && m8.abs() > 1e-9
                && (tf.m1_row[0] / m8 - 1.0).abs() < 1e-6
                && (tf.m1_row[1] / m8).abs() < 1e-6
                && (tf.m1_row[2] / m8).abs() < 1e-6
                && (tf.m1_row[3] / m8).abs() < 1e-6
                && (tf.m1_row[4] / m8 - 1.0).abs() < 1e-6
                && (tf.m1_row[5] / m8).abs() < 1e-6
                && (tf.m1_row[6] / m8).abs() < 1e-6
                && (tf.m1_row[7] / m8).abs() < 1e-6;
            let h_rel = if is_identity {
                [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
            } else {
                mat3_mul(&tf.m1_row, &m_base_inv)
            };
            let (cx, cy, rx, ry, rot_deg) =
                decompose_homography_for_ellipse(&h_rel, cx0, cy0, rx0, ry0, rot0, frame_w, frame_h);
            kf_map.insert(
                *t,
                MaskKeyframe {
                    time_sec: ticks_to_sec(*t),
                    center_x: cx,
                    center_y: cy,
                    radius_x: rx,
                    radius_y: ry,
                    rotation_deg: rot_deg,
                    feather: Some(feather),
                    homography: Some(h_rel),
                },
            );
        }

        // Collect manual transform keyframes (especially those outside/after the tracker span)
        let mut manual_ticks: Vec<i64> = Vec::new();
        for (t, _) in &pos_kfs {
            manual_ticks.push(*t);
        }
        for (t, _) in &anchor_kfs {
            manual_ticks.push(*t);
        }
        for (t, _) in &scale_w_kfs {
            manual_ticks.push(*t);
        }
        for (t, _) in &scale_h_kfs {
            manual_ticks.push(*t);
        }
        for (t, _) in &rot_kfs {
            manual_ticks.push(*t);
        }
        manual_ticks.sort_unstable();
        manual_ticks.dedup();

        if manual_ticks.len() > 1 || (last_tracker_ticks.is_some() && !manual_ticks.is_empty()) {
            for t in manual_ticks {
                // Keep tracker keyframes inside the tracker span; append manual edits outside it
                if let Some(lt) = last_tracker_ticks
                    && t <= lt
                {
                    continue;
                }
                let p = sample_point_at(&pos_kfs, t, pos_start);
                let a = sample_point_at(&anchor_kfs, t, anchor_start);
                let sw = sample_scalar_at(&scale_w_kfs, t, scale_w_start) / 100.0;
                let sh = sample_scalar_at(&scale_h_kfs, t, scale_h_start) / 100.0;
                let rot = sample_scalar_at(&rot_kfs, t, rot_start);
                let m_frame = premiere_mask_transform_matrix(p, a, sw, sh, rot, frame_w, frame_h);
                let h_rel = mat3_mul(&m_frame, &m_base_inv);
                let (cx, cy, rx, ry, rot_deg) =
                    decompose_homography_for_ellipse(&h_rel, cx0, cy0, rx0, ry0, rot0, frame_w, frame_h);
                kf_map.insert(
                    t,
                    MaskKeyframe {
                        time_sec: ticks_to_sec(t),
                        center_x: cx,
                        center_y: cy,
                        radius_x: rx,
                        radius_y: ry,
                        rotation_deg: rot_deg,
                        feather: Some(feather),
                        homography: if last_tracker_ticks.is_some() {
                            Some(h_rel)
                        } else {
                            None
                        },
                    },
                );
            }
        }

        masks.push(MaskLayer {
            name: if display_name == "Mask2" {
                format!("Mask {}", idx + 1)
            } else {
                display_name
            },
            blend_mode,
            inverted,
            enabled: !bypassed,
            opacity,
            feather,
            expansion,
            geometry,
            keyframes: kf_map.into_values().collect(),
        });
    }

    masks
}

// ── Writing Premiere Pro 2026 `AE.ADBE AEMask2` SubComponents ────────

pub struct PremiereMaskXmlEmit {
    pub subcomponent_id: u64,
    pub xml_objects: Vec<String>,
}

fn finite_or(v: f64, default: f64) -> f64 {
    if v.is_finite() { v } else { default }
}

fn fmt_f64(v: f64) -> String {
    let v = finite_or(v, 0.0);
    if v.abs() < 1e-12 {
        "0.".to_string()
    } else {
        format!("{v:.6}")
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_scalar_param_xml(
    oid: u64,
    pid: u32,
    name: &str,
    class_id: &str,
    val_str: &str,
    kfs_str: Option<&str>,
    control_type: Option<u32>,
    discontinuous: bool,
    lower_bound: Option<&str>,
    upper_bound: Option<&str>,
    lower_ui_bound: Option<&str>,
    upper_ui_bound: Option<&str>,
) -> String {
    let mut body = String::new();
    if !name.is_empty() {
        body.push_str(&format!("\t\t<Name>{name}</Name>\n"));
    }
    if discontinuous {
        body.push_str("\t\t<DiscontinuousInterpolate>true</DiscontinuousInterpolate>\n");
    }
    if let Some(lo_ui) = lower_ui_bound {
        body.push_str(&format!("\t\t<LowerUIBound>{lo_ui}</LowerUIBound>\n"));
    }
    if let Some(ct) = control_type {
        body.push_str(&format!("\t\t<ParameterControlType>{ct}</ParameterControlType>\n"));
    }
    if kfs_str.is_some() {
        body.push_str("\t\t<IsTimeVarying>true</IsTimeVarying>\n");
    }
    body.push_str(&format!("\t\t<ParameterID>{pid}</ParameterID>\n"));
    if let Some(hi_ui) = upper_ui_bound {
        body.push_str(&format!("\t\t<UpperUIBound>{hi_ui}</UpperUIBound>\n"));
    }
    body.push_str(&format!(
        "\t\t<StartKeyframe>{PREMIERE_STATIC_KF_TIME},{val_str},0,0,0,0,0,0</StartKeyframe>\n"
    ));
    if let Some(kfs) = kfs_str {
        body.push_str(&format!("\t\t<Keyframes>{kfs}</Keyframes>\n"));
    }
    if let Some(lo) = lower_bound {
        body.push_str(&format!("\t\t<LowerBound>{lo}</LowerBound>\n"));
    }
    if let Some(hi) = upper_bound {
        body.push_str(&format!("\t\t<UpperBound>{hi}</UpperBound>\n"));
    }
    format!(
        "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"{class_id}\" Version=\"10\">\n\
         {body}\
         \t</VideoComponentParam>"
    )
}

fn emit_point_param_xml(
    oid: u64,
    pid: u32,
    name: &str,
    x: f64,
    y: f64,
    kfs_str: Option<&str>,
) -> String {
    let (tv_tag, kf_tag) = if let Some(kfs) = kfs_str {
        (
            "\t\t<IsTimeVarying>true</IsTimeVarying>\n".to_string(),
            format!("\t\t<Keyframes>{kfs}</Keyframes>\n"),
        )
    } else {
        (String::new(), String::new())
    };
    format!(
        "\t<PointComponentParam ObjectID=\"{oid}\" ClassID=\"ca81d347-309b-44d2-acc7-1c572efb973c\" Version=\"4\">\n\
         \t\t<Name>{name}</Name>\n\
         {tv_tag}\
         \t\t<ParameterID>{pid}</ParameterID>\n\
         \t\t<StartKeyframe>{PREMIERE_STATIC_KF_TIME},{x:.6}:{y:.6},0,0,0,0,0,0,5,4,0,0,0,0</StartKeyframe>\n\
         {kf_tag}\
         \t</PointComponentParam>"
    )
}

fn emit_arb_mask_param_xml(
    oid: u64,
    pid: u32,
    name: &str,
    start_b64: &str,
    kfs_str: Option<&str>,
) -> String {
    let (tv_tag, kf_tag) = if let Some(kfs) = kfs_str {
        (
            "\t\t<IsTimeVarying>true</IsTimeVarying>\n".to_string(),
            format!("\t\t<Keyframes>{kfs}</Keyframes>\n"),
        )
    } else {
        (String::new(), String::new())
    };
    let val_tag = if start_b64.is_empty() {
        "\t\t<StartKeyframeValue Encoding=\"base64\" />\n".to_string()
    } else {
        let bh = crate::text::premiere_binary_hash_b64(start_b64);
        format!(
            "\t\t<StartKeyframeValue Encoding=\"base64\" BinaryHash=\"{bh}\">{start_b64}</StartKeyframeValue>\n"
        )
    };
    format!(
        "\t<ArbVideoComponentParam ObjectID=\"{oid}\" ClassID=\"313e54d4-6903-49ad-b0bf-8262cdd10f4e\" Version=\"3\">\n\
         \t\t<Name>{name}</Name>\n\
         \t\t<ParameterControlType>22</ParameterControlType>\n\
         {tv_tag}\
         \t\t<ParameterID>{pid}</ParameterID>\n\
         \t\t<StartKeyframePosition>{PREMIERE_STATIC_KF_TIME}</StartKeyframePosition>\n\
         {kf_tag}\
         {val_tag}\
         \t</ArbVideoComponentParam>"
    )
}

const BOOL_CID: &str = "cc12343e-f113-4d3b-ae05-b287db77d461";
const FLOAT_CID: &str = "a4ff2d6e-7ac2-44f8-9d52-17d9ca50e542";
const ANGLE_CID: &str = "fe47129e-6c94-4fc0-95d5-c056a517aaf3";
const ENUM_CID: &str = "6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8";

/// Verified Premiere Pro 2026 `AE.ADBE AEMask2` 112-byte `kcin` `PremiereFilterPrivateData`.
const AEMASK2_PRIVATE_DATA_B64: &str = "a2NpbgEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAIDl+f//////AQAAAAAAAACA5fn//////wEAAAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
/// Verified Premiere Pro 2026 default 104-byte identity `Tracker` (`ParameterID = 6`) payload.
const AEMASK2_DEFAULT_TRACKER6_B64: &str = "AQAAAAAAgD8AAAAAAAAAAAAAAAAAAIA/AAAAAAAAAAAAAAAAAACAPwAAgD8AAAAAAAAAAAAAAAAAAIA/AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAAAAAAIA/AACAPwAAAAA=";
/// Verified Premiere Pro 2026 default 100-byte Object Mask `Tracker` (`ParameterID = 24`) FlatBuffer.
const AEMASK2_DEFAULT_TRACKER24_B64: &str = "DAAAAAgADAAEAAgACAAAABgAAABMAAAAEAAMAAAAAAAAAAcAAAAIABAAAAAAAAAABAAAACQAAABmMWFjNWIxOC1lN2IyLTQxNjQtOThlNi1iNzU5OTJiNjBkYTQAAAAAAAAAAA==";
/// Verified Premiere Pro 2026 default 40-byte empty `User Interactions` (`ParameterID = 23`) FlatBuffer.
const AEMASK2_DEFAULT_USER_INTERACTIONS_B64: &str = "EAAAAAAACgAMAAAABAAIAAoAAAAIAAAADAAAAAAAAAAAAAAAAAAAAA==";

/// Emit a Premiere Pro 2026 `AE.ADBE AEMask2` `<VideoFilterComponent>` subcomponent for one
/// non-AI `MaskLayer` (static, manually keyframed, or 3×3 homography tracked).
#[allow(clippy::too_many_arguments)]
pub fn build_aemask2_subcomponent(
    mask: &MaskLayer,
    alloc_id: &mut dyn FnMut() -> u64,
    subcomp_id_num: u32,
    clip_in_ticks: i64,
    speed_factor: f64,
    frame_w: f64,
    frame_h: f64,
) -> Option<PremiereMaskXmlEmit> {
    if !mask.enabled || mask.is_ai_mask() {
        return None;
    }
    let verts = mask.geometry.to_bezier_vertices(frame_w, frame_h)?;
    let (cx0, cy0, rx0, ry0, rot0) =
        mask.geometry.bounding_center_and_radii_in_frame(frame_w, frame_h);
    let mask_type_code = match mask.geometry {
        MaskGeometry::Ellipse { .. } => 1,
        MaskGeometry::Quad { .. } => 2,
        MaskGeometry::Bezier { .. } => 3,
        MaskGeometry::AiMask { .. } => return None,
    };
    let (blend_mode, inverted) = mask.normalized_blend_and_invert();
    let blend_code = match blend_mode {
        MaskBlendMode::Add => 0,
        MaskBlendMode::Subtract => 1,
        MaskBlendMode::Intersect => 2,
    };

    let is_closed = match &mask.geometry {
        MaskGeometry::Bezier { closed, .. } => *closed,
        _ => true,
    };
    let path_bin = encode_aemask2_path(&verts, is_closed);
    let path_b64 = base64::engine::general_purpose::STANDARD.encode(&path_bin);

    let cx0 = finite_or(cx0, 0.5);
    let cy0 = finite_or(cy0, 0.5);
    let rx0 = finite_or(rx0, 0.25);
    let ry0 = finite_or(ry0, 0.25);
    let rot0 = finite_or(rot0, 0.0);

    let sec_to_ticks = |sec: f64| -> i64 {
        let sec = finite_or(sec, 0.0);
        clip_in_ticks.saturating_add(
            (sec * speed_factor.max(1e-4) * ADOBE_TICKS_PER_SECOND as f64).round() as i64,
        )
    };

    let has_homographies = mask.keyframes.iter().any(|k| k.homography.is_some());
    let has_manual_kfs = !has_homographies && mask.keyframes.len() > 1;

    let tracker_kfs_str = if has_homographies {
        let mut s = String::new();
        for kf in &mask.keyframes {
            let mut h = kf
                .homography
                .unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
            if !h.iter().all(|v| v.is_finite()) {
                h = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
            }
            let raw = encode_aemask2_tracker_frame(&h, cx0, cy0);
            let b64 = base64::engine::general_purpose::STANDARD.encode(&raw);
            let ticks = sec_to_ticks(kf.time_sec);
            s.push_str(&format!("{ticks},{b64};"));
        }
        Some(s)
    } else {
        None
    };

    let (pos_kfs_str, sw_kfs_str, sh_kfs_str, rot_kfs_str) = if has_manual_kfs {
        let mut pk = String::new();
        let mut swk = String::new();
        let mut shk = String::new();
        let mut rk = String::new();
        for kf in &mask.keyframes {
            if !kf.time_sec.is_finite() {
                continue;
            }
            let t = sec_to_ticks(kf.time_sec);
            let kcx = finite_or(kf.center_x, cx0);
            let kcy = finite_or(kf.center_y, cy0);
            pk.push_str(&format!(
                "{t},{kcx:.6}:{kcy:.6},0,0,0,0.16666666666666666,0,0.16666666666666666,5,4,0,0,0,0;"
            ));
            let sw = if rx0 > 1e-6 && kf.radius_x.is_finite() {
                (kf.radius_x / rx0 * 100.0).clamp(1.0, 1000.0)
            } else {
                100.0
            };
            let sh = if ry0 > 1e-6 && kf.radius_y.is_finite() {
                (kf.radius_y / ry0 * 100.0).clamp(1.0, 1000.0)
            } else {
                100.0
            };
            let drot = finite_or(kf.rotation_deg, rot0) - rot0;
            swk.push_str(&format!(
                "{t},{sw:.6},0,0,0,0.16666666666666666,0,0.16666666666666666;"
            ));
            shk.push_str(&format!(
                "{t},{sh:.6},0,0,0,0.16666666666666666,0,0.16666666666666666;"
            ));
            rk.push_str(&format!(
                "{t},{drot:.6},0,0,0,0.16666666666666666,0,0.16666666666666666;"
            ));
        }
        (Some(pk), Some(swk), Some(shk), Some(rk))
    } else {
        (None, None, None, None)
    };

    let feather_px = (finite_or(mask.feather, 0.0) * frame_w).clamp(0.0, 500.0);
    let expansion_px = (finite_or(mask.expansion, 0.0) * frame_w).clamp(-500.0, 500.0);
    let opacity_pct = finite_or(mask.opacity, 100.0).clamp(0.0, 100.0);
    let tracked_flag = if has_homographies { "true" } else { "false" };

    let mut objs = Vec::new();
    let mut param_ids = Vec::new();

    let mut push_p = |oid: u64, xml: String| {
        param_ids.push(oid);
        objs.push(xml);
    };

    // Exact 35-parameter layout verified against live Premiere Pro 2026 `Lumetri_Masks.prproj`.
    // 0..6: Mask tracking group / toggle booleans
    let p1 = alloc_id();
    push_p(
        p1,
        emit_scalar_param_xml(p1, 1, "", BOOL_CID, "false", None, Some(11), false, None, Some("false"), None, None),
    );
    let p2 = alloc_id();
    push_p(
        p2,
        emit_scalar_param_xml(p2, 2, "", BOOL_CID, "false", None, Some(16), false, None, None, None, None),
    );
    let p3 = alloc_id();
    push_p(
        p3,
        emit_scalar_param_xml(p3, 3, "", BOOL_CID, "false", None, Some(16), false, None, None, None, None),
    );
    let p4 = alloc_id();
    push_p(
        p4,
        emit_scalar_param_xml(p4, 4, "", BOOL_CID, tracked_flag, None, Some(16), false, None, None, None, None),
    );
    let p19 = alloc_id();
    push_p(
        p19,
        emit_scalar_param_xml(p19, 19, "", BOOL_CID, "false", None, Some(16), false, None, None, None, None),
    );
    let p20 = alloc_id();
    push_p(
        p20,
        emit_scalar_param_xml(p20, 20, "", BOOL_CID, tracked_flag, None, Some(16), false, None, None, None, None),
    );
    let p5 = alloc_id();
    push_p(
        p5,
        emit_scalar_param_xml(p5, 5, "", BOOL_CID, "false", None, Some(12), false, None, Some("false"), None, None),
    );
    // 7..9: Tracker (6), Object Tracker (24), Path (7)
    let p6 = alloc_id();
    push_p(
        p6,
        emit_arb_mask_param_xml(
            p6,
            6,
            "Tracker",
            AEMASK2_DEFAULT_TRACKER6_B64,
            tracker_kfs_str.as_deref(),
        ),
    );
    let p24 = alloc_id();
    push_p(
        p24,
        emit_arb_mask_param_xml(p24, 24, "Tracker", AEMASK2_DEFAULT_TRACKER24_B64, None),
    );
    let p7 = alloc_id();
    push_p(p7, emit_arb_mask_param_xml(p7, 7, "Path", &path_b64, None));
    // 10..18: Transform group (8, 9, 11, 26, 27, 28, 12, 10, 13)
    let p8 = alloc_id();
    push_p(
        p8,
        emit_scalar_param_xml(p8, 8, "Transform", BOOL_CID, "false", None, Some(11), false, None, Some("false"), None, None),
    );
    let p9 = alloc_id();
    push_p(
        p9,
        emit_point_param_xml(p9, 9, "Position", cx0, cy0, pos_kfs_str.as_deref()),
    );
    let p11 = alloc_id();
    push_p(p11, emit_point_param_xml(p11, 11, "Scale", 1.0, 1.0, None));
    let p26 = alloc_id();
    push_p(
        p26,
        emit_scalar_param_xml(
            p26,
            26,
            "Scale Height",
            FLOAT_CID,
            "100.",
            sh_kfs_str.as_deref(),
            None,
            false,
            Some("-5000"),
            Some("5000"),
            Some("0"),
            Some("200"),
        ),
    );
    let p27 = alloc_id();
    push_p(
        p27,
        emit_scalar_param_xml(
            p27,
            27,
            "Scale Width",
            FLOAT_CID,
            "100.",
            sw_kfs_str.as_deref(),
            None,
            false,
            Some("-5000"),
            Some("5000"),
            Some("0"),
            Some("200"),
        ),
    );
    let p28 = alloc_id();
    push_p(
        p28,
        emit_scalar_param_xml(p28, 28, "Uniform Scale", BOOL_CID, "false", None, None, false, None, None, None, None),
    );
    let p12 = alloc_id();
    push_p(
        p12,
        emit_scalar_param_xml(
            p12,
            12,
            "Rotation",
            ANGLE_CID,
            "0.",
            rot_kfs_str.as_deref(),
            Some(3),
            false,
            Some("-32768"),
            Some("32767"),
            None,
            None,
        ),
    );
    let p10 = alloc_id();
    push_p(
        p10,
        emit_point_param_xml(p10, 10, "Anchor Point", cx0, cy0, None),
    );
    let p13 = alloc_id();
    push_p(
        p13,
        emit_scalar_param_xml(p13, 13, "", BOOL_CID, "false", None, Some(12), false, None, Some("false"), None, None),
    );
    // 19..26: Sharpness group (30..37)
    let p30 = alloc_id();
    push_p(
        p30,
        emit_scalar_param_xml(p30, 30, "Sharpness", BOOL_CID, "false", None, Some(11), false, None, Some("false"), None, None),
    );
    let p31 = alloc_id();
    push_p(
        p31,
        emit_scalar_param_xml(p31, 31, "Sharpness Method", ENUM_CID, "0", None, None, true, Some("0"), Some("1"), None, None),
    );
    let p32 = alloc_id();
    push_p(
        p32,
        emit_scalar_param_xml(p32, 32, "Contrast", FLOAT_CID, "0.", None, None, false, Some("0"), Some("100"), None, None),
    );
    let p33 = alloc_id();
    push_p(
        p33,
        emit_scalar_param_xml(p33, 33, "Midpoint", FLOAT_CID, "50.", None, None, false, Some("0"), Some("100"), None, None),
    );
    let p34 = alloc_id();
    push_p(
        p34,
        emit_scalar_param_xml(p34, 34, "Input Black", FLOAT_CID, "0.", None, None, false, Some("0"), Some("255"), None, None),
    );
    let p35 = alloc_id();
    push_p(
        p35,
        emit_scalar_param_xml(p35, 35, "Input White", FLOAT_CID, "255.", None, None, false, Some("0"), Some("255"), None, None),
    );
    let p36 = alloc_id();
    push_p(
        p36,
        emit_scalar_param_xml(p36, 36, "Gamma", FLOAT_CID, "1.", None, None, false, Some("0.10000000149011612"), Some("4"), None, None),
    );
    let p37 = alloc_id();
    push_p(
        p37,
        emit_scalar_param_xml(p37, 37, "", BOOL_CID, "false", None, Some(12), false, None, Some("false"), None, None),
    );
    // 27..34: Feather (14), Opacity (15), Expansion (16), Inverted (17), 25, Blend Mode (21), Type (22), User Interactions (23)
    let p14 = alloc_id();
    push_p(
        p14,
        emit_scalar_param_xml(
            p14,
            14,
            "Feather",
            FLOAT_CID,
            &fmt_f64(feather_px),
            None,
            None,
            false,
            Some("0"),
            Some("5000"),
            None,
            Some("300"),
        ),
    );
    let p15 = alloc_id();
    push_p(
        p15,
        emit_scalar_param_xml(
            p15,
            15,
            "Opacity",
            FLOAT_CID,
            &fmt_f64(opacity_pct),
            None,
            None,
            false,
            Some("0"),
            Some("100"),
            None,
            None,
        ),
    );
    let p16 = alloc_id();
    push_p(
        p16,
        emit_scalar_param_xml(
            p16,
            16,
            "Expansion",
            FLOAT_CID,
            &fmt_f64(expansion_px),
            None,
            None,
            false,
            Some("-5000"),
            Some("5000"),
            Some("-300"),
            Some("300"),
        ),
    );
    let p17 = alloc_id();
    push_p(
        p17,
        emit_scalar_param_xml(
            p17,
            17,
            "",
            BOOL_CID,
            if inverted { "true" } else { "false" },
            None,
            None,
            false,
            None,
            None,
            None,
            None,
        ),
    );
    let p25 = alloc_id();
    push_p(
        p25,
        emit_scalar_param_xml(p25, 25, "", FLOAT_CID, "32.", None, None, false, Some("0"), Some("192"), None, None),
    );
    let p21 = alloc_id();
    push_p(
        p21,
        emit_scalar_param_xml(
            p21,
            21,
            "Blend Mode",
            ENUM_CID,
            &blend_code.to_string(),
            None,
            None,
            true,
            Some("0"),
            Some("2"),
            None,
            None,
        ),
    );
    let p22 = alloc_id();
    push_p(
        p22,
        emit_scalar_param_xml(
            p22,
            22,
            "Type",
            ENUM_CID,
            &mask_type_code.to_string(),
            None,
            Some(10),
            true,
            Some("0"),
            Some("4"),
            None,
            None,
        ),
    );
    let p23 = alloc_id();
    push_p(
        p23,
        emit_arb_mask_param_xml(
            p23,
            23,
            "User Interactions",
            AEMASK2_DEFAULT_USER_INTERACTIONS_B64,
            None,
        ),
    );

    let mut params_refs = String::new();
    for (i, pid) in param_ids.iter().enumerate() {
        params_refs.push_str(&format!(
            "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
        ));
    }

    let priv_hash = crate::text::premiere_binary_hash_b64(AEMASK2_PRIVATE_DATA_B64);
    let sub_cid = alloc_id();
    objs.push(format!(
        "\t<VideoFilterComponent ObjectID=\"{sub_cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
         \t\t<Component Version=\"7\">\n\
         \t\t\t<Node Version=\"1\">\n\
         \t\t\t\t<Properties Version=\"1\">\n\
         \t\t\t\t\t<BE.Mask.ClipFrameEditModeID>false</BE.Mask.ClipFrameEditModeID>\n\
         \t\t\t\t</Properties>\n\
         \t\t\t</Node>\n\
         \t\t\t<Params Version=\"1\">\n\
         {params_refs}\
         \t\t\t</Params>\n\
         \t\t\t<DisplayName>Mask2</DisplayName>\n\
         \t\t\t<InstanceName>{subcomp_id_num:02}</InstanceName>\n\
         \t\t</Component>\n\
         \t\t<PremiereFilterPrivateData Encoding=\"base64\" BinaryHash=\"{priv_hash}\">{AEMASK2_PRIVATE_DATA_B64}</PremiereFilterPrivateData>\n\
         \t\t<VideoFilterType>2</VideoFilterType>\n\
         \t\t<MatchName>AE.ADBE AEMask2</MatchName>\n\
         \t</VideoFilterComponent>"
    ));

    Some(PremiereMaskXmlEmit {
        subcomponent_id: sub_cid,
        xml_objects: objs,
    })
}
