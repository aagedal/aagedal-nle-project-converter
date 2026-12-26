use super::profile::parse_f64_locale;
use nle_core::{
    Clip, Marker, MarkerScope, PointKeyframe, ScalarKeyframe, SpeedKeyframe, TextAlignment,
    TextStyle, TitleData, TitleKind, Track, TrackKind,
};
use roxmltree::Document;
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn shift_scalar_keyframes_left(kfs: &mut Vec<ScalarKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let mut before: Option<ScalarKeyframe> = None;
    let mut after: Option<ScalarKeyframe> = None;
    for kf in kfs.iter() {
        if kf.time_sec < delta_sec - 1e-6 {
            before = Some(*kf);
        } else {
            after = Some(*kf);
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.time_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.time_sec - b.time_sec).max(1e-9);
            let frac = ((delta_sec - b.time_sec) / span).clamp(0.0, 1.0);
            Some(ScalarKeyframe {
                time_sec: 0.0,
                value: b.value + (a.value - b.value) * frac,
                interpolation: Default::default(),
            })
        }
        (Some(b), None) => Some(ScalarKeyframe {
            time_sec: 0.0,
            value: b.value,
            interpolation: Default::default(),
        }),
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.time_sec >= delta_sec - 1e-6 {
            kf.time_sec = (kf.time_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

pub(super) fn shift_point_keyframes_left(kfs: &mut Vec<PointKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let mut before: Option<PointKeyframe> = None;
    let mut after: Option<PointKeyframe> = None;
    for kf in kfs.iter() {
        if kf.time_sec < delta_sec - 1e-6 {
            before = Some(*kf);
        } else {
            after = Some(*kf);
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.time_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.time_sec - b.time_sec).max(1e-9);
            let frac = ((delta_sec - b.time_sec) / span).clamp(0.0, 1.0);
            Some(PointKeyframe {
                time_sec: 0.0,
                x: b.x + (a.x - b.x) * frac,
                y: b.y + (a.y - b.y) * frac,
                interpolation: Default::default(),
            })
        }
        (Some(b), None) => Some(PointKeyframe {
            time_sec: 0.0,
            x: b.x,
            y: b.y,
            interpolation: Default::default(),
        }),
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.time_sec >= delta_sec - 1e-6 {
            kf.time_sec = (kf.time_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

pub(super) fn shift_speed_keyframes_left(kfs: &mut Vec<SpeedKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.timeline_sec.total_cmp(&b.timeline_sec));
    let mut before: Option<SpeedKeyframe> = None;
    let mut after: Option<SpeedKeyframe> = None;
    for kf in kfs.iter() {
        if kf.timeline_sec < delta_sec - 1e-6 {
            before = Some(*kf);
        } else {
            after = Some(*kf);
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.timeline_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.timeline_sec - b.timeline_sec).max(1e-9);
            let frac = ((delta_sec - b.timeline_sec) / span).clamp(0.0, 1.0);
            Some(SpeedKeyframe {
                timeline_sec: 0.0,
                source_sec: b.source_sec + (a.source_sec - b.source_sec) * frac,
                ease_in_sec: 0.0,
                ease_out_sec: 0.0,
            })
        }
        (Some(b), None) => Some(SpeedKeyframe {
            timeline_sec: 0.0,
            source_sec: b.source_sec,
            ease_in_sec: 0.0,
            ease_out_sec: 0.0,
        }),
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.timeline_sec >= delta_sec - 1e-6 {
            kf.timeline_sec = (kf.timeline_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

pub(super) fn shift_mask_keyframes_left(kfs: &mut Vec<nle_core::MaskKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let mut before: Option<nle_core::MaskKeyframe> = None;
    let mut after: Option<nle_core::MaskKeyframe> = None;
    for kf in kfs.iter() {
        if kf.time_sec < delta_sec - 1e-6 {
            before = Some(kf.clone());
        } else {
            after = Some(kf.clone());
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.time_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.time_sec - b.time_sec).max(1e-9);
            let frac = ((delta_sec - b.time_sec) / span).clamp(0.0, 1.0);
            let feather = match (b.feather, a.feather) {
                (Some(fb), Some(fa)) => Some(fb + (fa - fb) * frac),
                (Some(fb), None) => Some(fb),
                (None, Some(fa)) => Some(fa),
                (None, None) => None,
            };
            Some(nle_core::MaskKeyframe {
                time_sec: 0.0,
                center_x: b.center_x + (a.center_x - b.center_x) * frac,
                center_y: b.center_y + (a.center_y - b.center_y) * frac,
                radius_x: b.radius_x + (a.radius_x - b.radius_x) * frac,
                radius_y: b.radius_y + (a.radius_y - b.radius_y) * frac,
                rotation_deg: b.rotation_deg + (a.rotation_deg - b.rotation_deg) * frac,
                feather,
                homography: None,
            })
        }
        (Some(mut b), None) => {
            b.time_sec = 0.0;
            Some(b)
        }
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.time_sec >= delta_sec - 1e-6 {
            kf.time_sec = (kf.time_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

pub(super) fn shift_clip_keyframes_left(clip: &mut Clip, delta_sec: f64, delta_src_frames: i64) {
    if delta_src_frames > 0 {
        clip.markers.retain_mut(|m| {
            if m.frame < delta_src_frames {
                false
            } else {
                m.frame -= delta_src_frames;
                true
            }
        });
    }
    if !delta_sec.is_finite() || delta_sec <= 0.0 {
        return;
    }
    shift_speed_keyframes_left(&mut clip.speed_keyframes, delta_sec);
    shift_scalar_keyframes_left(&mut clip.volume_keyframes, delta_sec);
    if let Some(first) = clip.volume_keyframes.first() {
        clip.volume_db = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.pan_keyframes, delta_sec);
    if let Some(first) = clip.pan_keyframes.first() {
        clip.pan = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.opacity_keyframes, delta_sec);
    if let Some(first) = clip.opacity_keyframes.first() {
        clip.opacity = first.value;
    }
    shift_point_keyframes_left(&mut clip.motion.position_keyframes, delta_sec);
    if let Some(first) = clip.motion.position_keyframes.first() {
        clip.motion.position_x = first.x;
        clip.motion.position_y = first.y;
    }
    shift_scalar_keyframes_left(&mut clip.motion.scale_keyframes, delta_sec);
    if let Some(first) = clip.motion.scale_keyframes.first() {
        clip.motion.scale = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.scale_y_keyframes, delta_sec);
    if let Some(first) = clip.motion.scale_y_keyframes.first() {
        clip.motion.scale_y = Some(first.value);
    }
    shift_scalar_keyframes_left(&mut clip.motion.rotation_keyframes, delta_sec);
    if let Some(first) = clip.motion.rotation_keyframes.first() {
        clip.motion.rotation = first.value;
    }
    shift_point_keyframes_left(&mut clip.motion.anchor_keyframes, delta_sec);
    if let Some(first) = clip.motion.anchor_keyframes.first() {
        clip.motion.anchor_x = first.x;
        clip.motion.anchor_y = first.y;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_left_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_left_keyframes.first() {
        clip.motion.crop_left = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_right_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_right_keyframes.first() {
        clip.motion.crop_right = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_top_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_top_keyframes.first() {
        clip.motion.crop_top = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_bottom_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_bottom_keyframes.first() {
        clip.motion.crop_bottom = first.value;
    }
    for grade in &mut clip.lumetri_effects {
        for mask in &mut grade.masks {
            shift_mask_keyframes_left(&mut mask.keyframes, delta_sec);
        }
    }
    for eff in &mut clip.effects {
        for mask in &mut eff.masks {
            shift_mask_keyframes_left(&mut mask.keyframes, delta_sec);
        }
    }
}

pub(super) fn apply_kdenlive_groups(
    raw_json: &str,
    group_track_to_loc: &HashMap<usize, (TrackKind, usize)>,
    clip_pre_trim_start: &HashMap<String, i64>,
    video_tracks: &mut [Track],
    audio_tracks: &mut [Track],
) {
    let Ok(val) = serde_json::from_str::<Value>(raw_json) else {
        return;
    };
    let Some(arr) = val.as_array() else {
        return;
    };
    for (g_idx, grp) in arr.iter().enumerate() {
        let mut leaves: Vec<(usize, i64)> = Vec::new();
        collect_group_leaves(grp, &mut leaves);
        if leaves.len() < 2 {
            continue;
        }
        let group_id = format!("kdenlive-grp-{g_idx}");
        for (trk_idx, start_f) in leaves {
            let Some(&(kind, vec_idx)) = group_track_to_loc.get(&trk_idx) else {
                continue;
            };
            let tracks = match kind {
                TrackKind::Video => &mut *video_tracks,
                TrackKind::Audio => &mut *audio_tracks,
            };
            if let Some(track) = tracks.get_mut(vec_idx) {
                let matched_idx = track
                    .clips
                    .iter()
                    .position(|c| {
                        c.start_frame == start_f
                            || clip_pre_trim_start.get(&c.id).copied() == Some(start_f)
                    })
                    .or_else(|| {
                        track.clips.iter().position(|c| {
                            c.start_frame.abs_diff(start_f) <= 1
                                || clip_pre_trim_start
                                    .get(&c.id)
                                    .is_some_and(|&orig| orig.abs_diff(start_f) <= 1)
                        })
                    });
                if let Some(idx) = matched_idx {
                    track.clips[idx].link_group_id = Some(group_id.clone());
                }
            }
        }
    }
}

pub(super) fn collect_group_leaves(val: &Value, out: &mut Vec<(usize, i64)>) {
    if let Some(children) = val.get("children").and_then(|c| c.as_array()) {
        for ch in children {
            collect_group_leaves(ch, out);
        }
    }
    if val.get("leaf").and_then(|l| l.as_str()) == Some("clip")
        && let Some(data) = val.get("data").and_then(|d| d.as_str())
    {
        // Format: "<track_idx>:<start_frame>:<sub_idx>"
        let mut parts = data.split(':');
        if let (Some(t_str), Some(f_str)) = (parts.next(), parts.next())
            && let (Ok(t_idx), Ok(start_f)) = (t_str.parse::<usize>(), f_str.parse::<i64>())
        {
            out.push((t_idx, start_f));
        }
    }
}

// ── Markers & Guide Categories ───────────────────────────────────────────────

pub(super) fn default_guide_colors() -> HashMap<i64, String> {
    let mut m = HashMap::new();
    m.insert(0, "Purple".to_string());
    m.insert(1, "Blue".to_string());
    m.insert(2, "Cyan".to_string());
    m.insert(3, "Green".to_string());
    m.insert(4, "Yellow".to_string());
    m.insert(5, "Orange".to_string());
    m.insert(6, "Orange".to_string());
    m.insert(7, "Red".to_string());
    m.insert(8, "Red".to_string());
    m
}

pub(super) fn parse_guide_categories(raw_json: &str, colors: &mut HashMap<i64, String>) {
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(raw_json) else {
        return;
    };
    for item in arr {
        if let (Some(idx), Some(hex)) = (
            item.get("index").and_then(|v| v.as_i64()),
            item.get("color").and_then(|v| v.as_str()),
        ) {
            colors.insert(idx, hex_to_marker_color_name(hex));
        }
    }
}

pub(super) fn hex_to_marker_color_name(hex: &str) -> String {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6
        && h.is_ascii()
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        )
    {
        return rgb_to_marker_color_name(r, g, b).to_string();
    }
    "Blue".to_string()
}

pub(super) fn rgb_to_marker_color_name(r: u8, g: u8, b: u8) -> &'static str {
    let (rf, gf, bf) = (r as f64, g as f64, b as f64);
    let palette: &[(&str, f64, f64, f64)] = &[
        ("Purple", 155.0, 89.0, 182.0),
        ("Blue", 61.0, 174.0, 233.0),
        ("Cyan", 26.0, 188.0, 156.0),
        ("Green", 28.0, 220.0, 154.0),
        ("Yellow", 201.0, 206.0, 59.0),
        ("Orange", 243.0, 156.0, 31.0),
        ("Red", 218.0, 68.0, 83.0),
        ("Pink", 244.0, 119.0, 180.0),
    ];
    palette
        .iter()
        .min_by(|a, b| {
            let da = (rf - a.1).powi(2) + (gf - a.2).powi(2) + (bf - a.3).powi(2);
            let db = (rf - b.1).powi(2) + (gf - b.2).powi(2) + (bf - b.3).powi(2);
            da.total_cmp(&db)
        })
        .map(|p| p.0)
        .unwrap_or("Blue")
}

pub(super) fn parse_markers_json(
    raw_json: &str,
    guide_colors: &HashMap<i64, String>,
    scope: MarkerScope,
) -> Vec<Marker> {
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(pos) = item.get("pos").and_then(|v| v.as_i64()) else {
            continue;
        };
        let duration = item
            .get("duration")
            .and_then(|v| v.as_i64())
            .unwrap_or(1)
            .max(1);
        let comment = item
            .get("comment")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cat_type = item.get("type").and_then(|v| v.as_i64()).unwrap_or(0);
        let color = guide_colors
            .get(&cat_type)
            .cloned()
            .unwrap_or_else(|| "Blue".to_string());
        let name = if comment.is_empty() {
            format!("Marker {pos}")
        } else {
            comment.clone()
        };
        out.push(Marker {
            frame: pos.max(0),
            duration_frames: duration,
            name,
            comment,
            color,
            scope,
            ..Default::default()
        });
    }
    out
}

// ── Kdenlive Title XML (`<kdenlivetitle>`) ───────────────────────────────────

pub(super) fn parse_kdenlive_title_xml(xmldata: &str) -> Option<TitleData> {
    let cleaned = nle_core::strip_safe_xml_doctype(xmldata.trim()).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "kdenlivetitle" {
        return None;
    }

    let title_w = root
        .attribute("width")
        .and_then(parse_f64_locale)
        .filter(|&v| v > 0.0)
        .unwrap_or(1920.0);
    let title_h = root
        .attribute("height")
        .and_then(parse_f64_locale)
        .filter(|&v| v > 0.0)
        .unwrap_or(1080.0);

    let mut texts: Vec<String> = Vec::new();
    let mut style = TextStyle::default();
    let mut styled_from_first = false;

    for item in root
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("item"))
    {
        if item.attribute("type") != Some("QGraphicsTextItem") {
            continue;
        }
        let Some(content) = item
            .children()
            .find(|n| n.is_element() && n.has_tag_name("content"))
        else {
            continue;
        };
        let text = content.text().unwrap_or("").to_string();
        texts.push(text);

        if !styled_from_first {
            styled_from_first = true;
            if let Some(font) = content
                .attribute("font")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let clean_font = if font == ".AppleSystemUIFont" {
                    "Helvetica Neue".to_string()
                } else {
                    font.to_string()
                };
                style.font_family = Some(clean_font);
            }
            if let Some(px) = content
                .attribute("font-pixel-size")
                .and_then(parse_f64_locale)
                .filter(|&v| v > 0.0)
            {
                // Normalize to 1080p reference height
                style.font_size = Some(px * (1080.0 / title_h));
            }
            if let Some(rgba) = content.attribute("font-color")
                && let Some(rgb) = parse_rgba_csv(rgba)
            {
                style.color_rgb = Some([rgb[0], rgb[1], rgb[2]]);
            }
            let weight = content
                .attribute("font-weight")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(400);
            let italic = content.attribute("font-italic") == Some("1");
            style.font_style = match (weight >= 600, italic) {
                (true, true) => Some("Bold Italic".to_string()),
                (true, false) => Some("Bold".to_string()),
                (false, true) => Some("Italic".to_string()),
                (false, false) => None,
            };
            if let Some(align) = content
                .attribute("alignment")
                .and_then(|s| s.parse::<u32>().ok())
            {
                // Qt::Alignment flags: AlignLeft=1, AlignRight=2, AlignHCenter=4
                style.alignment = if (align & 4) != 0 {
                    TextAlignment::Center
                } else if (align & 2) != 0 {
                    TextAlignment::Right
                } else if (align & 1) != 0 {
                    TextAlignment::Left
                } else {
                    TextAlignment::Center
                };
            }
            if let Some(shadow) = content.attribute("shadow") {
                style.shadow_enabled = shadow.starts_with("1;");
            }

            if let Some(pos) = item
                .children()
                .find(|n| n.is_element() && n.has_tag_name("position"))
                && let (Some(x), Some(y)) = (
                    pos.attribute("x").and_then(parse_f64_locale),
                    pos.attribute("y").and_then(parse_f64_locale),
                )
            {
                let bw = content
                    .attribute("box-width")
                    .and_then(parse_f64_locale)
                    .unwrap_or(0.0);
                let bh = content
                    .attribute("box-height")
                    .and_then(parse_f64_locale)
                    .unwrap_or(0.0);
                style.position_x = Some(((x + bw * 0.5) / title_w).clamp(0.0, 1.0));
                style.position_y = Some(((y + bh * 0.5) / title_h).clamp(0.0, 1.0));
            }
        }
    }

    if let Some(bg) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("background"))
        && let Some(color_str) = bg.attribute("color")
        && let Some(rgba) = parse_rgba_csv(color_str)
        && rgba[3] > 0
    {
        style.background_enabled = true;
        style.background_rgb = Some([rgba[0], rgba[1], rgba[2]]);
    }

    Some(TitleData {
        text: texts.join("\n"),
        kind: TitleKind::Basic,
        style,
    })
}

pub(super) fn parse_rgba_csv(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<u8> = s
        .split(',')
        .filter_map(|p| p.trim().parse::<u8>().ok())
        .collect();
    match parts.len() {
        3 => Some([parts[0], parts[1], parts[2], 255]),
        4 => Some([parts[0], parts[1], parts[2], parts[3]]),
        _ => None,
    }
}

