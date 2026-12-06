//! Final Cut Pro 11 (`FCPXML 1.8–1.15`) color effect codecs.
//!
//! Supports bidirectional conversion between canonical `nle_core::LumetriData`
//! (primary adjustments, color wheels, RGB `ColorCurves`, `HueSatCurves`, and attached masks)
//! and native Final Cut Pro FxPlug color filters:
//! - **Color Adjustments** (`FxPlug:7E2022A5-202B-4EEB-A311-AC2B585D01B0`) — scalar controls +
//!   native inside/outside dual `<filter-video>` pair inside `<filter-video-mask>`.
//! - **Match Color** (`FxPlug:2F393F63-6992-47F3-B15C-197BF3B0EFB0`) — read support (same scalar keys).
//! - **Color Correction / Color Board** (`FFColorCorrectionHDREffect`) — read support.
//! - **Color Wheels** (`FxPlug:52A68C6D-B49C-41AA-B3EA-03945D0C8EB4`) — read support (`PAEColorWheelChannelData`).
//! - **Color Curves** (`FxPlug:920273EF-948C-4556-8EB8-8EFEF7A34111`) — full read & write (`PAEColorCurveChannelData` OZML + `bplist00`).
//! - **Hue/Saturation Curves** (`FxPlug:23723AD7-62C4-4ED0-A8C6-FA5A2D7162E4`) — full read & write (`PAEHueCurveChannelData` / `PAEOffsetColorCurveChannelData` OZML + `bplist00`).

use std::collections::BTreeMap;

use base64::Engine as _;
use nle_core::{ColorCurvePoint, ColorCurves, ColorWheel, HueSatCurves, LumetriData, MaskLayer};
use roxmltree::Node;

use crate::fcpbundle::bplist::{PlistValue, parse_bplist_nskeyed};

pub const FCP_COLOR_ADJUSTMENTS_UID: &str = "FxPlug:7E2022A5-202B-4EEB-A311-AC2B585D01B0";
pub const FCP_MATCH_COLOR_UID: &str = "FxPlug:2F393F63-6992-47F3-B15C-197BF3B0EFB0";
pub const FCP_COLOR_CORRECTION_UID: &str = "FFColorCorrectionHDREffect";
pub const FCP_COLOR_WHEELS_UID: &str = "FxPlug:52A68C6D-B49C-41AA-B3EA-03945D0C8EB4";
pub const FCP_COLOR_CURVES_UID: &str = "FxPlug:920273EF-948C-4556-8EB8-8EFEF7A34111";
pub const FCP_HUE_SAT_CURVES_UID: &str = "FxPlug:23723AD7-62C4-4ED0-A8C6-FA5A2D7162E4";

/// `NSKeyedArchiver` `effectConfig` dict `{ "pluginVersion": 3 }` for `Color Adjustments`.
const COLOR_ADJUSTMENTS_EFFECT_CONFIG_B64: &str = "YnBsaXN0MDDUAQIDBAUGBwpYJHZlcnNpb25ZJGFyY2hpdmVyVCR0b3BYJG9iamVjdHMSAAGGoF8QD05TS2V5ZWRBcmNoaXZlctEICVRyb290gAGlCwwVFhdVJG51bGzTDQ4PEBIUV05TLmtleXNaTlMub2JqZWN0c1YkY2xhc3OhEYACoROAA4AEXXBsdWdpblZlcnNpb24QA9IYGRobWiRjbGFzc25hbWVYJGNsYXNzZXNfEBNOU011dGFibGVEaWN0aW9uYXJ5oxocHVxOU0RpY3Rpb25hcnlYTlNPYmplY3QIERokKTI3SUxRU1lfZm55gIKEhoiKmJqfqrPJzdoAAAAAAAABAQAAAAAAAAAeAAAAAAAAAAAAAAAAAAAA4w==";

/// `NSKeyedArchiver` `effectConfig` dict `{ "pluginVersion": 8 }` for `Color Curves` and `Hue/Saturation Curves`.
const COLOR_CURVES_EFFECT_CONFIG_B64: &str = "YnBsaXN0MDDUAQIDBAUGBwpYJHZlcnNpb25ZJGFyY2hpdmVyVCR0b3BYJG9iamVjdHMSAAGGoF8QD05TS2V5ZWRBcmNoaXZlctEICVRyb290gAGlCwwVFhdVJG51bGzTDQ4PEBIUV05TLmtleXNaTlMub2JqZWN0c1YkY2xhc3OhEYACoROAA4AEXXBsdWdpblZlcnNpb24QCNIYGRobWiRjbGFzc25hbWVYJGNsYXNzZXNfEBNOU011dGFibGVEaWN0aW9uYXJ5oxocHVxOU0RpY3Rpb25hcnlYTlNPYmplY3QIERokKTI3SUxRU1lfZm55gIKEhoiKmJqfqrPJzdoAAAAAAAABAQAAAAAAAAAeAAAAAAAAAAAAAAAAAAAA4w==";

/// Neutral `key="20"` OZML payload for `Color Adjustments` (`inside` flags=`4295032848`).
const COLOR_ADJ_KEY20_INSIDE_B64: &str = "PD94bWwgdmVyc2lvbj0iMS4wIiBlbmNvZGluZz0iVVRGLTgiPz4KPCFET0NUWVBFIG96eG1sc2NlbmU+Cjxvem1sIHZlcnNpb249IjUuMTUiPgoKPGZhY3RvcnkgaWQ9IjEiIHV1aWQ9IjE0NTA0OTJkODU0NTQ5Mzk4YzA3M2MxOGM2NDRhYWUxIj4KCTxkZXNjcmlwdGlvbj5DaGFubmVsPC9kZXNjcmlwdGlvbj4KCTxtYW51ZmFjdHVyZXI+QXBwbGU8L21hbnVmYWN0dXJlcj4KCTx2ZXJzaW9uPjE8L3ZlcnNpb24+CjwvZmFjdG9yeT4KCgo8cGFyYW1ldGVyIG5hbWU9IiIgaWQ9IjIwIiBmbGFncz0iNDI5NTAzMjg0OCI+Cgk8ZmxhZ3M+NDI5NTAzMjg0ODwvZmxhZ3M+Cgk8bnVtYmVyT2ZLZXlwb2ludHM+MDwvbnVtYmVyT2ZLZXlwb2ludHM+Cgk8ZGVmYXVsdFZhbD4qKioqKioqKio2SWVNYi1nT0xCb0ExMUkqRTYxLSpJNC1rZE03NU5aUWJCZFBxdE43NDNtTXFWZFJhSm1KMEZvUHItTTc0eFdPYUpYUjVBRyoqNDRjM3dFMW90SEdxSnROS0YtUWFCY09MTlpRaDI2MEo2WUE2KipjRWhKNzR0cFA0azYyRmNZOEg2ckdJbERJSkEqKioqKioqKi0qRSoqKioqKioqKkEqKioqKioqKioqKioqKioqKioqKktFKio8L2RlZmF1bHRWYWw+Cgk8ZGF0YVZhbHVlPioqKioqKioqKjZJZU1iLWdPTEJvQTExSSpFNjEtKkk0LWtkTTc1TlpRYkJkUHF0Tjc0M21NcVZkUmFKbUowRm9Qci1NNzR4V09hSlhSNUFHKio0NGMzd0Uxb3RIR3FKdE5LRi1RYUJjT0xOWlFoMjYwSjZZQTYqKmNFaEo3NHRwUDRrNjJGY1k4SDZyR0lsRElKQSoqKioqKioqLSpFKioqKioqKioqQSoqKioqKioqKioqKioqKioqKioqS0UqKjwvZGF0YVZhbHVlPgo8L3BhcmFtZXRlcj4KCjwvb3ptbD4K";

/// Neutral `key="23"` (`Neutralization Data`) OZML payload for `Color Adjustments`.
const COLOR_ADJ_KEY23_NEUTRAL_B64: &str = "PD94bWwgdmVyc2lvbj0iMS4wIiBlbmNvZGluZz0iVVRGLTgiPz4KPCFET0NUWVBFIG96eG1sc2NlbmU+Cjxvem1sIHZlcnNpb249IjUuMTUiPgoKPGZhY3RvcnkgaWQ9IjEiIHV1aWQ9IjRkMGU0OGQ4NGZjYTQyNGQ4MmFhOThhMDI3YzZlYzVjIj4KCTxkZXNjcmlwdGlvbj5DaGFubmVsPC9kZXNjcmlwdGlvbj4KCTxtYW51ZmFjdHVyZXI+QXBwbGU8L21hbnVmYWN0dXJlcj4KCTx2ZXJzaW9uPjE8L3ZlcnNpb24+CjwvZmFjdG9yeT4KCgo8cGFyYW1ldGVyIG5hbWU9Ik5ldXRyYWxpemF0aW9uIERhdGEiIGlkPSIyMyIgZmxhZ3M9IjQyOTkyMjcxODQiPgoJPGZsYWdzPjQyOTkyMjcxODQ8L2ZsYWdzPgoJPG51bWJlck9mS2V5cG9pbnRzPjA8L251bWJlck9mS2V5cG9pbnRzPgoJPGRlZmF1bHRWYWw+KioqKioqKioqU1llTWItZ09MQm9BMTFJKkU2MS0qSTQta2RNNzVOWlFiQmRQcXRONzQzbU1xVmRSYUptSjBGb1ByLU03NHhXT2FKWFI1QUcqKjQ0YzN3RTFvdEhHcUp0TktGLVFhQmNPTE5aUWgyNjBKNllBNiotY2tnQTVaSVlQYkpnUEJ3RTFrb0MxbCpGMlZBSTNGTUw0LVlPNGxrUTUta1E1LWtSNS1rUTUta1E1M1ZYUHF0b1FhM25SM3dFMXJCcFE0Sm1HNFpiTzRsZE5xVm9RcHBuTzQzWVByUm5KcTNtUExGY0thN2dNS0JmSTR4ZFBiRktScTNtUExGY0o1RmRQYkZRUEtaWVI0eGlOTEJJT0t0b0pXRlhQNDNuUXBobk80M1lQclJuSjRaaVIzZGNPS1JjUDRaYk81Rm5LYkJWUjVKbU1MRmRQcXRPTWI3ZE5xVm9QYUpuUXBWWlM1LWpRckptTkp0aE9LRm9QcXRaUXBSVlFhcG9PM1JuTzQzWVByUm42WWdNWmMwKipoNlQ2MDJXS1dGWFA0M25RcXRWUEtKTTc0QmdNTEJuTkxCVDItVkVFSUo2RjM3MVBxbGpRWUJqUWI3Wk1yRktNS2xwTkxDVzZtRlQyLVZFRUlKNkYzNzFQcWxqUVlCalFiN1pNckZLTUtscE5MQk1IWkJETWFkWk1yRSowKipGKi1jKjcqKmQqMTYqQmstNyoyaypIay1GKjNJKktrLXcqNkkqWmswWio5KipoazB3KkFZKm8qMVEqQ1Eqd1UxeCpFTS0zRTJSKkc2LTcqMmQqSEUtREUzTSpKZy1SVSoqKioqKioqNi0qKioqKioqKiowSSoqKioqKioqKioqKioqKioqKiozejwvZGVmYXVsdFZhbD4KCTxkYXRhVmFsdWU+KioqKioqKioqU1llTWItZ09MQm9BMTFJKkU2MS0qSTQta2RNNzVOWlFiQmRQcXRONzQzbU1xVmRSYUptSjBGb1ByLU03NHhXT2FKWFI1QUcqKjQ0YzN3RTFvdEhHcUp0TktGLVFhQmNPTE5aUWgyNjBKNllBNiotY2tnQTVaSVlQYkpnUEJ3RTFrb0MxbCpGMlZBSTNGTUw0LVlPNGxrUTUta1E1LWtSNS1rUTUta1E1M1ZYUHF0b1FhM25SM3dFMXJCcFE0Sm1HNFpiTzRsZE5xVm9RcHBuTzQzWVByUm5KcTNtUExGY0thN2dNS0JmSTR4ZFBiRktScTNtUExGY0o1RmRQYkZRUEtaWVI0eGlOTEJJT0t0b0pXRlhQNDNuUXBobk80M1lQclJuSjRaaVIzZGNPS1JjUDRaYk81Rm5LYkJWUjVKbU1MRmRQcXRPTWI3ZE5xVm9QYUpuUXBWWlM1LWpRckptTkp0aE9LRm9QcXRaUXBSVlFhcG9PM1JuTzQzWVByUm42WWdNWmMwKipoNlQ2MDJXS1dGWFA0M25RcXRWUEtKTTc0QmdNTEJuTkxCVDItVkVFSUo2RjM3MVBxbGpRWUJqUWI3Wk1yRktNS2xwTkxDVzZtRlQyLVZFRUlKNkYzNzFQcWxqUVlCalFiN1pNckZLTUtscE5MQk1IWkJETWFkWk1yRSowKipGKi1jKjcqKmQqMTYqQmstNyoyaypIay1GKjNJKktrLXcqNkkqWmswWio5KipoazB3KkFZKm8qMVEqQ1Eqd1UxeCpFTS0zRTJSKkc2LTcqMmQqSEUtREUzTSpKZy1SVSoqKioqKioqNi0qKioqKioqKiowSSoqKioqKioqKioqKioqKioqKiozejwvZGF0YVZhbHVlPgo8L3BhcmFtZXRlcj4KCjwvb3ptbD4K";

/// Neutral `OSC` (`key="9321"`) OZML payload for `Color Curves` and `Hue/Saturation Curves`.
const COLOR_CURVES_OSC_NEUTRAL_B64: &str = "PD94bWwgdmVyc2lvbj0iMS4wIiBlbmNvZGluZz0iVVRGLTgiPz4KPCFET0NUWVBFIG96eG1sc2NlbmU+Cjxvem1sIHZlcnNpb249IjUuMTUiPgoKPGZhY3RvcnkgaWQ9IjEiIHV1aWQ9IjRkMGU0OGQ4NGZjYTQyNGQ4MmFhOThhMDI3YzZlYzVjIj4KCTxkZXNjcmlwdGlvbj5DaGFubmVsPC9kZXNjcmlwdGlvbj4KCTxtYW51ZmFjdHVyZXI+QXBwbGU8L21hbnVmYWN0dXJlcj4KCTx2ZXJzaW9uPjE8L3ZlcnNpb24+CjwvZmFjdG9yeT4KCgo8cGFyYW1ldGVyIG5hbWU9Ik9TQyIgaWQ9IjkzMjEiIGZsYWdzPSI0Mjk5MjI3MTg0Ij4KCTxmbGFncz40Mjk5MjI3MTg0PC9mbGFncz4KCTxudW1iZXJPZktleXBvaW50cz4wPC9udW1iZXJPZktleXBvaW50cz4KCTxkZWZhdWx0VmFsPioqKioqKioqKkUqZU1iLWdPTEJvQTExSSpFNjEtKkk0LWtkTTc1TlpRYkJkUHF0Tjc0M21NcVZkUmFKbUowRm9Qci1NNzR4V09hSlhSNUFHKio0NGMzd0Uxb3RIR3FKdE5LRi1RYUJjT0xOWlFoMjYwSjZZQTYqLWNrZ0ExcElZUGJKZ1BCMkIxWk1ZTXFsVlFyQyoqaDZFMkY2SEtXRlhQNDNuUXF0VlBLSk03NEJnTUxCbk5MQlQyLWxFRUlKMVBxbGpRWkJaUDRKWFI0WmpQWUJjTUt0aU5LbDJNTEZWY1ZFSkxsKlFJMjMzRXF4Z1ByN0hOS2xaTXJGZFBxdDFPNDNpUGFKZ0Y0M29NSlZDSW94V09hSlhSKlVGNFdFZEFYUjdIMnhGSkpoU05LUmdSczBUY2cyKioqKioqKiotKkUqKioqKioqKipLKioqKioqKioqKioqKioqKioqKiptVSoqPC9kZWZhdWx0VmFsPgoJPGRhdGFWYWx1ZT4qKioqKioqKipFKmVNYi1nT0xCb0ExMUkqRTYxLSpJNC1rZE03NU5aUWJCZFBxdE43NDNtTXFWZFJhSm1KMEZvUHItTTc0eFdPYUpYUjVBRyoqNDRjM3dFMW90SEdxSnROS0YtUWFCY09MTlpRaDI2MEo2WUE2Ki1ja2dBMXBJWVBiSmdQQjJCMVpNWU1xbFZRckMqKmg2RTJGNkhLV0ZYUDQzblFxdFZQS0pNNzRCZ01MQm5OTEJUMi1sRUVJSjFQcWxqUVpCWlA0SlhSNFpqUFlCY01LdGlOS2wyTUxGVmNWRUpMbCpRSTIzM0VxeGdQcjdITktsWk1yRmRQcXQxTzQzaVBhSmdGNDNvTUpWQ0lveFdPYUpYUipVRjRXRWRBWFI3SDJ4RkpKaFNOS1JnUnMwVGNnMioqKioqKioqLSpFKioqKioqKioqSyoqKioqKioqKioqKioqKioqKioqbVUqKjwvZGF0YVZhbHVlPgo8L3BhcmFtZXRlcj4KCjwvb3ptbD4K";

/// Apple OZML custom base64 alphabet (`64` chars, `*` = 0).
const APPLE_OZML_B64_ALPHABET: &[u8; 64] =
    b"*-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

pub fn is_fcp_color_effect_uid(uid: &str) -> bool {
    matches!(
        uid,
        FCP_COLOR_ADJUSTMENTS_UID
            | FCP_MATCH_COLOR_UID
            | FCP_COLOR_CORRECTION_UID
            | FCP_COLOR_WHEELS_UID
            | FCP_COLOR_CURVES_UID
            | FCP_HUE_SAT_CURVES_UID
    )
}

pub fn lumetri_has_basic_adjustments(lum: &LumetriData) -> bool {
    lum.exposure.is_some_and(|v| v.abs() > 1e-4)
        || lum.contrast.is_some_and(|v| v.abs() > 1e-4)
        || lum.highlights.is_some_and(|v| v.abs() > 1e-4)
        || lum.shadows.is_some_and(|v| v.abs() > 1e-4)
        || lum.whites.is_some_and(|v| v.abs() > 1e-4)
        || lum.blacks.is_some_and(|v| v.abs() > 1e-4)
        || lum.saturation.is_some_and(|v| (v - 100.0).abs() > 1e-4)
        || lum.temperature.is_some_and(|v| v.abs() > 1e-4)
        || lum.tint.is_some_and(|v| v.abs() > 1e-4)
        || lum.vibrance.is_some_and(|v| v.abs() > 1e-4)
        || lum.shadows_wheel.as_ref().is_some_and(|w| !w.is_neutral())
        || lum.midtones_wheel.as_ref().is_some_and(|w| !w.is_neutral())
        || lum.highlights_wheel.as_ref().is_some_and(|w| !w.is_neutral())
        || lum
            .offset_rgb
            .is_some_and(|rgb| rgb.iter().any(|v| v.abs() > 1e-4))
}

pub fn lumetri_has_rgb_curves(lum: &LumetriData) -> bool {
    lum.curves
        .as_ref()
        .is_some_and(|c| !c.is_empty() && has_non_identity_rgb_curves(c))
}

pub fn lumetri_has_hue_sat_curves(lum: &LumetriData) -> bool {
    lum.hue_sat_curves.as_ref().is_some_and(|c| !c.is_empty())
}

fn has_non_identity_rgb_curves(c: &ColorCurves) -> bool {
    !is_identity_rgb_curve(&c.luma)
        || !is_identity_rgb_curve(&c.red)
        || !is_identity_rgb_curve(&c.green)
        || !is_identity_rgb_curve(&c.blue)
}

fn is_identity_rgb_curve(pts: &[ColorCurvePoint]) -> bool {
    if pts.is_empty() {
        return true;
    }
    pts.iter().all(|p| (p.x - p.y).abs() < 1e-4)
}

fn is_identity_hue_sat_curve(pts: &[ColorCurvePoint]) -> bool {
    if pts.is_empty() {
        return true;
    }
    pts.iter().all(|p| p.y.abs() < 1e-4)
}

// ── Apple OZML Custom Base64 + Minimal NSKeyedArchiver bplist00 Codec ─────

fn decode_apple_ozml_b64(input: &str) -> Option<Vec<u8>> {
    let mut lut = [255u8; 128];
    for (i, &ch) in APPLE_OZML_B64_ALPHABET.iter().enumerate() {
        lut[ch as usize] = i as u8;
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity((clean.len() / 4 + 1) * 3);
    for chunk in clean.chunks(4) {
        let mut vals = [0u32; 4];
        for (i, &b) in chunk.iter().enumerate() {
            if b >= 128 || lut[b as usize] == 255 {
                return None;
            }
            vals[i] = lut[b as usize] as u32;
        }
        let packed = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push(((packed >> 16) & 0xff) as u8);
        out.push(((packed >> 8) & 0xff) as u8);
        out.push((packed & 0xff) as u8);
    }
    Some(out)
}

fn encode_apple_ozml_b64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let packed = (b0 << 16) | (b1 << 8) | b2;
        out.push(APPLE_OZML_B64_ALPHABET[((packed >> 18) & 0x3f) as usize] as char);
        out.push(APPLE_OZML_B64_ALPHABET[((packed >> 12) & 0x3f) as usize] as char);
        out.push(APPLE_OZML_B64_ALPHABET[((packed >> 6) & 0x3f) as usize] as char);
        out.push(APPLE_OZML_B64_ALPHABET[(packed & 0x3f) as usize] as char);
    }
    out
}

/// Decode an Apple OZML custom-base64 `<dataValue>` payload (`[u64be len]['*'][bplist00]`)
/// into its resolved `NSKeyedArchiver` `PlistValue`.
fn decode_ozml_data_value_plist(apple_b64: &str) -> Option<PlistValue> {
    let raw = decode_apple_ozml_b64(apple_b64.trim())?;
    if raw.len() < 17 {
        return None;
    }
    let plen = usize::try_from(u64::from_be_bytes(raw[0..8].try_into().ok()?)).ok()?;
    let end = 9usize.checked_add(plen)?;
    let bp = raw.get(9..end)?;
    parse_bplist_nskeyed(bp)
}

/// Decode either a base64-encoded OZML `<param value="...">` (from `.fcpxml`) or a raw
/// Apple OZML `<dataValue>` payload (from `.fcpbundle`) into its resolved `NSKeyedArchiver` `PlistValue`.
pub fn decode_ozml_channel_plist(b64_ozml: &str) -> Option<PlistValue> {
    let trimmed = b64_ozml.trim();
    if let Ok(ozml_bytes) = base64::engine::general_purpose::STANDARD.decode(trimmed)
        && let Ok(ozml_str) = std::str::from_utf8(&ozml_bytes)
        && let Some(s_pos) = ozml_str.find("<dataValue>")
    {
        let s = s_pos + "<dataValue>".len();
        if let Some(e_rel) = ozml_str[s..].find("</dataValue>") {
            return decode_ozml_data_value_plist(&ozml_str[s..s + e_rel]);
        }
    }
    decode_ozml_data_value_plist(trimmed)
}

fn wrap_bplist_in_ozml_b64(
    param_name: &str,
    param_id: u32,
    default_bplist: &[u8],
    data_bplist: &[u8],
) -> String {
    let encode_blob = |bp: &[u8]| -> String {
        let mut buf = Vec::with_capacity(9 + bp.len());
        buf.extend_from_slice(&(bp.len() as u64).to_be_bytes());
        buf.push(b'*');
        buf.extend_from_slice(bp);
        encode_apple_ozml_b64(&buf)
    };
    let def_s = encode_blob(default_bplist);
    let dat_s = encode_blob(data_bplist);
    let ozml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE ozxmlscene>\n\
         <ozml version=\"5.15\">\n\n\
         <factory id=\"1\" uuid=\"4d0e48d84fca424d82aa98a027c6ec5c\">\n\
         \t<description>Channel</description>\n\
         \t<manufacturer>Apple</manufacturer>\n\
         \t<version>1</version>\n\
         </factory>\n\n\n\
         <parameter name=\"{param_name}\" id=\"{param_id}\" flags=\"4299161616\">\n\
         \t<flags>4299161616</flags>\n\
         \t<numberOfKeypoints>0</numberOfKeypoints>\n\
         \t<defaultVal>{def_s}</defaultVal>\n\
         \t<dataValue>{dat_s}</dataValue>\n\
         </parameter>\n\n\
         </ozml>\n"
    );
    base64::engine::general_purpose::STANDARD.encode(ozml.as_bytes())
}

// ── Minimal Pure-Rust bplist00 Encoder for NSKeyedArchiver ────────────────

#[derive(Clone)]
enum BpObj {
    Int(i64),
    Float64(f64),
    Ascii(String),
    Uid(usize),
    Array(Vec<usize>),
    Dict(Vec<(usize, usize)>),
}

struct BplistBuilder {
    objs: Vec<BpObj>,
}

impl BplistBuilder {
    fn new() -> Self {
        Self { objs: Vec::new() }
    }

    fn push(&mut self, obj: BpObj) -> usize {
        let idx = self.objs.len();
        self.objs.push(obj);
        idx
    }

    fn str_obj(&mut self, s: &str) -> usize {
        if let Some(pos) = self
            .objs
            .iter()
            .position(|o| matches!(o, BpObj::Ascii(existing) if existing == s))
        {
            return pos;
        }
        self.push(BpObj::Ascii(s.to_string()))
    }

    fn build(self, root_idx: usize) -> Vec<u8> {
        let obj_count = self.objs.len();
        let ref_size: usize = if obj_count <= 255 { 1 } else { 2 };
        let write_ref = |buf: &mut Vec<u8>, idx: usize| {
            if ref_size == 1 {
                buf.push(idx as u8);
            } else {
                buf.extend_from_slice(&(idx as u16).to_be_bytes());
            }
        };
        let write_count_header = |buf: &mut Vec<u8>, tag_hi: u8, count: usize| {
            if count < 15 {
                buf.push(tag_hi | (count as u8));
            } else if count <= 255 {
                buf.push(tag_hi | 0x0f);
                buf.push(0x10);
                buf.push(count as u8);
            } else {
                buf.push(tag_hi | 0x0f);
                buf.push(0x11);
                buf.extend_from_slice(&(count as u16).to_be_bytes());
            }
        };

        let mut out = Vec::with_capacity(512);
        out.extend_from_slice(b"bplist00");
        let mut offsets = Vec::with_capacity(obj_count);

        for obj in &self.objs {
            offsets.push(out.len());
            match obj {
                BpObj::Int(v) => {
                    if *v >= 0 && *v <= 0xff {
                        out.push(0x10);
                        out.push(*v as u8);
                    } else if *v >= 0 && *v <= 0xffff {
                        out.push(0x11);
                        out.extend_from_slice(&(*v as u16).to_be_bytes());
                    } else if *v >= 0 && *v <= 0xffff_ffff {
                        out.push(0x12);
                        out.extend_from_slice(&(*v as u32).to_be_bytes());
                    } else {
                        out.push(0x13);
                        out.extend_from_slice(&v.to_be_bytes());
                    }
                }
                BpObj::Float64(f) => {
                    out.push(0x23);
                    out.extend_from_slice(&f.to_be_bytes());
                }
                BpObj::Ascii(s) => {
                    write_count_header(&mut out, 0x50, s.len());
                    out.extend_from_slice(s.as_bytes());
                }
                BpObj::Uid(u) => {
                    if *u <= 0xff {
                        out.push(0x80);
                        out.push(*u as u8);
                    } else {
                        out.push(0x81);
                        out.extend_from_slice(&(*u as u16).to_be_bytes());
                    }
                }
                BpObj::Array(items) => {
                    write_count_header(&mut out, 0xa0, items.len());
                    for &it in items {
                        write_ref(&mut out, it);
                    }
                }
                BpObj::Dict(pairs) => {
                    write_count_header(&mut out, 0xd0, pairs.len());
                    for &(k, _) in pairs {
                        write_ref(&mut out, k);
                    }
                    for &(_, v) in pairs {
                        write_ref(&mut out, v);
                    }
                }
            }
        }

        let offset_table_offset = out.len();
        let offset_int_size: u8 = if offset_table_offset <= 0xff {
            1
        } else if offset_table_offset <= 0xffff {
            2
        } else {
            4
        };
        for off in offsets {
            match offset_int_size {
                1 => out.push(off as u8),
                2 => out.extend_from_slice(&(off as u16).to_be_bytes()),
                _ => out.extend_from_slice(&(off as u32).to_be_bytes()),
            }
        }

        // 32-byte trailer
        out.extend_from_slice(&[0u8; 6]);
        out.push(offset_int_size);
        out.push(ref_size as u8);
        out.extend_from_slice(&(obj_count as u64).to_be_bytes());
        out.extend_from_slice(&(root_idx as u64).to_be_bytes());
        out.extend_from_slice(&(offset_table_offset as u64).to_be_bytes());
        out
    }
}

/// Build an `NSKeyedArchiver` `bplist00` for an Apple ProApps curve channel (`PAEColorCurveChannelData`,
/// `PAEHueCurveChannelData`, or `PAEOffsetColorCurveChannelData`).
fn build_pae_curve_bplist(
    class_name: &str,
    points: &[(f64, f64)],
    color_flags: (bool, bool, bool), // (red, green, blue)
    offset: Option<f64>,
) -> Vec<u8> {
    let mut b = BplistBuilder::new();

    // Reserve index 0 for root dict (replaced after building $objects).
    let root_idx = b.push(BpObj::Dict(Vec::new()));

    // Build $objects array (NSKeyedArchiver object table)
    let mut ns_objs: Vec<usize> = Vec::new();
    let null_str = b.str_obj("$null");
    ns_objs.push(null_str); // UID 0 = "$null"

    // Reserve UID 1 for root object dict (replaced below)
    let root_obj_bplist_idx = b.push(BpObj::Dict(Vec::new()));
    ns_objs.push(root_obj_bplist_idx); // UID 1 = root PAE*ChannelData

    let mut add_ns_obj = |obj_idx: usize| -> usize {
        let uid = ns_objs.len();
        ns_objs.push(obj_idx);
        uid
    };

    // NSValue class descriptor
    let k_classname = b.str_obj("$classname");
    let k_classes = b.str_obj("$classes");
    let k_class = b.str_obj("$class");
    let s_nsobject = b.str_obj("NSObject");

    let s_nsvalue = b.str_obj("NSValue");
    let nsvalue_classes = b.push(BpObj::Array(vec![s_nsvalue, s_nsobject]));
    let nsvalue_cls_dict = b.push(BpObj::Dict(vec![
        (k_classname, s_nsvalue),
        (k_classes, nsvalue_classes),
    ]));
    let nsvalue_cls_uid = add_ns_obj(nsvalue_cls_dict);

    // Each point as an NSValue dict { NS.special: 1, NS.pointval: UID("{x, y}"), $class: UID(NSValue) }
    let k_special = b.str_obj("NS.special");
    let k_pointval = b.str_obj("NS.pointval");
    let v_special_1 = b.push(BpObj::Int(1));
    let mut pt_uids: Vec<usize> = Vec::with_capacity(points.len());
    for &(x, y) in points {
        let pt_str = format!("{{{x:.6}, {y:.6}}}");
        let s_idx = b.push(BpObj::Ascii(pt_str));
        let str_uid = add_ns_obj(s_idx);
        let u_str = b.push(BpObj::Uid(str_uid));
        let u_cls = b.push(BpObj::Uid(nsvalue_cls_uid));
        let val_dict = b.push(BpObj::Dict(vec![
            (k_special, v_special_1),
            (k_pointval, u_str),
            (k_class, u_cls),
        ]));
        let val_uid = add_ns_obj(val_dict);
        pt_uids.push(val_uid);
    }

    // NSMutableArray class + points array object
    let s_nsmutarr = b.str_obj("NSMutableArray");
    let s_nsarr = b.str_obj("NSArray");
    let arr_classes = b.push(BpObj::Array(vec![s_nsmutarr, s_nsarr, s_nsobject]));
    let arr_cls_dict = b.push(BpObj::Dict(vec![
        (k_classname, s_nsmutarr),
        (k_classes, arr_classes),
    ]));
    let arr_cls_uid = add_ns_obj(arr_cls_dict);

    let mut pt_uid_refs = Vec::with_capacity(pt_uids.len());
    for uid in pt_uids {
        pt_uid_refs.push(b.push(BpObj::Uid(uid)));
    }
    let pt_arr_obj = b.push(BpObj::Array(pt_uid_refs));
    let k_ns_objects = b.str_obj("NS.objects");
    let u_arr_cls = b.push(BpObj::Uid(arr_cls_uid));
    let points_array_dict = b.push(BpObj::Dict(vec![
        (k_ns_objects, pt_arr_obj),
        (k_class, u_arr_cls),
    ]));
    let points_uid = add_ns_obj(points_array_dict);

    // Root PAE*ChannelData class descriptor
    let s_pae_cls = b.str_obj(class_name);
    let pae_classes = b.push(BpObj::Array(vec![s_pae_cls, s_nsobject]));
    let pae_cls_dict = b.push(BpObj::Dict(vec![
        (k_classname, s_pae_cls),
        (k_classes, pae_classes),
    ]));
    let pae_cls_uid = add_ns_obj(pae_cls_dict);

    // Populate root PAE*ChannelData dict at UID 1
    let mut root_fields: Vec<(usize, usize)> = Vec::new();
    let k_points = b.str_obj("points");
    let u_points = b.push(BpObj::Uid(points_uid));
    root_fields.push((k_points, u_points));

    let f_one = b.push(BpObj::Float64(1.0));
    if color_flags.0 {
        let k_r = b.str_obj("red");
        let k_dr = b.str_obj("defaultRed");
        root_fields.push((k_r, f_one));
        root_fields.push((k_dr, f_one));
    }
    if color_flags.1 {
        let k_g = b.str_obj("green");
        let k_dg = b.str_obj("defaultGreen");
        root_fields.push((k_g, f_one));
        root_fields.push((k_dg, f_one));
    }
    if color_flags.2 {
        let k_b = b.str_obj("blue");
        let k_db = b.str_obj("defaultBlue");
        root_fields.push((k_b, f_one));
        root_fields.push((k_db, f_one));
    }
    if let Some(off) = offset {
        let k_off = b.str_obj("offset");
        let f_off = b.push(BpObj::Float64(off));
        root_fields.push((k_off, f_off));
    }
    let u_pae_cls = b.push(BpObj::Uid(pae_cls_uid));
    root_fields.push((k_class, u_pae_cls));
    b.objs[root_obj_bplist_idx] = BpObj::Dict(root_fields);

    // Top-level NSKeyedArchiver dict
    let k_version = b.str_obj("$version");
    let v_version = b.push(BpObj::Int(100_000));
    let k_archiver = b.str_obj("$archiver");
    let v_archiver = b.str_obj("NSKeyedArchiver");
    let k_top = b.str_obj("$top");
    let k_dollar0 = b.str_obj("$0");
    let u_root = b.push(BpObj::Uid(1));
    let top_dict = b.push(BpObj::Dict(vec![(k_dollar0, u_root)]));
    let k_objects = b.str_obj("$objects");
    let objects_arr = b.push(BpObj::Array(ns_objs));

    b.objs[root_idx] = BpObj::Dict(vec![
        (k_version, v_version),
        (k_archiver, v_archiver),
        (k_top, top_dict),
        (k_objects, objects_arr),
    ]);

    b.build(root_idx)
}

fn encode_color_curve_param(
    param_name: &str,
    param_id: u32,
    pts: &[ColorCurvePoint],
    color_flags: (bool, bool, bool),
) -> String {
    let default_pts = [(0.0, 0.0), (1.0, 1.0)];
    let mut data_pts: Vec<(f64, f64)> = if pts.is_empty() {
        default_pts.to_vec()
    } else {
        pts.iter()
            .map(|p| (p.x.clamp(0.0, 1.0), p.y.clamp(0.0, 1.0)))
            .collect()
    };
    data_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let def_bp = build_pae_curve_bplist("PAEColorCurveChannelData", &default_pts, color_flags, None);
    let dat_bp = build_pae_curve_bplist("PAEColorCurveChannelData", &data_pts, color_flags, None);
    wrap_bplist_in_ozml_b64(param_name, param_id, &def_bp, &dat_bp)
}

fn encode_hue_sat_curve_param(
    param_name: &str,
    param_id: u32,
    pts: &[ColorCurvePoint],
    is_offset_curve: bool,
) -> String {
    let default_pts: &[(f64, f64)] = if is_offset_curve {
        &[(0.0, 0.0), (1.0, 0.0)]
    } else {
        &[]
    };
    let (cls, color_flags) = if is_offset_curve {
        ("PAEOffsetColorCurveChannelData", (true, true, true))
    } else {
        ("PAEHueCurveChannelData", (false, false, false))
    };
    let mut data_pts: Vec<(f64, f64)> = if pts.is_empty() {
        default_pts.to_vec()
    } else {
        // Canonical HueSatCurves store y ∈ [-1.0, 1.0] signed delta from neutral 0.0,
        // matching FCP's PAEHueCurveChannelData / PAEOffsetColorCurveChannelData directly.
        pts.iter()
            .map(|p| (p.x.clamp(0.0, 1.0), p.y.clamp(-1.0, 1.0)))
            .collect()
    };
    data_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let def_bp = build_pae_curve_bplist(cls, default_pts, color_flags, Some(0.0));
    let dat_bp = build_pae_curve_bplist(cls, &data_pts, color_flags, Some(0.0));
    wrap_bplist_in_ozml_b64(param_name, param_id, &def_bp, &dat_bp)
}

// ── FCPXML Color Effect Serialization (Writer) ────────────────────────────

/// Project a canonical `ColorWheel` (`hue_deg`, `saturation`, `luma`) into FCP's
/// `(warmth, tint)` slider space (`[-100, +100]`) when basic temperature/tint aren't set.
fn wheel_to_warmth_tint(w: Option<&ColorWheel>) -> (f64, f64) {
    let Some(wheel) = w else {
        return (0.0, 0.0);
    };
    if wheel.saturation.abs() <= 1e-4 {
        return (0.0, 0.0);
    }
    let rad = wheel.hue_deg.to_radians();
    // 0° = Red (+warmth), 180° = Cyan (-warmth); 300° = Magenta (+tint), 120° = Green (-tint)
    let warmth = (wheel.saturation * rad.cos() * 100.0).clamp(-100.0, 100.0);
    let tint = (wheel.saturation * (-rad.sin()) * 100.0).clamp(-100.0, 100.0);
    (warmth, tint)
}

/// Write a single `<filter-video ref="..." name="Color Adjustments">` block.
/// When `neutral == true`, emits all zeroed slider values (used for the inactive half of
/// FCP's mandatory inside/outside pair inside `<filter-video-mask>`).
pub fn write_color_adjustments_filter_xml(
    lum: &LumetriData,
    fx_rid: &str,
    neutral: bool,
    is_hdr_pq: bool,
    pad: &str,
    xml: &mut String,
) {
    let (exp, con, bri, hi, bp, sh, whi, sat, w_hi, t_hi, w_mid, t_mid, w_sh, t_sh) = if neutral {
        (
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        )
    } else {
        let exp_raw = lum.exposure.unwrap_or(0.0);
        let exp_val = if exp_raw.abs() > 1e-4 {
            (exp_raw * 25.0).clamp(-100.0, 100.0)
        } else if let Some(off) = lum.offset_rgb {
            let off_luma = (off[0] + off[1] + off[2]) / 3.0;
            (off_luma * 80.0).clamp(-100.0, 100.0)
        } else {
            0.0
        };
        let sh_val = lum.shadows.unwrap_or_else(|| {
            lum.shadows_wheel
                .as_ref()
                .map(|w| ((w.luma - 0.5) * 160.0).clamp(-100.0, 100.0))
                .unwrap_or(0.0)
        });
        let bri_val = lum
            .midtones_wheel
            .as_ref()
            .map(|w| ((w.luma - 0.5) * 160.0).clamp(-100.0, 100.0))
            .unwrap_or(0.0);
        let hi_val = lum.highlights.unwrap_or_else(|| {
            lum.highlights_wheel
                .as_ref()
                .map(|w| ((w.luma - 0.5) * 160.0).clamp(-100.0, 100.0))
                .unwrap_or(0.0)
        });
        let temp = lum.temperature.unwrap_or(0.0).clamp(-100.0, 100.0);
        let tint = lum.tint.unwrap_or(0.0).clamp(-100.0, 100.0);
        let (wh_w, wh_t) = wheel_to_warmth_tint(lum.highlights_wheel.as_ref());
        let (wm_w, wm_t) = wheel_to_warmth_tint(lum.midtones_wheel.as_ref());
        let (ws_w, ws_t) = wheel_to_warmth_tint(lum.shadows_wheel.as_ref());

        (
            exp_val,
            lum.contrast.unwrap_or(0.0).clamp(-100.0, 100.0),
            bri_val,
            hi_val.clamp(-100.0, 100.0),
            lum.blacks.unwrap_or(0.0).clamp(-100.0, 100.0),
            sh_val.clamp(-100.0, 100.0),
            lum.whites.unwrap_or(0.0).clamp(-100.0, 100.0),
            (lum.saturation.unwrap_or(100.0) - 100.0).clamp(-100.0, 100.0),
            (temp + wh_w).clamp(-100.0, 100.0),
            (tint + wh_t).clamp(-100.0, 100.0),
            (temp + wm_w).clamp(-100.0, 100.0),
            (tint + wm_t).clamp(-100.0, 100.0),
            (temp + ws_w).clamp(-100.0, 100.0),
            (tint + ws_t).clamp(-100.0, 100.0),
        )
    };

    let fmt_v = |v: f64| -> String {
        if v.abs() < 1e-4 {
            "0".to_string()
        } else {
            format!("{v:.2}")
        }
    };

    xml.push_str(&format!(
        "{pad}<filter-video ref=\"{fx_rid}\" name=\"Color Adjustments\">\n"
    ));
    xml.push_str(&format!(
        "{pad}  <data key=\"effectConfig\">{COLOR_ADJUSTMENTS_EFFECT_CONFIG_B64}</data>\n"
    ));
    if is_hdr_pq {
        xml.push_str(&format!(
            "{pad}  <param name=\"Control Range\" key=\"19\" value=\"2 (PQ 1000 nits)\"/>\n"
        ));
    }
    xml.push_str(&format!(
        "{pad}  <param name=\"\" key=\"20\" value=\"{COLOR_ADJ_KEY20_INSIDE_B64}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Neutralization Data\" key=\"23\" value=\"{COLOR_ADJ_KEY23_NEUTRAL_B64}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"trigger Enhance\" key=\"18\" value=\"6\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Exposure\" key=\"3\" value=\"{}\"/>\n",
        fmt_v(exp)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Contrast\" key=\"17\" value=\"{}\"/>\n",
        fmt_v(con)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Brightness\" key=\"2\" value=\"{}\"/>\n",
        fmt_v(bri)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Highlights\" key=\"7\" value=\"{}\"/>\n",
        fmt_v(hi)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Black Point\" key=\"1\" value=\"{}\"/>\n",
        fmt_v(bp)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Shadows\" key=\"4\" value=\"{}\"/>\n",
        fmt_v(sh)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Super Highlights\" key=\"25\" value=\"{}\"/>\n",
        fmt_v(whi)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Saturation\" key=\"16\" value=\"{}\"/>\n",
        fmt_v(sat)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Highlights Warmth\" key=\"10\" value=\"{}\"/>\n",
        fmt_v(w_hi)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Highlights Tint\" key=\"11\" value=\"{}\"/>\n",
        fmt_v(t_hi)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Midtones Warmth\" key=\"12\" value=\"{}\"/>\n",
        fmt_v(w_mid)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Midtones Tint\" key=\"13\" value=\"{}\"/>\n",
        fmt_v(t_mid)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Shadows Warmth\" key=\"14\" value=\"{}\"/>\n",
        fmt_v(w_sh)
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Shadows Tint\" key=\"15\" value=\"{}\"/>\n",
        fmt_v(t_sh)
    ));
    xml.push_str(&format!("{pad}</filter-video>\n"));
}

/// Write a `<filter-video ref="..." name="Color Curves">` block from canonical `ColorCurves`.
pub fn write_color_curves_filter_xml(
    curves: &ColorCurves,
    fx_rid: &str,
    pad: &str,
    xml: &mut String,
) {
    let c1 = encode_color_curve_param("Curve 1", 1, &curves.red, (true, false, false));
    let c2 = encode_color_curve_param("Curve 2", 2, &curves.green, (false, true, false));
    let c3 = encode_color_curve_param("Curve 3", 3, &curves.blue, (false, false, true));
    let luma = encode_color_curve_param("Luma", 4, &curves.luma, (true, true, true));

    xml.push_str(&format!(
        "{pad}<filter-video ref=\"{fx_rid}\" name=\"Color Curves\">\n"
    ));
    xml.push_str(&format!(
        "{pad}  <data key=\"effectConfig\">{COLOR_CURVES_EFFECT_CONFIG_B64}</data>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Preserve Luma\" key=\"8889\" value=\"1\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Curve 1\" key=\"1\" value=\"{c1}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Curve 2\" key=\"2\" value=\"{c2}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Curve 3\" key=\"3\" value=\"{c3}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Luma\" key=\"4\" value=\"{luma}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"OSC\" key=\"9321\" value=\"{COLOR_CURVES_OSC_NEUTRAL_B64}\"/>\n"
    ));
    xml.push_str(&format!("{pad}</filter-video>\n"));
}

/// Write a `<filter-video ref="..." name="Hue/Saturation Curves">` block from canonical `HueSatCurves`.
pub fn write_hue_sat_curves_filter_xml(
    hsl: &HueSatCurves,
    fx_rid: &str,
    pad: &str,
    xml: &mut String,
) {
    let hvh = encode_hue_sat_curve_param("Hue vs. Hue", 1, &hsl.hue_vs_hue, false);
    let hvs = encode_hue_sat_curve_param("Hue vs. Saturation", 2, &hsl.hue_vs_sat, false);
    let hvl = encode_hue_sat_curve_param("Hue vs. Luma", 3, &hsl.hue_vs_luma, false);
    let lvs = encode_hue_sat_curve_param("Luma vs. Saturation", 4, &hsl.luma_vs_sat, true);
    let svs = encode_hue_sat_curve_param("Saturation vs. Saturation", 5, &hsl.sat_vs_sat, true);

    xml.push_str(&format!(
        "{pad}<filter-video ref=\"{fx_rid}\" name=\"Hue/Saturation Curves\">\n"
    ));
    xml.push_str(&format!(
        "{pad}  <data key=\"effectConfig\">{COLOR_CURVES_EFFECT_CONFIG_B64}</data>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Hue vs. Hue\" key=\"1\" value=\"{hvh}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Hue vs. Saturation\" key=\"2\" value=\"{hvs}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Hue vs. Luma\" key=\"3\" value=\"{hvl}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Luma vs. Saturation\" key=\"4\" value=\"{lvs}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Saturation vs. Saturation\" key=\"5\" value=\"{svs}\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"Preserve Luma\" key=\"8894\" value=\"1\"/>\n"
    ));
    xml.push_str(&format!(
        "{pad}  <param name=\"OSC\" key=\"9321\" value=\"{COLOR_CURVES_OSC_NEUTRAL_B64}\"/>\n"
    ));
    xml.push_str(&format!("{pad}</filter-video>\n"));
}

// ── FCPXML Color Effect Deserialization (Reader) ──────────────────────────

fn parse_ns_pointval(s: &str) -> Option<(f64, f64)> {
    let trimmed = s.trim().trim_start_matches('{').trim_end_matches('}');
    let (a, b) = trimmed.split_once(',')?;
    let x = a.trim().parse::<f64>().ok()?;
    let y = b.trim().parse::<f64>().ok()?;
    if x.is_finite() && y.is_finite() {
        Some((x, y))
    } else {
        None
    }
}

fn extract_pae_curve_points(plist: &PlistValue) -> (Vec<(f64, f64)>, f64) {
    let offset = plist
        .get("offset")
        .and_then(PlistValue::as_f64)
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let mut pts = Vec::new();
    if let Some(arr) = plist.get("points").and_then(PlistValue::as_array) {
        for item in arr {
            if let Some(pv) = item.get("NS.pointval").and_then(PlistValue::as_str)
                && let Some((x, y)) = parse_ns_pointval(pv)
            {
                pts.push((x, y));
            }
        }
    }
    (pts, offset)
}

fn collect_params(node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for p in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("param"))
    {
        let key = p
            .attribute("key")
            .filter(|k| !k.trim().is_empty())
            .or_else(|| p.attribute("name"))
            .unwrap_or("")
            .trim();
        let val = p
            .attribute("value")
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                p.descendants()
                    .find(|n| n.is_element() && n.has_tag_name("keyframe"))
                    .and_then(|kf| kf.attribute("value"))
            })
            .unwrap_or("")
            .trim();
        if !key.is_empty() && !val.is_empty() {
            map.insert(key.to_string(), val.to_string());
        }
    }
    map
}

fn parse_f64_param(params: &BTreeMap<String, String>, key: &str, default: f64) -> f64 {
    params
        .get(key)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn opt_nonzero(v: f64) -> Option<f64> {
    (v.abs() > 1e-4).then_some(v)
}

fn parse_color_adjustments_params(
    params: &BTreeMap<String, String>,
    display_name: &str,
) -> Option<LumetriData> {
    let exposure_fcp = parse_f64_param(params, "3", 0.0);
    let contrast = parse_f64_param(params, "17", 0.0);
    let brightness = parse_f64_param(params, "2", 0.0);
    let highlights = parse_f64_param(params, "7", 0.0);
    let black_point = parse_f64_param(params, "1", 0.0);
    let shadows = parse_f64_param(params, "4", 0.0);
    let super_highlights = parse_f64_param(params, "25", 0.0);
    let sat_delta = parse_f64_param(params, "16", 0.0);
    let w_hi = parse_f64_param(params, "10", 0.0);
    let t_hi = parse_f64_param(params, "11", 0.0);
    let w_mid = parse_f64_param(params, "12", 0.0);
    let t_mid = parse_f64_param(params, "13", 0.0);
    let w_sh = parse_f64_param(params, "14", 0.0);
    let t_sh = parse_f64_param(params, "15", 0.0);

    let exposure = (exposure_fcp / 25.0) + (brightness / 66.67);
    let temperature = (w_hi + w_mid + w_sh) / 3.0;
    let tint = (t_hi + t_mid + t_sh) / 3.0;
    let sat = (100.0 + sat_delta).clamp(0.0, 200.0);

    let lum = LumetriData {
        display_name: display_name.to_string(),
        exposure: opt_nonzero(exposure),
        contrast: opt_nonzero(contrast),
        highlights: opt_nonzero(highlights),
        shadows: opt_nonzero(shadows),
        whites: opt_nonzero(super_highlights),
        blacks: opt_nonzero(black_point),
        saturation: ((sat - 100.0).abs() > 1e-4).then_some(sat),
        temperature: opt_nonzero(temperature),
        tint: opt_nonzero(tint),
        ..LumetriData::default()
    };
    if lumetri_has_basic_adjustments(&lum) {
        Some(lum)
    } else {
        None
    }
}

fn parse_color_correction_board_params(
    params: &BTreeMap<String, String>,
    display_name: &str,
) -> Option<LumetriData> {
    let sat_g = parse_f64_param(params, "2004", 0.5);
    let exp_g = parse_f64_param(params, "2008", 0.5);
    let exp_hi = parse_f64_param(params, "2009", 0.5);
    let exp_mid = parse_f64_param(params, "2010", 0.5);
    let exp_sh = parse_f64_param(params, "2011", 0.5);

    let board_wheel = |color_key: &str, luma_raw: f64| -> Option<ColorWheel> {
        let mut hue_deg = 0.0;
        let mut sat = 0.0;
        if let Some(raw) = params.get(color_key) {
            let mut parts = raw.split_whitespace();
            if let (Some(h_s), Some(a_s)) = (parts.next(), parts.next())
                && let (Ok(h), Ok(a)) = (h_s.parse::<f64>(), a_s.parse::<f64>())
                && h.is_finite()
                && a.is_finite()
            {
                hue_deg = (h * 360.0).rem_euclid(360.0);
                sat = ((a - 0.5).abs() * 2.0).clamp(0.0, 1.0);
                if a < 0.5 {
                    hue_deg = (hue_deg + 180.0).rem_euclid(360.0);
                }
            }
        }
        let w = ColorWheel {
            hue_deg,
            luma: luma_raw.clamp(0.0, 1.0),
            saturation: sat,
        };
        (!w.is_neutral()).then_some(w)
    };

    let sat_pct = (sat_g * 200.0).clamp(0.0, 200.0);
    let lum = LumetriData {
        display_name: display_name.to_string(),
        exposure: opt_nonzero((exp_g - 0.5) * 4.0),
        saturation: ((sat_pct - 100.0).abs() > 1e-4).then_some(sat_pct),
        shadows_wheel: board_wheel("2003", exp_sh),
        midtones_wheel: board_wheel("2002", exp_mid),
        highlights_wheel: board_wheel("2001", exp_hi),
        ..LumetriData::default()
    };
    if lumetri_has_basic_adjustments(&lum) {
        Some(lum)
    } else {
        None
    }
}

fn parse_color_wheels_params(
    params: &BTreeMap<String, String>,
    display_name: &str,
    hue_in_radians: bool,
) -> Option<LumetriData> {
    let temp_k = parse_f64_param(params, "8890", 5000.0);
    let tint = parse_f64_param(params, "8891", 0.0);
    let raw_hue = parse_f64_param(params, "8892", 0.0);
    let hue = if hue_in_radians {
        raw_hue.to_degrees()
    } else {
        raw_hue
    };

    let decode_wheel = |key: &str| -> (f64, f64, f64, f64) {
        let Some(b64) = params.get(key) else {
            return (0.5, 0.5, 0.0, 0.0);
        };
        let Some(pl) = decode_ozml_channel_plist(b64) else {
            return (0.5, 0.5, 0.0, 0.0);
        };
        let light = pl
            .get("light")
            .and_then(PlistValue::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(0.5);
        let sat = pl
            .get("saturation")
            .and_then(PlistValue::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(0.5);
        let radius = pl
            .get("radius")
            .and_then(PlistValue::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        let theta = pl
            .get("theta")
            .and_then(PlistValue::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        (light, sat, radius, theta)
    };

    let (g_light, g_sat, g_rad, g_th) = decode_wheel("1");
    let to_wheel = |key: &str| -> Option<ColorWheel> {
        let (light, _, rad, th) = decode_wheel(key);
        let w = ColorWheel {
            hue_deg: th.to_degrees().rem_euclid(360.0),
            luma: light.clamp(0.0, 1.0),
            saturation: (rad * 8.0).clamp(0.0, 1.0),
        };
        (!w.is_neutral()).then_some(w)
    };

    let offset_rgb = if g_rad.abs() > 1e-5 {
        let scale = g_rad * 2.0;
        Some([
            scale * g_th.cos(),
            scale * (g_th - std::f64::consts::TAU / 3.0).cos(),
            scale * (g_th + std::f64::consts::TAU / 3.0).cos(),
        ])
    } else {
        None
    };

    let sat_pct = (g_sat * 200.0).clamp(0.0, 200.0);
    let lum = LumetriData {
        display_name: display_name.to_string(),
        temperature: opt_nonzero(((temp_k - 5000.0) / 50.0).clamp(-100.0, 100.0)),
        tint: opt_nonzero(tint),
        hue: opt_nonzero(hue),
        exposure: opt_nonzero((g_light - 0.5) * 4.0),
        saturation: ((sat_pct - 100.0).abs() > 1e-4).then_some(sat_pct),
        offset_rgb,
        shadows_wheel: to_wheel("2"),
        midtones_wheel: to_wheel("3"),
        highlights_wheel: to_wheel("4"),
        ..LumetriData::default()
    };
    if lumetri_has_basic_adjustments(&lum) || lum.hue.is_some() {
        Some(lum)
    } else {
        None
    }
}

fn parse_color_curves_params(
    params: &BTreeMap<String, String>,
    display_name: &str,
) -> Option<LumetriData> {
    let decode_curve = |key: &str| -> Vec<ColorCurvePoint> {
        let Some(b64) = params.get(key) else {
            return Vec::new();
        };
        let Some(pl) = decode_ozml_channel_plist(b64) else {
            return Vec::new();
        };
        let (pts, _) = extract_pae_curve_points(&pl);
        let mapped: Vec<ColorCurvePoint> = pts
            .into_iter()
            .map(|(x, y)| ColorCurvePoint {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            })
            .collect();
        if is_identity_rgb_curve(&mapped) {
            Vec::new()
        } else {
            mapped
        }
    };

    let curves = ColorCurves {
        red: decode_curve("1"),
        green: decode_curve("2"),
        blue: decode_curve("3"),
        luma: decode_curve("4"),
    };
    if curves.is_empty() {
        return None;
    }
    Some(LumetriData {
        display_name: display_name.to_string(),
        curves: Some(curves),
        ..LumetriData::default()
    })
}

fn parse_hue_sat_curves_params(
    params: &BTreeMap<String, String>,
    display_name: &str,
) -> Option<LumetriData> {
    let decode_curve = |key: &str| -> Vec<ColorCurvePoint> {
        let Some(b64) = params.get(key) else {
            return Vec::new();
        };
        let Some(pl) = decode_ozml_channel_plist(b64) else {
            return Vec::new();
        };
        let (pts, offset) = extract_pae_curve_points(&pl);
        let mapped: Vec<ColorCurvePoint> = pts
            .into_iter()
            .map(|(x, y)| ColorCurvePoint {
                x: x.clamp(0.0, 1.0),
                y: (y + offset).clamp(-1.0, 1.0),
            })
            .collect();
        if is_identity_hue_sat_curve(&mapped) {
            Vec::new()
        } else {
            mapped
        }
    };

    let hsl = HueSatCurves {
        hue_vs_hue: decode_curve("1"),
        hue_vs_sat: decode_curve("2"),
        hue_vs_luma: decode_curve("3"),
        luma_vs_sat: decode_curve("4"),
        sat_vs_sat: decode_curve("5"),
        sat_vs_luma: Vec::new(),
    };
    if hsl.is_empty() {
        return None;
    }
    Some(LumetriData {
        display_name: display_name.to_string(),
        hue_sat_curves: Some(hsl),
        ..LumetriData::default()
    })
}

/// Collect OZML `<parameter id="...">` scalar `<curve value="..."/>`, `<dataValue>...</dataValue>`,
/// and 2D `<parameter name="X/Y">` sub-parameters from a `.fcpbundle` `channelData` XML payload.
fn collect_ozml_params(xml_bytes: &[u8]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return map;
    };
    let Ok(doc) = roxmltree::Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return map;
    };

    fn extract_curve_val(param: Node<'_, '_>) -> Option<String> {
        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"))?;
        if let Some(v) = curve.attribute("value").filter(|s| !s.trim().is_empty()) {
            return Some(v.trim().to_string());
        }
        // Keyframed OZML curve: `<curve><keypoint><value>...</value></keypoint></curve>`
        // (also accept `<keyframe>` for legacy/synthetic payloads)
        curve
            .descendants()
            .find(|n| {
                n.is_element() && (n.has_tag_name("keypoint") || n.has_tag_name("keyframe"))
            })
            .and_then(|kf| {
                kf.children()
                    .find(|n| n.is_element() && n.has_tag_name("value"))
                    .and_then(|v| v.text())
                    .or_else(|| kf.attribute("value"))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    const MAX_OZML_PARAM_DEPTH: usize = 64;
    fn walk_ozml_params(node: Node<'_, '_>, map: &mut BTreeMap<String, String>, depth: usize) {
        if depth >= MAX_OZML_PARAM_DEPTH {
            return;
        }
        for child in node.children().filter(|n| n.is_element()) {
            if !child.has_tag_name("parameter") {
                walk_ozml_params(child, map, depth + 1);
                continue;
            }
            if let Some(id) = child
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Some(dv) = child
                    .children()
                    .find(|n| n.is_element() && n.has_tag_name("dataValue"))
                    .and_then(|n| n.text())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    map.insert(id.to_string(), dv.to_string());
                    continue;
                }
                if let Some(val) = extract_curve_val(child) {
                    map.insert(id.to_string(), val);
                    continue;
                }
                // 2D Color Board channel: `<parameter id="2000..2003"><parameter name="X" id="1">...</parameter><parameter name="Y" id="2">...</parameter></parameter>`
                let mut x_val: Option<String> = None;
                let mut y_val: Option<String> = None;
                let mut has_xy_sub = false;
                for sub in child
                    .children()
                    .filter(|n| n.is_element() && n.has_tag_name("parameter"))
                {
                    match sub.attribute("name") {
                        Some("X") => {
                            has_xy_sub = true;
                            x_val = extract_curve_val(sub);
                        }
                        Some("Y") => {
                            has_xy_sub = true;
                            y_val = extract_curve_val(sub);
                        }
                        _ => {}
                    }
                }
                if let (Some(x), Some(y)) = (x_val, y_val) {
                    map.insert(id.to_string(), format!("{x} {y}"));
                }
                if has_xy_sub {
                    // Never recurse into 2D X/Y sub-parameters so their local ids ("1"/"2")
                    // cannot overwrite top-level parameter ids.
                    continue;
                }
            }
            // Recurse into legitimate container parameter folders (e.g. "Inside Correction").
            walk_ozml_params(child, map, depth + 1);
        }
    }

    walk_ozml_params(doc.root(), &mut map, 0);
    map
}

/// Parse a native `.fcpbundle` OZML `channelData` payload for Final Cut Pro's built-in color
/// effects (`Color Adjustments`, `Match Color`, `Color Correction`, `Color Wheels`,
/// `Color Curves`, `Hue/Saturation Curves`) into canonical `LumetriData`.
pub fn parse_ozml_color_effect(
    uid: &str,
    display_name: &str,
    xml_bytes: &[u8],
    masks: &[MaskLayer],
) -> Option<LumetriData> {
    let params = collect_ozml_params(xml_bytes);
    if params.is_empty() {
        return None;
    }
    let label = if display_name.trim().is_empty() {
        "Color Adjustments"
    } else {
        display_name.trim()
    };
    let mut lum = match uid {
        FCP_COLOR_ADJUSTMENTS_UID | FCP_MATCH_COLOR_UID => {
            parse_color_adjustments_params(&params, label)?
        }
        FCP_COLOR_CORRECTION_UID => parse_color_correction_board_params(&params, label)?,
        FCP_COLOR_WHEELS_UID => parse_color_wheels_params(&params, label, true)?,
        FCP_COLOR_CURVES_UID => parse_color_curves_params(&params, label)?,
        FCP_HUE_SAT_CURVES_UID => parse_hue_sat_curves_params(&params, label)?,
        _ => return None,
    };
    if !masks.is_empty() {
        if masks.iter().any(|m| m.is_tracked()) {
            lum.is_animated = true;
        }
        lum.masks = masks.to_vec();
    }
    Some(lum)
}

/// Parse a `<filter-video>` color effect node into a `LumetriData`, if its UID matches
/// one of Final Cut Pro's native color effects and it is enabled with non-neutral adjustments.
pub fn parse_fcpxml_color_filter(
    node: Node<'_, '_>,
    uid: &str,
    masks: &[MaskLayer],
) -> Option<LumetriData> {
    if node.attribute("enabled").is_some_and(|s| s == "0") {
        return None;
    }
    let display_name = node
        .attribute("name")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Color Adjustments");
    let params = collect_params(node);
    let mut lum = match uid {
        FCP_COLOR_ADJUSTMENTS_UID | FCP_MATCH_COLOR_UID => {
            parse_color_adjustments_params(&params, display_name)?
        }
        FCP_COLOR_CORRECTION_UID => parse_color_correction_board_params(&params, display_name)?,
        FCP_COLOR_WHEELS_UID => parse_color_wheels_params(&params, display_name, false)?,
        FCP_COLOR_CURVES_UID => parse_color_curves_params(&params, display_name)?,
        FCP_HUE_SAT_CURVES_UID => parse_hue_sat_curves_params(&params, display_name)?,
        _ => return None,
    };
    if !masks.is_empty() {
        if masks.iter().any(|m| m.is_tracked()) {
            lum.is_animated = true;
        }
        lum.masks = masks.to_vec();
    }
    Some(lum)
}

/// Invert a mask stack for the second ("Outside Mask") `<filter-video>` child inside
/// Final Cut Pro's `<filter-video-mask>` pair (or `<filter-video-mask inverted="1">`).
/// Applies De Morgan's law across multi-mask stacks so `¬(A ∪ B)` becomes `(¬A) ∩ (¬B)`.
pub fn invert_masks_for_outside_grade(masks: &[MaskLayer]) -> Vec<MaskLayer> {
    let mut out = masks.to_vec();
    if out.len() <= 1 {
        if let Some(first) = out.first_mut() {
            first.inverted = !first.inverted;
        }
        return out;
    }
    for (i, m) in out.iter_mut().enumerate() {
        if i == 0 {
            m.inverted = !m.inverted;
        } else {
            match m.blend_mode {
                nle_core::MaskBlendMode::Add => {
                    m.inverted = !m.inverted;
                    m.blend_mode = nle_core::MaskBlendMode::Intersect;
                }
                nle_core::MaskBlendMode::Intersect => {
                    m.inverted = !m.inverted;
                    m.blend_mode = nle_core::MaskBlendMode::Add;
                }
                nle_core::MaskBlendMode::Subtract => {
                    // ¬(A ∩ ¬B) = (¬A) ∪ B — keep `m.inverted` unchanged.
                    m.blend_mode = nle_core::MaskBlendMode::Add;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_ozml_b64_and_bplist_curves_roundtrip() {
        let curves = ColorCurves {
            luma: vec![
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.25, y: 0.18 },
                ColorCurvePoint { x: 0.75, y: 0.84 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            red: vec![
                ColorCurvePoint { x: 0.0, y: 0.05 },
                ColorCurvePoint { x: 0.5, y: 0.62 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            green: Vec::new(),
            blue: Vec::new(),
        };
        let enc_luma = encode_color_curve_param("Luma", 4, &curves.luma, (true, true, true));
        let pl = decode_ozml_channel_plist(&enc_luma).expect("decode generated Luma curve");
        let (pts, _) = extract_pae_curve_points(&pl);
        assert_eq!(pts.len(), 4);
        assert!((pts[1].0 - 0.25).abs() < 1e-5);
        assert!((pts[1].1 - 0.18).abs() < 1e-5);
        assert!((pts[2].0 - 0.75).abs() < 1e-5);
        assert!((pts[2].1 - 0.84).abs() < 1e-5);

        let hsl = HueSatCurves {
            hue_vs_sat: vec![
                ColorCurvePoint { x: 0.1, y: 0.15 },
                ColorCurvePoint { x: 0.6, y: -0.18 },
            ],
            luma_vs_sat: vec![
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.5, y: 0.22 },
                ColorCurvePoint { x: 1.0, y: 0.0 },
            ],
            ..HueSatCurves::default()
        };
        let enc_hvs = encode_hue_sat_curve_param("Hue vs. Saturation", 2, &hsl.hue_vs_sat, false);
        let pl_hvs = decode_ozml_channel_plist(&enc_hvs).expect("decode generated HvsS");
        let (pts_hvs, off_hvs) = extract_pae_curve_points(&pl_hvs);
        assert_eq!(pts_hvs.len(), 2);
        assert!(((pts_hvs[0].1 + off_hvs) - 0.15).abs() < 1e-5);
        assert!(((pts_hvs[1].1 + off_hvs) - (-0.18)).abs() < 1e-5);

        let enc_lvs = encode_hue_sat_curve_param("Luma vs. Saturation", 4, &hsl.luma_vs_sat, true);
        let pl_lvs = decode_ozml_channel_plist(&enc_lvs).expect("decode generated LvsS");
        let (pts_lvs, off_lvs) = extract_pae_curve_points(&pl_lvs);
        assert_eq!(pts_lvs.len(), 3);
        assert!(((pts_lvs[1].1 + off_lvs) - 0.22).abs() < 1e-5);
    }

    #[test]
    fn color_board_node_ignores_nonfinite_wheel_values() {
        let xml = r#"
            <filter-video name="Color Board">
                <param name="Shadows" key="2003" value="inf NaN"/>
                <param name="Exposure" key="2008" value="0.75"/>
            </filter-video>
        "#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let lum = parse_color_correction_board_params(
            &collect_params(doc.root_element()),
            "Color Board",
        )
            .expect("valid exposure produces LumetriData");
        // Non-finite shadows wheel must be ignored rather than producing NaN hue
        assert!(lum.shadows_wheel.is_none());
        assert!(lum.exposure.is_some_and(|e| e.is_finite()));
    }

    #[test]
    fn parses_fcpbundle_ozml_color_adjustments_and_raw_data_value_curves() {
        let adj_ozml = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ozxmlscene>
<ozml version="5.15">
  <parameter name="Inside Correction" id="100">
    <parameter name="Exposure" id="3"><curve type="1" value="-25"/></parameter>
    <parameter name="Contrast" id="17"><curve type="1" value="15"/></parameter>
    <parameter name="Saturation" id="16"><curve type="1" value="10"/></parameter>
  </parameter>
</ozml>"#;
        let lum = parse_ozml_color_effect(
            FCP_COLOR_ADJUSTMENTS_UID,
            "Color Adjustments",
            adj_ozml,
            &[],
        )
        .expect("decode OZML Color Adjustments");
        assert!((lum.exposure.unwrap() - (-1.0)).abs() < 1e-4);
        assert!((lum.contrast.unwrap() - 15.0).abs() < 1e-4);
        assert!((lum.saturation.unwrap() - 110.0).abs() < 1e-4);

        // Extract raw <dataValue> payload from an encoded RGB curve and feed directly as OZML
        let enc_b64 = encode_color_curve_param(
            "Luma",
            4,
            &[
                ColorCurvePoint { x: 0.0, y: 0.0 },
                ColorCurvePoint { x: 0.5, y: 0.65 },
                ColorCurvePoint { x: 1.0, y: 1.0 },
            ],
            (true, true, true),
        );
        let decoded_inner = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(enc_b64)
                .unwrap(),
        )
        .unwrap();
        let s = decoded_inner.find("<dataValue>").unwrap() + "<dataValue>".len();
        let e = decoded_inner[s..].find("</dataValue>").unwrap() + s;
        let raw_dv = &decoded_inner[s..e];
        let curves_ozml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><ozml version="5.15"><parameter name="Luma" id="4"><dataValue>{raw_dv}</dataValue></parameter></ozml>"#
        );
        let clum = parse_ozml_color_effect(
            FCP_COLOR_CURVES_UID,
            "Color Curves",
            curves_ozml.as_bytes(),
            &[],
        )
        .expect("decode OZML Color Curves");
        let luma = &clum.curves.expect("curves").luma;
        assert_eq!(luma.len(), 3);
        assert!((luma[1].y - 0.65).abs() < 1e-4);
    }

    #[test]
    fn ozml_parses_keypoint_and_does_not_overwrite_top_level_ids_with_xy_children() {
        let ozml = br#"<?xml version="1.0" encoding="UTF-8"?>
<ozml version="5.15">
  <parameter name="Exposure" id="1"><curve type="1"><keypoint><time>0 1 1 0</time><value>12.5</value></keypoint></curve></parameter>
  <parameter name="Temp" id="2"><curve type="1" value="5500"/></parameter>
  <parameter name="Global" id="2000">
    <parameter name="X" id="1"><curve type="1"><keypoint><time>0 1 1 0</time><value>0.25</value></keypoint></curve></parameter>
    <parameter name="Y" id="2"><curve type="1" value="-0.5"/></parameter>
  </parameter>
</ozml>"#;
        let params = collect_ozml_params(ozml);
        assert_eq!(params.get("1").map(String::as_str), Some("12.5"));
        assert_eq!(params.get("2").map(String::as_str), Some("5500"));
        assert_eq!(params.get("2000").map(String::as_str), Some("0.25 -0.5"));
    }
}
