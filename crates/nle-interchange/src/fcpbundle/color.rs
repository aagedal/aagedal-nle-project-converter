use super::bplist::PlistValue;
use nle_core::Rational;

pub(super) fn parse_video_props(val: &PlistValue) -> Option<(u32, u32, Rational, Option<String>)> {
    let pb = val.get("PB").and_then(PlistValue::as_str)?;
    // Format: "{{0, 0}, {1920, 1080}}"
    let (width, height) = parse_nsrect_size(pb)?;

    let format_name = val.get("FFVideoFormat.name").and_then(PlistValue::as_str);
    let is_interlaced_format = format_name
        .and_then(|n| n.strip_prefix("FFVideoFormat"))
        .map(|b| {
            let core = b.split('_').next().unwrap_or(b);
            core.contains('i') && !core.contains('p')
        })
        .unwrap_or(false);

    let mut fps = val
        .get("FRD")
        .and_then(|frd| {
            let v = frd.get("value").and_then(PlistValue::as_i64)?;
            let ts = frd.get("timescale").and_then(PlistValue::as_i64)?;
            if v > 0 && ts > 0 {
                Some(Rational::new(ts, v))
            } else {
                None
            }
        })
        .unwrap_or(Rational::FPS_25);

    // Interlaced FCP video formats (e.g. FFVideoFormat1440x1080i50) report field duration
    // (1/50s = 50 fields/sec) in FRD; convert field rate to true frame rate (25 fps).
    if is_interlaced_format && fps.as_f64() > 45.0 {
        if let Some(den2) = fps.den.checked_mul(2) {
            fps = Rational::new(fps.num, den2);
        } else {
            fps = Rational::new((fps.num / 2).max(1), fps.den);
        }
    }

    let color_space = format_name
        .and_then(color_space_from_format_name)
        .or_else(|| {
            val.get("CSE")
                .and_then(PlistValue::as_i64)
                .and_then(color_space_from_cse)
        });

    Some((width, height, fps, color_space))
}

pub(super) fn parse_nsrect_size(s: &str) -> Option<(u32, u32)> {
    // "{{0, 0}, {1920, 1080}}" -> extract last "{w, h}"
    let last_open = s.rfind('{')?;
    let rest = &s[last_open + 1..];
    let close = rest.find('}')?;
    let (w_s, h_s) = rest[..close].split_once(',')?;
    let w = w_s.trim().parse::<f64>().ok()?.round() as u32;
    let h = h_s.trim().parse::<f64>().ok()?.round() as u32;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

pub(super) fn parse_video_format_name(name: &str) -> Option<(u32, u32, Rational, Option<String>)> {
    if !name.starts_with("FFVideoFormat") {
        return None;
    }
    let body = name.strip_prefix("FFVideoFormat")?;
    let core = body.split('_').next().unwrap_or(body);
    let (res_part, fps_part, is_interlaced) = if let Some((r, f)) = core.split_once('p') {
        (r, f, false)
    } else if let Some((r, f)) = core.split_once('i') {
        (r, f, true)
    } else {
        return None;
    };

    let (w, h) = if let Some((ws, hs)) = res_part.split_once('x') {
        (ws.parse::<u32>().ok()?, hs.parse::<u32>().ok()?)
    } else {
        let h = res_part.parse::<u32>().ok()?;
        let w = match h {
            1080 => 1920,
            720 => 1280,
            2160 => 3840,
            _ => ((h as u64).saturating_mul(16) / 9).min(u32::MAX as u64) as u32,
        };
        (w, h)
    };

    let fps = match (fps_part, is_interlaced) {
        ("2398", _) => Rational::FPS_23_976,
        ("24", _) => Rational::FPS_24,
        ("25", _) => Rational::FPS_25,
        ("2997", _) => Rational::FPS_29_97,
        ("30", _) => Rational::FPS_30,
        // Interlaced formats in FCP encode field rate (i50 = 25fps, i5994 = 29.97fps, i60 = 30fps)
        ("50", true) => Rational::FPS_25,
        ("5994", true) => Rational::FPS_29_97,
        ("60", true) => Rational::FPS_30,
        ("50", false) => Rational::FPS_50,
        ("5994", false) => Rational::FPS_59_94,
        ("60", false) => Rational::FPS_60,
        (other, interlaced) => other
            .parse::<f64>()
            .ok()
            .map(|v| Rational::from_fps_approx(if interlaced && v > 45.0 { v / 2.0 } else { v }))
            .unwrap_or(Rational::FPS_25),
    };

    Some((w, h, fps, color_space_from_format_name(name)))
}

pub(super) fn color_space_from_format_name(name: &str) -> Option<String> {
    if name.contains("Rec2020_PQ") {
        Some("9-16-9 (Rec. 2020 PQ)".to_string())
    } else if name.contains("Rec2020_HLG") {
        Some("9-18-9 (Rec. 2020 HLG)".to_string())
    } else if name.contains("Rec2020") {
        Some("9-1-9 (Rec. 2020)".to_string())
    } else {
        None
    }
}

pub(super) fn color_space_from_cse(cse: i64) -> Option<String> {
    // 24-bit packed: (primaries << 16) | (transfer << 8) | matrix
    // 593929 = 0x091009 = 9-16-9 (Rec. 2020 PQ)
    // 594441 = 0x091209 = 9-18-9 (Rec. 2020 HLG)
    // 65793  = 0x010101 = 1-1-1  (Rec. 709)
    match cse {
        0x09_10_09 => Some("9-16-9 (Rec. 2020 PQ)".to_string()),
        0x09_12_09 => Some("9-18-9 (Rec. 2020 HLG)".to_string()),
        0x01_01_01 => Some("1-1-1 (Rec. 709)".to_string()),
        _ => None,
    }
}

// ── Bundle Caption & Title Decoders ─────────────────────────────────────

pub(super) fn parse_nscolor_rgb(val: &PlistValue) -> Option<[u8; 3]> {
    let raw = val
        .get("NSRGB")
        .or_else(|| val.get("NSComponents"))
        .and_then(|v| {
            v.as_bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .or_else(|| v.as_str().map(ToString::to_string))
        })?;
    let cleaned = raw.trim_end_matches('\0').trim();
    let mut parts = cleaned
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok());
    let r = parts.next()?;
    let g = parts.next()?;
    let b = parts.next()?;
    let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([to_u8(r), to_u8(g), to_u8(b)])
}

