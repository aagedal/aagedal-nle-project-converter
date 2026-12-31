use super::widgets::{EffectActionItem, effect_action_items};
use crate::settings::DefaultEffectPolicy;
use crate::theme;
use gpui_kit::{component::kbd::Kbd, *};
use nle_core::ConversionReport;
use nle_effects::{MappingAction, MappingFidelity};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

pub(super) fn reveal_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Reveal in Finder"
    }
    #[cfg(target_os = "windows")]
    {
        "Reveal in File Explorer"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Reveal in File Manager"
    }
}

pub(super) fn format_conversion_log(rep: &ConversionReport) -> String {
    rep.messages
        .iter()
        .map(|m| {
            let prefix = match (&m.sequence, &m.clip) {
                (Some(s), Some(c)) => format!("[{s} · {c}] "),
                (Some(s), None) => format!("[{s}] "),
                _ => String::new(),
            };
            format!("[{:?}] {}{} ({})", m.severity, prefix, m.message, m.code)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn shortcut_hint_badge(
    keystroke: &'static str,
    on_primary: bool,
) -> Option<impl IntoElement> {
    Keystroke::parse(keystroke).ok().map(|s| {
        let mut kbd = Kbd::new(s)
            .ml(px(4.))
            .px(px(5.))
            .py(px(1.))
            .text_size(px(10.5))
            .rounded(px(4.));
        if on_primary {
            let fg = theme::accent_fg();
            kbd = kbd
                .bg(theme::with_alpha(fg, 0.14))
                .text_color(theme::with_alpha(fg, 0.85));
        } else {
            kbd = kbd.bg(theme::surface_subtle()).text_color(theme::muted());
        }
        kbd
    })
}

pub(super) fn compact_color_space_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Extract parenthesized label from FCPXML NCLC strings like "1-1-1 (Rec. 709)" or "9-18-9 (Rec. 2020 HLG)"
    let candidate = if let (Some(l), Some(r)) = (trimmed.find('('), trimmed.rfind(')')) {
        if r > l + 1
            && trimmed[..l]
                .trim()
                .chars()
                .all(|c| c.is_ascii_digit() || c == '-')
        {
            trimmed[l + 1..r].trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    // Strip Premiere verbose suffixes like ",8-bit,Display-Referred" or ",10-bit,Display-Referred"
    let base = candidate.split(',').next().unwrap_or(candidate).trim();
    let lower = base.to_ascii_lowercase();

    if lower.contains("2100") && lower.contains("hlg") {
        return "Rec.2100 HLG".to_string();
    }
    if lower.contains("2100") && (lower.contains("pq") || lower.contains("2084")) {
        return "Rec.2100 PQ".to_string();
    }
    if lower.contains("2020") && lower.contains("hlg") {
        return "Rec.2020 HLG".to_string();
    }
    if lower.contains("2020") && (lower.contains("pq") || lower.contains("2084")) {
        return "Rec.2020 PQ".to_string();
    }
    if lower.contains("709-a") || lower.contains("709a") {
        return "Rec.709-A".to_string();
    }
    if lower == "bt709"
        || lower == "bt.709"
        || lower == "rec709"
        || lower == "rec.709"
        || lower == "rec. 709"
        || lower.starts_with("bt.709")
        || lower.starts_with("rec. 709")
        || lower.starts_with("rec.709")
    {
        return "Rec.709".to_string();
    }
    if lower == "bt2020"
        || lower == "bt.2020"
        || lower == "rec2020"
        || lower == "rec.2020"
        || lower == "rec. 2020"
    {
        return "Rec.2020".to_string();
    }
    if lower.contains("acescct") {
        return "ACEScct".to_string();
    }
    if lower.contains("acescg") {
        return "ACEScg".to_string();
    }
    if lower.contains("acescc") {
        return "ACEScc".to_string();
    }
    if lower.contains("davinci") && lower.contains("wide") {
        return "DaVinci WG".to_string();
    }

    base.replace("Rec. ", "Rec.").replace("BT. ", "BT.")
}

pub(super) fn format_timeline_spec(seq: &nle_core::SequenceSummary) -> String {
    let scan = if seq.interlaced { "i" } else { "p" };
    let base = format!("{}x{}@{}{scan}", seq.width, seq.height, seq.fps_label);
    if let Some(cs_raw) = seq.color_space.as_deref().filter(|s| !s.trim().is_empty()) {
        let cs = compact_color_space_label(cs_raw);
        if !cs.is_empty() {
            return format!("{base} – {cs}");
        }
    }
    base
}

pub(super) fn find_matching_effect_action_index(
    items: &[EffectActionItem],
    action: &MappingAction,
) -> Option<usize> {
    items
        .iter()
        .position(|item| &item.action == action)
        .or_else(|| {
            if let MappingAction::MapToEquivalent {
                target_effect_id,
                target_display_name,
                ..
            } = action
            {
                items.iter().position(|item| {
                    matches!(
                        &item.action,
                        MappingAction::MapToEquivalent {
                            target_effect_id: tid,
                            target_display_name: tname,
                            ..
                        } if tid.eq_ignore_ascii_case(target_effect_id)
                            && tname.eq_ignore_ascii_case(target_display_name)
                    )
                })
            } else {
                None
            }
        })
}

pub(super) fn resolve_reanalyzed_effect_decisions(
    new_plan: &nle_effects::EffectMappingPlan,
    custom_matched: &HashSet<String>,
    policy: DefaultEffectPolicy,
    prev_decisions: &BTreeMap<String, MappingAction>,
    prev_defaults: &BTreeMap<String, MappingAction>,
    _prev_custom_matched: &HashSet<String>,
    preserve_off_plan: bool,
) -> (
    BTreeMap<String, MappingAction>,
    BTreeMap<String, MappingAction>,
) {
    let mut next_actions = BTreeMap::new();
    let mut next_defaults = BTreeMap::new();
    if preserve_off_plan {
        for (k, v) in prev_decisions {
            next_actions.insert(k.clone(), v.clone());
        }
        for (k, v) in prev_defaults {
            next_defaults.insert(k.clone(), v.clone());
        }
    }
    for fx in &new_plan.effects {
        let valid_items = effect_action_items(fx);
        let is_custom = custom_matched.contains(&fx.key);
        let default_for_policy = if fx.fidelity == MappingFidelity::NativeAutomatic || is_custom {
            fx.default_action.clone()
        } else {
            match policy {
                DefaultEffectPolicy::Recommended => fx.default_action.clone(),
                DefaultEffectPolicy::MarkerOnly => MappingAction::PlaceMarkerOnly,
                DefaultEffectPolicy::SkipAll => MappingAction::Skip,
            }
        };
        let prev_decision = prev_decisions.get(&fx.key);
        let prev_default = prev_defaults.get(&fx.key);
        let matches_prev_default = matches!(
            (prev_decision, prev_default),
            (Some(dec), Some(def)) if dec == def
        );
        let adopt_new_default = matches_prev_default
            || (is_custom
                && (prev_decision.is_none()
                    || matches!(prev_decision, Some(MappingAction::PlaceMarkerOnly))));
        let chosen = if adopt_new_default {
            default_for_policy.clone()
        } else {
            prev_decision
                .and_then(|prev| {
                    find_matching_effect_action_index(&valid_items, prev)
                        .map(|idx| valid_items[idx].action.clone())
                })
                .unwrap_or_else(|| default_for_policy.clone())
        };
        next_actions.insert(fx.key.clone(), chosen);
        next_defaults.insert(fx.key.clone(), default_for_policy);
    }
    (next_actions, next_defaults)
}

pub(super) fn format_capcut_duration_us(duration_us: u64) -> String {
    if duration_us == 0 {
        return String::new();
    }
    let total_secs = duration_us.saturating_add(500_000) / 1_000_000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

pub(super) fn format_capcut_modified_us(modified_us: u64) -> String {
    if modified_us == 0 {
        return String::new();
    }
    let modified_secs = modified_us / 1_000_000;
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now_secs >= modified_secs {
        let diff = now_secs - modified_secs;
        if diff < 60 {
            return "just now".to_string();
        }
        if diff < 3600 {
            return format!("{}m ago", diff / 60);
        }
        if diff < 86_400 {
            return format!("{}h ago", diff / 3600);
        }
        if diff < 7 * 86_400 {
            return format!("{}d ago", diff / 86_400);
        }
    }
    // Fallback to UTC YYYY-MM-DD (Howard Hinnant civil-from-days algorithm).
    let days = (modified_secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

pub(super) fn ensure_file_extension(
    path: PathBuf,
    expected_exts: &[&str],
    default_ext: &str,
) -> PathBuf {
    let matches_expected = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|cur| {
            expected_exts
                .iter()
                .any(|exp| cur.eq_ignore_ascii_case(exp))
        });
    if matches_expected {
        return path;
    }
    let mut os = path.into_os_string();
    os.push(".");
    os.push(default_ext);
    PathBuf::from(os)
}
