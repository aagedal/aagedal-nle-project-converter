use super::{LAYOUT_51, LAYOUT_MONO, LAYOUT_STEREO};
use crate::escape_premiere_prop_tag;
use nle_core::{
    AUDIO_SILENCE_DB, ClipSourceKind, KeyframeInterpolation, Rational, Track, TrackKind, xml_escape,
};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) fn premiere_channel_type_and_layout(channels: u32) -> (u32, &'static str) {
    match channels {
        1 => (0, LAYOUT_MONO),
        6 => (2, LAYOUT_51),
        _ => (1, LAYOUT_STEREO),
    }
}

#[inline]
pub(super) fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

// ── Internal object-graph records ──────────────────────────────────────


pub(super) fn empty_track(index: usize, kind: TrackKind, name: &str) -> Track {
    Track {
        index,
        kind,
        name: name.to_string(),
        enabled: true,
        locked: false,
        muted: false,
        solo: false,
        audio_channels: if kind == TrackKind::Audio { 2 } else { 0 },
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        clips: Vec::new(),
        transitions: Vec::new(),
        markers: Vec::new(),
    }
}

pub(super) fn seq_is_container(kind: ClipSourceKind) -> bool {
    kind.is_nested_container()
}

pub(super) fn normalize_uuid(raw: &str) -> String {
    Uuid::parse_str(raw.trim())
        .map(|u| u.to_string())
        .unwrap_or_else(|_| Uuid::new_v4().to_string())
}

pub(super) fn premiere_scalar_kf_suffix(interp: KeyframeInterpolation) -> &'static str {
    match interp {
        KeyframeInterpolation::Linear => "0,0,0,0,0,0",
        KeyframeInterpolation::Hold => "4,0,0,0,0,0",
        KeyframeInterpolation::Bezier => "5,2,0,0.33333333333333331,0,0.33333333333333331",
    }
}

pub(super) fn premiere_point_kf_suffix(interp: KeyframeInterpolation) -> &'static str {
    match interp {
        KeyframeInterpolation::Linear => "0,0,0,0,0,0,5,4,0,0,0,0",
        KeyframeInterpolation::Hold => "4,0,0,0,0,0,5,4,0,0,0,0",
        KeyframeInterpolation::Bezier => {
            "5,2,0,0.33333333333333331,0,0.33333333333333331,5,4,0,0,0,0"
        }
    }
}

pub(super) fn premiere_working_color_space_json(cs: &str) -> Option<&'static str> {
    let lower = cs.trim().to_ascii_lowercase();
    if lower.contains("acescct") {
        Some(r#"{"baseColorProfile":{"colorProfileName":"ACEScct"},"baseProfileType":1}"#)
    } else if lower.contains("hlg") {
        Some(
            r#"{"baseColorProfile":{"colorProfileName":"BT.2100 HLG RGB Full"},"baseProfileType":1}"#,
        )
    } else if lower.contains("pq") || lower.contains("2084") {
        Some(
            r#"{"baseColorProfile":{"colorProfileName":"BT.2100 PQ RGB Full"},"baseProfileType":1}"#,
        )
    } else {
        None
    }
}

/// Verified against live Adobe Premiere Pro 2026 (`TimelineFormat.prproj`):
/// - `100` = 24p, `101` = 25p/25i, `102` = 29.97 DF, `103` = 29.97 NDF,
/// - `104` = 30p/15p, `105` = 50p, `106` = 59.94 DF, `107` = 59.94 NDF,
/// - `108` = 60p, `110` = 23.976p, `998` = custom non-standard rate.
pub(super) fn video_time_display_format(fps: Rational, drop_frame: Option<bool>) -> u32 {
    let tb = fps.timebase();
    let ntsc = fps.is_ntsc();
    match (tb, ntsc) {
        (24, true) => 110,
        (24, false) => 100,
        (25, _) => 101,
        (30, true) => {
            if drop_frame == Some(false) {
                103
            } else {
                102
            }
        }
        (30, false) | (15, false) => 104,
        (50, _) => 105,
        (60, true) => {
            if drop_frame == Some(false) {
                107
            } else {
                106
            }
        }
        (60, false) => 108,
        _ => 998,
    }
}

pub(super) fn premiere_label_color_int(preset_idx: u8) -> u32 {
    match preset_idx {
        0 => 11106954,
        1 => 6769408,
        2 => 480554,
        3 => 4564681,
        4 => 14987615,
        5 => 19005,
        6 => 15451232,
        7 => 11977321,
        8 => 9532833,
        9 => 4614879,
        10 => 15111011,
        11 => 11044699,
        12 => 7522849,
        13 => 3119697,
        14 => 15250085,
        15 => 14539932,
        _ => 6769408,
    }
}

pub(super) fn marker_color_to_premiere_argb(color: &str) -> Option<u32> {
    // Premiere Pro 2026 DVAMarker colors are 0xFF_BB_GG_RR (ABGR);
    // Green is Premiere's default marker color when omitted from mCuePointList.
    let val = match color.to_ascii_lowercase().as_str() {
        "green" => return None,
        "red" => 4281740498,
        "purple" | "lavender" | "fuchsia" | "pink" | "rose" => 4289825711,
        "orange" | "sand" => 4280578025,
        "yellow" | "lemon" | "cream" => 4281049552,
        "white" => 4294967295,
        "blue" | "sky" => 4294741314,
        "cyan" | "mint" | "teal" => 4292277273,
        _ => return None,
    };
    Some(val)
}

pub(super) fn is_truthy_meta_flag(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    )
}

pub(super) fn append_premiere_item_metadata_props(
    std_meta: &BTreeMap<String, String>,
    custom_meta: &BTreeMap<String, String>,
    is_clip: bool,
    out: &mut String,
) {
    for (k, v) in std_meta {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            continue;
        }
        match k.trim().to_ascii_lowercase().as_str() {
            "good take" | "good" => {
                if is_truthy_meta_flag(trimmed) {
                    out.push_str("\t\t\t\t\t<Column.PropertyBool.Good>true</Column.PropertyBool.Good>\n");
                }
            }
            "hide" => {
                if is_truthy_meta_flag(trimmed) {
                    out.push_str("\t\t\t\t\t<Column.PropertyBool.Hide>true</Column.PropertyBool.Hide>\n");
                }
            }
            // For clips, Description/LogNote/Scene/ShotTake/TapeName live natively in <ClipLoggingInfo>.
            // For bins (which have no ClipLoggingInfo), emit Column.PropertyText.* if present.
            "description" | "log note" | "scene" | "shot" | "tape name" if is_clip => {}
            _ => {
                if let Some(col_tag) = canonical_meta_to_premiere_column_tag(k) {
                    out.push_str(&format!(
                        "\t\t\t\t\t<{col_tag}>{}</{col_tag}>\n",
                        xml_escape(trimmed)
                    ));
                }
            }
        }
    }
    for (k, v) in custom_meta {
        if v.is_empty() {
            continue;
        }
        let escaped_tag = escape_premiere_prop_tag(k);
        if is_valid_xml_tag_name(&escaped_tag) {
            out.push_str(&format!(
                "\t\t\t\t\t<{escaped_tag}>{}</{escaped_tag}>\n",
                xml_escape(v)
            ));
        }
    }
}

pub(super) fn canonical_meta_to_premiere_column_tag(key: &str) -> Option<&'static str> {
    match key.trim().to_ascii_lowercase().as_str() {
        "description" => Some("Column.PropertyText.Description"),
        "comments" | "comment" => Some("Column.PropertyText.Comment"),
        "log note" => Some("Column.PropertyText.LogNote"),
        "scene" => Some("Column.PropertyText.Scene"),
        "shot" => Some("Column.PropertyText.Shot"),
        "take" => Some("Column.PropertyText.Take"),
        "keywords" => Some("Column.PropertyText.Keywords"),
        "client" => Some("Column.PropertyText.Client"),
        "tape name" => Some("Column.PropertyText.TapeName"),
        "angle" => Some("Column.PropertyText.CameraAngle"),
        "camera #" => Some("Column.PropertyText.CameraLabel"),
        "sound roll" => Some("Column.PropertyText.SoundRoll"),
        "roll/card" => Some("Column.PropertyText.FilmCameraRoll"),
        "lut used" => Some("Column.PropertyText.Lut"),
        _ => None,
    }
}

pub(super) struct EmittedTimeRemapping {
    pub(super) tr_id: u64,
    pub(super) in_ticks: i64,
    pub(super) out_ticks: i64,
    pub(super) reversed: bool,
    pub(super) segment_count: usize,
    pub(super) has_mixed_direction: bool,
}

/// Convert canonical dB into Premiere Pro clip `AudioComponentParam` (`Level`) normalized amplitude.
///
/// Verified against live Premiere Pro 2026 (`Keyframe_Test.prproj`) and Adobe ExtendScript:
/// `0.0 dB` maps to `10^(-15/20) ≈ 0.177827941`, and `+15.0 dB` (slider max) maps to `1.0`.
pub(super) fn db_to_premiere_clip_level(db: f64) -> f64 {
    if !db.is_finite() || db <= AUDIO_SILENCE_DB + 0.5 {
        0.0
    } else {
        10.0_f64.powf((db.clamp(AUDIO_SILENCE_DB, 15.0) - 15.0) / 20.0)
    }
}

pub(super) fn is_valid_xml_tag_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Returns true for standard broadcast HD anamorphic rasters whose container headers
/// natively carry their PAR (`1440×1080` 4:3, `1280×1080` 3:2, `960×720` 4:3) so we avoid
/// adding an unnecessary Interpret Footage override on native HDV/XDCAM/DVCPRO HD clips.
pub(super) fn is_native_hd_anamorphic_par(coded_w: u32, coded_h: u32, par: f64) -> bool {
    (coded_w == 1440 && coded_h == 1080 && (par - 4.0 / 3.0).abs() < 1e-3)
        || (coded_w == 1280 && coded_h == 1080 && (par - 1.5).abs() < 1e-3)
        || (coded_w == 960 && coded_h == 720 && (par - 4.0 / 3.0).abs() < 1e-3)
}

/// Format a pixel aspect ratio as an exact Premiere Pro rational `"num,den"`.
///
/// Snaps common broadcast/anamorphic PARs (HDV/XDCAM 4:3, DVCPRO HD 3:2, NTSC/PAL DV, 2× anamorphic)
/// to their exact Premiere Pro rational forms rather than lossy `13333,10000` approximations.
pub(super) fn format_premiere_par(par: f64) -> String {
    if !par.is_finite() || par <= 0.0 {
        return "1,1".to_string();
    }
    const KNOWN_PARS: &[(i64, i64)] = &[
        (1, 1),
        (4, 3),      // 1.3333 — 1440×1080 HDV / XDCAM / AVC-Intra 16:9
        (3, 2),      // 1.5000 — 1280×1080 DVCPRO HD
        (2, 1),      // 2.0000 — 2× cinema anamorphic
        (10, 11),    // 0.9091 — NTSC DV 4:3
        (40, 33),    // 1.2121 — NTSC DV 16:9
        (768, 702),  // 1.0940 — Premiere D1/DV PAL 4:3
        (1024, 702), // 1.4587 — Premiere D1/DV PAL Widescreen 16:9
        (12, 11),    // 1.0909 — MPEG-2 PAL 4:3
        (16, 11),    // 1.4545 — MPEG-2 PAL 16:9
        (4, 5),      // 0.8000
    ];
    for &(n, d) in KNOWN_PARS {
        if ((n as f64 / d as f64) - par).abs() < 1e-3 {
            return format!("{n},{d}");
        }
    }
    let num = ((par * 10_000.0).round() as i64).max(1);
    format!("{num},10000")
}

pub(super) fn resolve_source_channel_index(
    stream_1based: u32,
    chan_1based: u32,
    stream_channels: &[u32],
) -> u32 {
    if !stream_channels.is_empty() {
        let prefix: u32 = stream_channels
            .iter()
            .take(stream_1based.saturating_sub(1) as usize)
            .copied()
            .fold(0u32, u32::saturating_add);
        prefix.saturating_add(chan_1based.saturating_sub(1))
    } else {
        stream_1based
            .saturating_sub(1)
            .saturating_add(chan_1based.saturating_sub(1))
    }
}
