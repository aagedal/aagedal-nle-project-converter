use nle_core::{Rational, timecode_to_frames};
use roxmltree::Node;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub(crate) struct MltProfile {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) frame_rate: Rational,
    pub(crate) interlaced: bool,
    pub(crate) pixel_aspect_ratio: Option<f64>,
    pub(crate) color_space: Option<String>,
    pub(crate) description: String,
}

pub(crate) fn parse_profile(root: Node<'_, '_>) -> MltProfile {
    let mut profile = MltProfile {
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        interlaced: false,
        pixel_aspect_ratio: None,
        color_space: None,
        description: String::new(),
    };

    if let Some(pnode) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("profile"))
    {
        if let Some(w) = pnode.attribute("width").and_then(|s| s.parse::<u32>().ok())
            && w > 0
        {
            profile.width = w;
        }
        if let Some(h) = pnode
            .attribute("height")
            .and_then(|s| s.parse::<u32>().ok())
            && h > 0
        {
            profile.height = h;
        }
        if let (Some(num), Some(den)) = (
            pnode
                .attribute("frame_rate_num")
                .and_then(|s| s.parse::<i64>().ok()),
            pnode
                .attribute("frame_rate_den")
                .and_then(|s| s.parse::<i64>().ok()),
        ) && num > 0
            && den > 0
        {
            profile.frame_rate = Rational::new(num, den);
        }
        if let (Some(sn), Some(sd)) = (
            pnode
                .attribute("sample_aspect_num")
                .and_then(|s| s.parse::<f64>().ok()),
            pnode
                .attribute("sample_aspect_den")
                .and_then(|s| s.parse::<f64>().ok()),
        ) && sn > 0.0
            && sd > 0.0
        {
            let par = sn / sd;
            if (par - 1.0).abs() > 1e-4 {
                profile.pixel_aspect_ratio = Some(par);
            }
        }
        if let Some(cs) = pnode.attribute("colorspace") {
            profile.color_space = map_mlt_colorspace(cs);
        }
        if let Some(prog) = pnode.attribute("progressive")
            && prog.trim() == "0"
        {
            profile.interlaced = true;
        }
        if let Some(desc) = pnode.attribute("description") {
            profile.description = desc.to_string();
        }
    }

    profile
}

pub(crate) fn map_mlt_colorspace(raw: &str) -> Option<String> {
    match raw.trim() {
        "709" => Some("Rec. 709".to_string()),
        "601" => Some("Rec. 601".to_string()),
        "2020" => Some("Rec. 2020".to_string()),
        "" => None,
        other => Some(other.to_string()),
    }
}

pub(crate) fn parse_f64_locale(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = trimmed.parse::<f64>() {
        return v.is_finite().then_some(v);
    }
    let normalized = trimmed.replace(',', ".");
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse an MLT time specification (`HH:MM:SS.mmm`, `HH:MM:SS,mmm`, `HH:MM:SS:FF`, integer frames,
/// or decimal seconds) into seconds.
pub(crate) fn parse_mlt_time_to_secs(raw: &str, fps: Rational) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let fps_f = fps.as_f64().max(1.0);

    // Pure integer -> frame count in MLT
    if let Ok(frames) = s.parse::<i64>() {
        return Some(frames as f64 / fps_f);
    }

    // 4-part SMPTE timecode (HH:MM:SS:FF or HH;MM;SS;FF)
    let colon_count = s.chars().filter(|&c| c == ':' || c == ';').count();
    if colon_count == 3 {
        let f = timecode_to_frames(s, fps)?;
        return Some(f as f64 / fps_f);
    }

    // 3-part clock time HH:MM:SS.mmm (or HH:MM:SS,mmm)
    if colon_count == 2 {
        let mut parts = s.split(':');
        let h = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
        let m = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
        let sec = parse_f64_locale(parts.next()?)?;
        let total = h * 3600.0 + m * 60.0 + sec;
        return total.is_finite().then_some(total);
    }

    // 2-part clock time MM:SS.mmm
    if colon_count == 1 {
        let mut parts = s.split(':');
        let m = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
        let sec = parse_f64_locale(parts.next()?)?;
        let total = m * 60.0 + sec;
        return total.is_finite().then_some(total);
    }

    // Plain float -> seconds
    parse_f64_locale(s)
}

/// Largest magnitude (in frames) accepted from an MLT time value: about 1,400 years at 25 fps.
/// Clamping here keeps the small sums/differences readers do on in/out/length values from
/// overflowing `i64` on hostile input (e.g. `in="9223372036854775807"`).
pub(crate) const MAX_MLT_FRAMES: i64 = 1 << 40;

/// Parse an MLT time specification into an integer frame index at `fps`, clamped to
/// `±MAX_MLT_FRAMES`.
pub(crate) fn parse_mlt_time_to_frames(raw: &str, fps: Rational) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let frames = if let Ok(frames) = s.parse::<i64>() {
        frames
    } else if s.chars().filter(|&c| c == ':' || c == ';').count() == 3 {
        timecode_to_frames(s, fps)?
    } else {
        let secs = parse_mlt_time_to_secs(s, fps)?;
        (secs * fps.as_f64()).round() as i64
    };
    Some(frames.clamp(-MAX_MLT_FRAMES, MAX_MLT_FRAMES))
}


pub(crate) fn collect_props(node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for child in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("property"))
    {
        if let Some(name) = child.attribute("name") {
            map.insert(name.to_string(), child.text().unwrap_or("").to_string());
        }
    }
    map
}

pub(crate) fn get_prop(node: Node<'_, '_>, prop_name: &str) -> Option<String> {
    node.children()
        .find(|n| {
            n.is_element()
                && n.has_tag_name("property")
                && n.attribute("name") == Some(prop_name)
        })
        .map(|n| n.text().unwrap_or("").to_string())
}

pub(crate) fn has_prop_prefix(node: Node<'_, '_>, prefix: &str) -> bool {
    node.children().any(|n| {
        n.is_element()
            && n.has_tag_name("property")
            && n.attribute("name").is_some_and(|a| a.starts_with(prefix))
    })
}
