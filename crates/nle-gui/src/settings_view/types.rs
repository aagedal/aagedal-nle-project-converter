use crate::backend::SUPPORTED_TARGETS;
use crate::settings::DefaultEffectPolicy;
use gpui_kit::{
    component::{IconName, select::SelectItem},
    *,
};
use nle_core::{EffectCategory, FcpNoteMapping, NleFormat};
use nle_effects::{CrossNlePluginSummary, builtin_effect_catalog_ref, known_items_for_nle};
use std::sync::atomic::{AtomicU64, Ordering};

static RULE_ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_rule_id() -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = RULE_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("rule-{ts}-{seq}")
}

pub(super) fn resolve_target_effect_id(
    target_nle: NleFormat,
    is_transition: bool,
    target_raw: &str,
) -> (String, String) {
    let trimmed = target_raw.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }

    let mut best_leaf_match: Option<(&str, &str)> = None;
    for rule in builtin_effect_catalog_ref() {
        for target in &rule.targets {
            if target.target_nle != target_nle {
                continue;
            }
            if (target.category == EffectCategory::Transition) != is_transition {
                continue;
            }
            if target.id.eq_ignore_ascii_case(trimmed)
                || target.display_name.eq_ignore_ascii_case(trimmed)
            {
                return (target.id.clone(), target.display_name.clone());
            }
            if best_leaf_match.is_none() {
                let leaf = target
                    .display_name
                    .rsplit('→')
                    .next()
                    .map_or("", str::trim);
                if !leaf.is_empty() && leaf.eq_ignore_ascii_case(trimmed) {
                    best_leaf_match = Some((&target.id, &target.display_name));
                }
            }
        }
    }
    if let Some((id, display_name)) = best_leaf_match {
        return (id.to_string(), display_name.to_string());
    }

    if is_transition {
        for item in known_items_for_nle(target_nle, target_nle, true) {
            if item.display_name.eq_ignore_ascii_case(trimmed)
                || item.match_pattern.eq_ignore_ascii_case(trimmed)
            {
                let id = if !item.match_pattern.trim().is_empty() {
                    item.match_pattern
                } else {
                    item.display_name.clone()
                };
                return (id, item.display_name);
            }
        }
    }

    (trimmed.to_string(), trimmed.to_string())
}

pub(super) fn target_input_value_for_rule(
    target_effect_id: &str,
    target_display_name: &str,
    note: &str,
) -> String {
    let trimmed_display = target_display_name.trim();
    if trimmed_display.is_empty() {
        return target_effect_id.to_string();
    }
    let trimmed_note = note.trim();
    if !trimmed_note.is_empty() {
        let suffix = format!(" ({trimmed_note})");
        if let Some(stripped) = trimmed_display.strip_suffix(&suffix) {
            return stripped.to_string();
        }
    }
    trimmed_display.to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CustomActionKind {
    MapToEquivalent,
    PlaceMarkerOnly,
    Skip,
}

pub(super) const MAPPING_SOURCE_NLES: &[(NleFormat, &str)] = &[
    (NleFormat::PremierePro, "Adobe Premiere Pro"),
    (NleFormat::DaVinciResolve, "DaVinci Resolve"),
    (NleFormat::FinalCutPro, "Final Cut Pro"),
    (NleFormat::AvidMediaComposer, "Avid Media Composer"),
    (NleFormat::CapCut, "CapCut"),
    (NleFormat::Kdenlive, "Kdenlive"),
    (NleFormat::FilmCraft, "FilmCraft"),
    (NleFormat::OpenShot, "OpenShot"),
];

pub(super) const MAPPING_TARGET_NLES: &[(NleFormat, &str)] = &[
    (NleFormat::DaVinciResolve, "DaVinci Resolve"),
    (NleFormat::PremierePro, "Adobe Premiere Pro"),
    (NleFormat::FinalCutPro, "Final Cut Pro"),
];

pub(super) fn quick_target_transitions(target: NleFormat) -> &'static [&'static str] {
    match target {
        NleFormat::DaVinciResolve => &[
            "Push",
            "Push (Motion Blur)",
            "Push Right (Motion Blur)",
            "Slide",
            "Slide (Motion Blur)",
            "Slide Right (Motion Blur)",
            "Edge Wipe",
            "Cross Dissolve",
            "Dip To Color Dissolve",
            "Smooth Cut",
            "Cross Fade +3DB",
            "Cross Fade 0DB",
        ],
        NleFormat::PremierePro => &[
            "Push",
            "Slide",
            "Wipe",
            "Cross Dissolve",
            "Dip to Black",
            "Morph Cut",
            "Constant Power",
            "Constant Gain",
        ],
        NleFormat::FinalCutPro => &["Push", "Slide", "Wipe", "Cross Dissolve", "Fade To Color"],
        _ => &["Cross Dissolve", "Push", "Slide", "Wipe"],
    }
}

pub(super) fn quick_target_effects(target: NleFormat) -> &'static [&'static str] {
    match target {
        NleFormat::DaVinciResolve => &[
            "Gaussian Blur",
            "Lens Blur",
            "Sharpen",
            "Stabilizer",
            "Voice Isolation",
            "Fairlight Track EQ",
        ],
        NleFormat::PremierePro => &[
            "Gaussian Blur",
            "Sharpen",
            "Warp Stabilizer",
            "Parametric Equalizer",
            "Enhance Speech",
        ],
        NleFormat::FinalCutPro => &[
            "Gaussian Blur",
            "Sharpen",
            "Stabilization",
            "Voice Isolation",
            "Channel EQ",
        ],
        _ => &["Gaussian Blur", "Sharpen", "Parametric EQ"],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    ConversionDefaults,
    EffectMappings,
    TransitionMappings,
    MediaRelinking,
    Plugins,
    Shortcuts,
}

impl SettingsSection {
    pub const ALL: &'static [(Self, &'static str, &'static str, IconName)] = &[
        (
            Self::General,
            "General",
            "Appearance, target format, and workflow preferences",
            IconName::Settings2,
        ),
        (
            Self::ConversionDefaults,
            "Conversion Defaults",
            "Default checkboxes applied when opening projects",
            IconName::LayoutDashboard,
        ),
        (
            Self::EffectMappings,
            "Effect Mappings",
            "Custom default mappings for video and audio effects across NLEs",
            IconName::Settings,
        ),
        (
            Self::TransitionMappings,
            "Transition Mappings",
            "Custom default mappings for video and audio transitions across NLEs",
            IconName::RotateCw,
        ),
        (
            Self::MediaRelinking,
            "Media Relinking",
            "Default drive or folder prefix rewrites across workstations",
            IconName::HardDrive,
        ),
        (
            Self::Plugins,
            "Installed Plugins",
            "Locally detected third-party plugins for direct cross-NLE attachment",
            IconName::Cpu,
        ),
        (
            Self::Shortcuts,
            "Keyboard Shortcuts",
            "All keyboard bindings and application menu commands",
            IconName::SquareTerminal,
        ),
    ];

    pub fn title(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(s, _, _, _)| *s == self)
            .map(|(_, t, _, _)| *t)
            .unwrap_or("Settings")
    }

    pub fn subtitle(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(s, _, _, _)| *s == self)
            .map(|(_, _, d, _)| *d)
            .unwrap_or("")
    }
}

#[derive(Clone, Debug)]
pub enum SettingsViewEvent {
    Changed,
    ApplyDefaultsToProject,
    PluginsRescanned(Vec<CrossNlePluginSummary>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TargetOption {
    pub(super) format: NleFormat,
    pub(super) label: &'static str,
}

impl SelectItem for TargetOption {
    type Value = NleFormat;

    fn title(&self) -> SharedString {
        SharedString::from(self.label)
    }

    fn value(&self) -> &Self::Value {
        &self.format
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PolicyOption {
    pub(super) policy: DefaultEffectPolicy,
    pub(super) label: &'static str,
}

impl SelectItem for PolicyOption {
    type Value = DefaultEffectPolicy;

    fn title(&self) -> SharedString {
        SharedString::from(self.label)
    }

    fn value(&self) -> &Self::Value {
        &self.policy
    }
}

#[derive(Clone)]
pub(super) struct FcpNoteMappingOption {
    pub(super) mapping: FcpNoteMapping,
    pub(super) label: &'static str,
}

impl SelectItem for FcpNoteMappingOption {
    type Value = FcpNoteMapping;

    fn title(&self) -> SharedString {
        SharedString::from(self.label)
    }

    fn value(&self) -> &Self::Value {
        &self.mapping
    }
}

pub(super) fn target_options() -> Vec<TargetOption> {
    SUPPORTED_TARGETS
        .iter()
        .map(|&(format, label)| TargetOption { format, label })
        .collect()
}

pub(super) fn policy_options() -> Vec<PolicyOption> {
    DefaultEffectPolicy::ALL
        .iter()
        .map(|&(policy, label)| PolicyOption { policy, label })
        .collect()
}

pub(super) fn fcp_note_mapping_options() -> Vec<FcpNoteMappingOption> {
    [
        FcpNoteMapping::Description,
        FcpNoteMapping::Comments,
        FcpNoteMapping::LogNote,
        FcpNoteMapping::Combine,
    ]
    .into_iter()
    .map(|mapping| FcpNoteMappingOption {
        mapping,
        label: mapping.display_name(),
    })
    .collect()
}
