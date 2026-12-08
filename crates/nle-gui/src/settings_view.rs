use crate::about::open_about_window;
use crate::actions::{DismissOverlay, SHORTCUT_CATALOG};
use crate::assets;
use crate::backend::SUPPORTED_TARGETS;
use crate::settings::{AppSettings, AppSettingsGlobal, DefaultEffectPolicy};
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Icon, IconName, IndexPath, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveUp},
        kbd::Kbd,
        scroll::ScrollableElement as _,
        select::{Select, SelectEvent, SelectItem, SelectState},
        switch::Switch,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::{EffectCategory, FcpNoteMapping, NleFormat};
use nle_effects::{
    CrossNlePluginSummary, CustomMappingRule, InstalledPluginRegistry, KnownNleItem, MappingAction,
    builtin_effect_catalog_ref, known_items_for_nle,
};
use std::sync::atomic::{AtomicU64, Ordering};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

static RULE_ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_rule_id() -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = RULE_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("rule-{ts}-{seq}")
}

fn resolve_target_effect_id(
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

fn target_input_value_for_rule(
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
enum CustomActionKind {
    MapToEquivalent,
    PlaceMarkerOnly,
    Skip,
}

const MAPPING_SOURCE_NLES: &[(NleFormat, &str)] = &[
    (NleFormat::PremierePro, "Adobe Premiere Pro"),
    (NleFormat::DaVinciResolve, "DaVinci Resolve"),
    (NleFormat::FinalCutPro, "Final Cut Pro"),
    (NleFormat::AvidMediaComposer, "Avid Media Composer"),
    (NleFormat::CapCut, "CapCut"),
    (NleFormat::Kdenlive, "Kdenlive"),
    (NleFormat::FilmCraft, "FilmCraft"),
    (NleFormat::OpenShot, "OpenShot"),
];

const MAPPING_TARGET_NLES: &[(NleFormat, &str)] = &[
    (NleFormat::DaVinciResolve, "DaVinci Resolve"),
    (NleFormat::PremierePro, "Adobe Premiere Pro"),
    (NleFormat::FinalCutPro, "Final Cut Pro"),
];

fn quick_target_transitions(target: NleFormat) -> &'static [&'static str] {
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

fn quick_target_effects(target: NleFormat) -> &'static [&'static str] {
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
    const ALL: &'static [(Self, &'static str, &'static str, IconName)] = &[
        (
            Self::General,
            "General",
            "Target format, workflow behavior, and UI preferences",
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
            IconName::Settings,
        ),
        (
            Self::Shortcuts,
            "Keyboard Shortcuts",
            "All keyboard bindings and application menu commands",
            IconName::SquareTerminal,
        ),
    ];

    fn title(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(s, _, _, _)| *s == self)
            .map(|(_, t, _, _)| *t)
            .unwrap_or("Settings")
    }

    fn subtitle(self) -> &'static str {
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
    BackToConverter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TargetOption {
    format: NleFormat,
    label: &'static str,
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
struct PolicyOption {
    policy: DefaultEffectPolicy,
    label: &'static str,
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
struct FcpNoteMappingOption {
    mapping: FcpNoteMapping,
    label: &'static str,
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

fn target_options() -> Vec<TargetOption> {
    SUPPORTED_TARGETS
        .iter()
        .map(|&(format, label)| TargetOption { format, label })
        .collect()
}

fn policy_options() -> Vec<PolicyOption> {
    DefaultEffectPolicy::ALL
        .iter()
        .map(|&(policy, label)| PolicyOption { policy, label })
        .collect()
}

fn fcp_note_mapping_options() -> Vec<FcpNoteMappingOption> {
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

pub struct SettingsView {
    active_section: SettingsSection,
    has_loaded_project: bool,
    save_feedback: Option<String>,
    save_error: Option<String>,
    dirty_settings: bool,

    // Installed Plugins state
    plugins_scanning: bool,
    show_all_plugins: bool,
    all_plugins: Option<Vec<CrossNlePluginSummary>>,
    total_plugin_installations: usize,
    save_seq: u64,

    default_target_select: Entity<SelectState<Vec<TargetOption>>>,
    default_policy_select: Entity<SelectState<Vec<PolicyOption>>>,
    fcp_note_mapping_select: Entity<SelectState<Vec<FcpNoteMappingOption>>>,
    relink_from_input: Entity<InputState>,
    relink_to_input: Entity<InputState>,

    // Custom Effect & Transition Mapping builder state
    map_source_nle: NleFormat,
    map_target_nle: NleFormat,
    map_action_kind: CustomActionKind,
    map_add_marker: bool,
    map_source_select: Entity<SelectState<Vec<TargetOption>>>,
    map_target_select: Entity<SelectState<Vec<TargetOption>>>,
    map_source_input: Entity<InputState>,
    map_target_input: Entity<InputState>,
    map_note_input: Entity<InputState>,
    map_catalog_search_input: Entity<InputState>,
    map_source_suggest_idx: usize,
    map_source_suggest_dismissed: bool,
    map_target_suggest_idx: usize,
    map_target_suggest_dismissed: bool,

    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsViewEvent> for SettingsView {}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = cx.global::<AppSettingsGlobal>().0.clone();

        let target_items = target_options();
        let target_row = target_items
            .iter()
            .position(|o| o.format == initial.default_target_format)
            .unwrap_or(0);
        let default_target_select = cx.new(|cx| {
            SelectState::new(
                target_items,
                Some(IndexPath::default().row(target_row)),
                window,
                cx,
            )
        });

        let policy_items = policy_options();
        let policy_row = policy_items
            .iter()
            .position(|o| o.policy == initial.default_effect_policy)
            .unwrap_or(0);
        let default_policy_select = cx.new(|cx| {
            SelectState::new(
                policy_items,
                Some(IndexPath::default().row(policy_row)),
                window,
                cx,
            )
        });

        let fcp_note_items = fcp_note_mapping_options();
        let fcp_note_row = fcp_note_items
            .iter()
            .position(|o| o.mapping == initial.default_fcp_note_mapping)
            .unwrap_or(0);
        let fcp_note_mapping_select = cx.new(|cx| {
            SelectState::new(
                fcp_note_items,
                Some(IndexPath::default().row(fcp_note_row)),
                window,
                cx,
            )
        });

        let relink_from_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("From prefix (e.g. D:\\Media or /Media)")
                .default_value(initial.default_relink_from.clone())
        });
        let relink_to_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("To prefix (e.g. /Volumes/RAID/Media)")
                .default_value(initial.default_relink_to.clone())
        });

        let map_source_items: Vec<TargetOption> = MAPPING_SOURCE_NLES
            .iter()
            .map(|&(format, label)| TargetOption { format, label })
            .collect();
        let map_source_select = cx.new(|cx| {
            SelectState::new(
                map_source_items,
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let map_target_items: Vec<TargetOption> = MAPPING_TARGET_NLES
            .iter()
            .map(|&(format, label)| TargetOption { format, label })
            .collect();
        let map_target_select = cx.new(|cx| {
            SelectState::new(
                map_target_items,
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let map_source_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Source name or match name (e.g. Whip or AE.Impact_Whip)")
        });
        let map_target_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Target transition or effect (e.g. Push, Slide, Smooth Cut)")
        });
        let map_note_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional reminder note (e.g. Enable Motion Blur in Inspector)")
        });
        let map_catalog_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search known transitions or effects (e.g. whip, blur, wipe, eq)...")
        });
        let map_search_sub = cx.subscribe_in(
            &map_catalog_search_input,
            window,
            |_this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        let map_source_input_sub = cx.subscribe_in(
            &map_source_input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    this.map_source_suggest_idx = 0;
                    this.map_source_suggest_dismissed = false;
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.map_source_suggest_dismissed = false;
                    cx.notify();
                }
                _ => {}
            },
        );
        let map_target_input_sub = cx.subscribe_in(
            &map_target_input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    this.map_target_suggest_idx = 0;
                    this.map_target_suggest_dismissed = false;
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.map_target_suggest_dismissed = false;
                    cx.notify();
                }
                _ => {}
            },
        );

        let map_source_sub = cx.subscribe_in(
            &map_source_select,
            window,
            |this, _, event: &SelectEvent<Vec<TargetOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(fmt)) = event {
                    this.map_source_nle = *fmt;
                    cx.notify();
                }
            },
        );
        let map_target_sub = cx.subscribe_in(
            &map_target_select,
            window,
            |this, _, event: &SelectEvent<Vec<TargetOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(fmt)) = event {
                    this.map_target_nle = *fmt;
                    cx.notify();
                }
            },
        );

        let target_sub = cx.subscribe_in(
            &default_target_select,
            window,
            |this, _, event: &SelectEvent<Vec<TargetOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(fmt)) = event {
                    this.mutate_settings(cx, |s| s.default_target_format = *fmt);
                }
            },
        );

        let policy_sub = cx.subscribe_in(
            &default_policy_select,
            window,
            |this, _, event: &SelectEvent<Vec<PolicyOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(policy)) = event {
                    this.mutate_settings(cx, |s| s.default_effect_policy = *policy);
                }
            },
        );

        let fcp_note_sub = cx.subscribe_in(
            &fcp_note_mapping_select,
            window,
            |this, _, event: &SelectEvent<Vec<FcpNoteMappingOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(mapping)) = event {
                    this.mutate_settings(cx, |s| s.default_fcp_note_mapping = *mapping);
                }
            },
        );

        let from_sub = cx.subscribe_in(
            &relink_from_input,
            window,
            |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let val = input.read(cx).value().to_string();
                    this.mutate_settings_in_memory(cx, |s| s.default_relink_from = val);
                }
                InputEvent::Blur => {
                    let val = input.read(cx).value().to_string();
                    this.mutate_settings(cx, |s| s.default_relink_from = val);
                }
                _ => {}
            },
        );

        let to_sub = cx.subscribe_in(
            &relink_to_input,
            window,
            |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let val = input.read(cx).value().to_string();
                    this.mutate_settings_in_memory(cx, |s| s.default_relink_to = val);
                }
                InputEvent::Blur => {
                    let val = input.read(cx).value().to_string();
                    this.mutate_settings(cx, |s| s.default_relink_to = val);
                }
                _ => {}
            },
        );

        Self {
            active_section: SettingsSection::General,
            has_loaded_project: false,
            save_feedback: None,
            save_error: None,
            dirty_settings: false,
            plugins_scanning: false,
            show_all_plugins: false,
            all_plugins: None,
            total_plugin_installations: 0,
            save_seq: 0,
            default_target_select,
            default_policy_select,
            fcp_note_mapping_select,
            relink_from_input,
            relink_to_input,
            map_source_nle: NleFormat::PremierePro,
            map_target_nle: NleFormat::DaVinciResolve,
            map_action_kind: CustomActionKind::MapToEquivalent,
            map_add_marker: true,
            map_source_select,
            map_target_select,
            map_source_input,
            map_target_input,
            map_note_input,
            map_catalog_search_input,
            map_source_suggest_idx: 0,
            map_source_suggest_dismissed: false,
            map_target_suggest_idx: 0,
            map_target_suggest_dismissed: false,
            _subscriptions: vec![
                target_sub,
                policy_sub,
                fcp_note_sub,
                from_sub,
                to_sub,
                map_source_sub,
                map_target_sub,
                map_search_sub,
                map_source_input_sub,
                map_target_input_sub,
            ],
        }
    }

    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.flush_pending_settings(cx);
        self.active_section = section;
        self.save_feedback = None;
        if section == SettingsSection::Plugins && self.all_plugins.is_none() && !self.plugins_scanning
        {
            self.load_plugins_snapshot(false, cx);
        }
        cx.notify();
    }

    fn load_plugins_snapshot(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        if self.plugins_scanning {
            return;
        }
        self.plugins_scanning = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (all_groups, cross_groups, total_insts) = cx
                .background_executor()
                .spawn(async move {
                    let reg = if force_refresh {
                        InstalledPluginRegistry::refresh_system()
                    } else {
                        InstalledPluginRegistry::system()
                    };
                    let total = reg.plugins().len();
                    let all = reg.grouped_plugins(1);
                    let cross = reg.grouped_plugins(2);
                    (all, cross, total)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.plugins_scanning = false;
                this.all_plugins = Some(all_groups);
                this.total_plugin_installations = total_insts;
                if force_refresh {
                    this.save_feedback = Some(format!(
                        "Rescanned plugin folders ({} cross-NLE, {} total installations).",
                        cross_groups.len(),
                        total_insts
                    ));
                    cx.emit(SettingsViewEvent::PluginsRescanned(cross_groups));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_has_loaded_project(&mut self, has_loaded: bool, cx: &mut Context<Self>) {
        if self.has_loaded_project != has_loaded {
            self.has_loaded_project = has_loaded;
            cx.notify();
        }
    }

    fn mutate_settings_in_memory(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppSettings)) {
        let global = cx.global_mut::<AppSettingsGlobal>();
        f(&mut global.0);
        self.dirty_settings = true;
        cx.emit(SettingsViewEvent::Changed);
        cx.notify();
    }

    pub fn flush_pending_settings(&mut self, cx: &mut Context<Self>) {
        if !self.dirty_settings {
            return;
        }
        self.dirty_settings = false;
        let updated = cx.global::<AppSettingsGlobal>().0.clone();
        self.save_settings_async(updated, cx);
    }

    pub fn enqueue_pending_settings_sync(&mut self, cx: &mut Context<Self>) {
        if !self.dirty_settings {
            return;
        }
        self.dirty_settings = false;
        let updated = cx.global::<AppSettingsGlobal>().0.clone();
        crate::settings::enqueue_settings_save(updated);
    }

    fn save_settings_async(&mut self, updated: AppSettings, cx: &mut Context<Self>) {
        self.save_seq = self.save_seq.wrapping_add(1);
        let seq = self.save_seq;
        crate::settings::enqueue_settings_save(updated);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { crate::settings::flush_queued_settings_save() })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.save_seq != seq {
                    return;
                }
                match res {
                    Ok(_) => this.save_error = None,
                    Err(err) => {
                        this.save_error = Some(format!("Failed to save settings: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn mutate_settings(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppSettings)) {
        let updated = {
            let global = cx.global_mut::<AppSettingsGlobal>();
            f(&mut global.0);
            global.0.clone()
        };
        self.dirty_settings = false;
        self.save_settings_async(updated, cx);
        cx.emit(SettingsViewEvent::Changed);
        cx.notify();
    }

    fn reset_all_to_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = AppSettings::default();
        self.default_target_select.update(cx, |state, cx| {
            state.set_selected_value(&defaults.default_target_format, window, cx);
        });
        self.default_policy_select.update(cx, |state, cx| {
            state.set_selected_value(&defaults.default_effect_policy, window, cx);
        });
        self.fcp_note_mapping_select.update(cx, |state, cx| {
            state.set_selected_value(&defaults.default_fcp_note_mapping, window, cx);
        });
        self.relink_from_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });
        self.relink_to_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });

        self.mutate_settings(cx, |s| {
            let recent_projects = std::mem::take(&mut s.recent_projects);
            let last_directory = s.last_directory.take();
            *s = defaults;
            s.recent_projects = recent_projects;
            s.last_directory = last_directory;
        });
        self.save_feedback = Some("Restored all settings to their defaults.".to_string());
        cx.notify();
    }

    fn render_setting_row(
        &self,
        title: &'static str,
        description: &'static str,
        control: impl IntoElement,
    ) -> Div {
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme::color_alpha(0xffffff, 0.05))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(description),
                    ),
            )
            .child(div().flex_shrink_0().child(control))
    }

    fn render_card(&self, title: impl Into<SharedString>, subtitle: Option<&'static str>) -> Div {
        v_flex()
            .w_full()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .rounded(px(12.))
            .px(px(20.))
            .py(px(16.))
            .gap(px(4.))
            .child(
                v_flex()
                    .pb(px(6.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child(title.into()),
                    )
                    .when_some(subtitle, |col, sub| {
                        col.child(div().text_xs().text_color(rgb(theme::MUTED)).child(sub))
                    }),
            )
    }

    fn render_general_section(&self, settings: &AppSettings, cx: &mut Context<Self>) -> Div {
        let mono = cx.theme().mono_font_family.clone();
        let config_path_display = AppSettings::settings_path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Unavailable".to_string());
        let config_path_reveal = AppSettings::settings_path();

        v_flex()
            .w_full()
            .gap(px(16.))
            .child(
                self.render_card(
                    "Workflow & Output",
                    Some("Control default conversion targets and post-export behavior."),
                )
                .child(self.render_setting_row(
                    "Default Target Format",
                    "Selected automatically on launch and when loading new projects (if different from source).",
                    div()
                        .w(px(290.))
                        .child(Select::new(&self.default_target_select)),
                ))
                .child(self.render_setting_row(
                    "Default Effect Mapping Policy",
                    "Initial action assigned to detected effects whenever a new project is opened.",
                    div()
                        .w(px(290.))
                        .child(Select::new(&self.default_policy_select)),
                ))
                .child(self.render_setting_row(
                    "Auto-Reveal Output After Conversion",
                    "Automatically reveal the exported project file in Finder / File Explorer when conversion finishes.",
                    Switch::new("set-auto-reveal")
                        .checked(settings.auto_reveal_output)
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            let val = *checked;
                            this.mutate_settings(cx, |s| s.auto_reveal_output = val);
                        })),
                ))
                .child(self.render_setting_row(
                    "Remember Last Used Folder",
                    "Open file and save dialogs in your most recently used project directory.",
                    Switch::new("set-remember-dir")
                        .checked(settings.remember_last_directory)
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            let val = *checked;
                            this.mutate_settings(cx, |s| s.remember_last_directory = val);
                        })),
                )),
            )
            .child(
                self.render_card(
                    "Interface",
                    Some("Visual cues and keyboard discoverability."),
                )
                .child(self.render_setting_row(
                    "Show Keyboard Shortcut Hints",
                    "Display compact shortcut keycaps next to primary toolbar and workspace actions.",
                    Switch::new("set-shortcut-hints")
                        .checked(settings.show_shortcut_hints)
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            let val = *checked;
                            this.mutate_settings(cx, |s| s.show_shortcut_hints = val);
                        })),
                )),
            )
            .child(
                self.render_card(
                    "Configuration File",
                    Some("Settings are saved automatically in JSON format on your machine."),
                )
                .child(
                    h_flex()
                        .w_full()
                        .pt(px(8.))
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(8.))
                                .bg(rgb(theme::BG))
                                .border_1()
                                .border_color(rgb(theme::BORDER))
                                .font_family(mono)
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(config_path_display),
                        )
                        .when_some(config_path_reveal, |row, path| {
                            row.child(
                                Button::new("settings-reveal-config")
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label("Reveal")
                                    .on_click(move |_, _, cx| {
                                        if path.exists() {
                                            cx.reveal_path(&path);
                                        } else if let Some(parent) = path.parent() {
                                            let _ = std::fs::create_dir_all(parent);
                                            cx.reveal_path(parent);
                                        }
                                    }),
                            )
                        }),
                ),
            )
    }

    fn render_conversion_defaults_section(
        &self,
        settings: &AppSettings,
        cx: &mut Context<Self>,
    ) -> Div {
        v_flex().w_full().gap(px(16.)).child(
            self.render_card(
                "Default Conversion Options",
                Some(
                    "These options pre-configure the Conversion Options panel at startup. You can still toggle them per project.",
                ),
            )
            .child(self.render_setting_row(
                "Preserve Nested Project Bins",
                "Recreate Media Pool folders and bin hierarchy in the target project.",
                Switch::new("set-def-bins")
                    .checked(settings.default_include_bins)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_include_bins = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Preserve Unplaced Project Bin Media",
                "Keep media pool assets that are not currently placed on a sequence timeline.",
                Switch::new("set-def-unused-media")
                    .checked(settings.default_include_unused_media)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_include_unused_media = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Translate Color Grades",
                "Convert Lumetri Basic + Color Wheels grades to/from DaVinci Resolve Primaries.",
                Switch::new("set-def-lumetri")
                    .checked(settings.default_include_lumetri)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_include_lumetri = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Preserve Sequence Timeline Markers",
                "Carry over sequence and clip markers with color, name, and comment metadata.",
                Switch::new("set-def-markers")
                    .checked(settings.default_include_markers)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_include_markers = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Preserve Clip Label Colors",
                "Map clip label colors between Premiere Pro, DaVinci Resolve, and Final Cut Pro.",
                Switch::new("set-def-colors")
                    .checked(settings.default_include_clip_colors)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_include_clip_colors = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Inject Effect Review Markers",
                "Add color-coded timeline markers noting original parameters for mapped or unmapped effects.",
                Switch::new("set-def-fx-markers")
                    .checked(settings.default_inject_fx_markers)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_inject_fx_markers = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Flatten Nested, Compound & Multicam Clips",
                "Resolve nested sequences and multicam cuts down to underlying source media clips.",
                Switch::new("set-def-flatten")
                    .checked(settings.default_flatten_nested)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_flatten_nested = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Extract Embedded .otioz Bundle Media",
                "Unpack media embedded inside .otioz bundles next to the converted project and link to it.",
                Switch::new("set-def-extract-otioz")
                    .checked(settings.default_extract_bundle_media)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.default_extract_bundle_media = val);
                    })),
            ))
            .child(self.render_setting_row(
                "Final Cut Pro Notes Mapping",
                "Choose which editorial logging field maps to/from Final Cut Pro's single editable Notes field.",
                div()
                    .w(px(290.))
                    .child(Select::new(&self.fcp_note_mapping_select)),
            )),
        )
    }

    fn on_add_custom_mapping_rule(
        &mut self,
        is_transition: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind_word = if is_transition { "transition" } else { "effect" };
        let source_pattern = self.map_source_input.read(cx).value().trim().to_string();
        if source_pattern.is_empty() {
            self.save_error = Some(if is_transition {
                "Enter a source transition name (e.g. Whip or AE.Impact_Whip).".to_string()
            } else {
                "Enter a source effect name (e.g. Essential Sound or AE.ADBE Tint).".to_string()
            });
            cx.notify();
            return;
        }
        let target_raw = self.map_target_input.read(cx).value().trim().to_string();
        let note = self.map_note_input.read(cx).value().trim().to_string();
        let action = match self.map_action_kind {
            CustomActionKind::MapToEquivalent => {
                if target_raw.is_empty() {
                    self.save_error = Some(format!(
                        "Enter a target {kind_word} equivalent name or choose Marker Only / Skip."
                    ));
                    cx.notify();
                    return;
                }
                let (resolved_id, base_display) =
                    resolve_target_effect_id(self.map_target_nle, is_transition, &target_raw);
                let display_name = if note.is_empty() {
                    base_display
                } else {
                    format!("{base_display} ({note})")
                };
                MappingAction::MapToEquivalent {
                    target_effect_id: resolved_id,
                    target_display_name: display_name,
                    add_review_marker: self.map_add_marker,
                }
            }
            CustomActionKind::PlaceMarkerOnly => MappingAction::PlaceMarkerOnly,
            CustomActionKind::Skip => MappingAction::Skip,
        };

        let rule = CustomMappingRule {
            id: next_rule_id(),
            source_nle: self.map_source_nle,
            target_nle: self.map_target_nle,
            is_transition,
            source_pattern: source_pattern.clone(),
            action,
            note,
        };
        self.save_error = None;
        self.mutate_settings(cx, |s| s.upsert_custom_mapping_rule(rule));
        self.map_source_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.map_target_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.map_note_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.save_feedback = Some(format!(
            "Saved default {kind_word} mapping for '{source_pattern}' ({} → {}).",
            self.map_source_nle.display_name(),
            self.map_target_nle.display_name(),
        ));
        cx.notify();
    }

    fn compute_source_suggestions(
        &self,
        all_known: &[KnownNleItem],
        cx: &App,
    ) -> Vec<KnownNleItem> {
        if self.map_source_suggest_dismissed {
            return Vec::new();
        }
        let source_typed = self
            .map_source_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let source_exact = !source_typed.is_empty()
            && all_known.iter().any(|item| {
                item.display_name.eq_ignore_ascii_case(&source_typed)
                    || item.match_pattern.eq_ignore_ascii_case(&source_typed)
            });
        if source_typed.is_empty() || source_exact {
            return Vec::new();
        }
        all_known
            .iter()
            .filter(|item| {
                item.display_name.to_ascii_lowercase().contains(&source_typed)
                    || item.match_pattern.to_ascii_lowercase().contains(&source_typed)
                    || item.kind_label.to_ascii_lowercase().contains(&source_typed)
            })
            .take(6)
            .cloned()
            .collect()
    }

    fn compute_target_suggestions(
        &self,
        is_transition: bool,
        cx: &App,
    ) -> Vec<(String, String)> {
        if self.map_target_suggest_dismissed {
            return Vec::new();
        }
        let quick_targets = if is_transition {
            quick_target_transitions(self.map_target_nle)
        } else {
            quick_target_effects(self.map_target_nle)
        };
        let mut target_catalog_names: Vec<(String, String)> = Vec::new();
        let mut seen_targets: std::collections::HashSet<String> = std::collections::HashSet::new();
        for &qt in quick_targets {
            if seen_targets.insert(qt.to_ascii_lowercase()) {
                target_catalog_names.push((
                    qt.to_string(),
                    if is_transition {
                        "Quick Pick".to_string()
                    } else {
                        "Common".to_string()
                    },
                ));
            }
        }
        for item in known_items_for_nle(self.map_target_nle, self.map_target_nle, is_transition) {
            if seen_targets.insert(item.display_name.to_ascii_lowercase()) {
                target_catalog_names.push((item.display_name, item.kind_label));
            }
        }
        let target_typed = self
            .map_target_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let target_exact = !target_typed.is_empty()
            && target_catalog_names
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(&target_typed));
        if target_typed.is_empty() || target_exact {
            return Vec::new();
        }
        target_catalog_names
            .into_iter()
            .filter(|(name, kind)| {
                name.to_ascii_lowercase().contains(&target_typed)
                    || kind.to_ascii_lowercase().contains(&target_typed)
            })
            .take(6)
            .collect()
    }

    fn apply_source_suggestion(
        &mut self,
        item: &KnownNleItem,
        is_transition: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing_rule = cx
            .global::<AppSettingsGlobal>()
            .0
            .custom_mapping_rules
            .iter()
            .rev()
            .find(|r| {
                r.source_nle == self.map_source_nle
                    && r.target_nle == self.map_target_nle
                    && r.is_transition == is_transition
                    && r.matches_group(&item.match_pattern, &item.match_pattern, &item.display_name)
            })
            .cloned();
        let val = if let Some(rule) = existing_rule.as_ref() {
            rule.source_pattern.clone()
        } else if !item.match_pattern.trim().is_empty() {
            item.match_pattern.clone()
        } else {
            item.display_name.clone()
        };
        self.map_source_input.update(cx, |inp, cx| {
            inp.set_value(val, window, cx);
        });
        if let Some(rule) = existing_rule {
            match rule.action {
                MappingAction::MapToEquivalent {
                    target_effect_id,
                    target_display_name,
                    add_review_marker,
                } => {
                    self.map_action_kind = CustomActionKind::MapToEquivalent;
                    self.map_add_marker = add_review_marker;
                    let tgt = target_input_value_for_rule(
                        &target_effect_id,
                        &target_display_name,
                        &rule.note,
                    );
                    self.map_target_input.update(cx, |inp, cx| {
                        inp.set_value(tgt, window, cx);
                    });
                }
                MappingAction::PlaceMarkerOnly => {
                    self.map_action_kind = CustomActionKind::PlaceMarkerOnly;
                }
                MappingAction::Skip => {
                    self.map_action_kind = CustomActionKind::Skip;
                }
                MappingAction::NativeConvert => {}
            }
            self.map_note_input.update(cx, |inp, cx| {
                inp.set_value(rule.note, window, cx);
            });
        }
        self.map_source_suggest_idx = 0;
        self.map_source_suggest_dismissed = true;
        self.save_error = None;
        cx.notify();
    }

    fn apply_target_suggestion(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.map_target_input.update(cx, |inp, cx| {
            inp.set_value(name, window, cx);
        });
        self.map_target_suggest_idx = 0;
        self.map_target_suggest_dismissed = true;
        cx.notify();
    }

    fn render_mappings_section(
        &self,
        settings: &AppSettings,
        is_transition: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_map_to = self.map_action_kind == CustomActionKind::MapToEquivalent;
        let quick_targets = if is_transition {
            quick_target_transitions(self.map_target_nle)
        } else {
            quick_target_effects(self.map_target_nle)
        };
        let (card_title, card_desc, source_label, target_kind_label, saved_title, empty_label) =
            if is_transition {
                (
                    "Add Default Transition Mapping",
                    "Map NLE-specific transitions automatically across conversions — e.g. Premiere \"Whip\" → Resolve \"Push\" with a reminder to enable Motion Blur.",
                    "Source Transition Name or Match Name (e.g. Whip, AE.Impact_Whip, Zoom Blur)",
                    "Transition",
                    "Saved Default Transition Mappings",
                    "No custom transition mappings yet.",
                )
            } else {
                (
                    "Add Default Effect Mapping",
                    "Override built-in effect mappings or define defaults for app-exclusive effects and plugins across conversions.",
                    "Source Effect Name or Match Name (e.g. Essential Sound, AE.ADBE Tint)",
                    "Effect",
                    "Saved Default Effect Mappings",
                    "No custom effect mappings yet.",
                )
            };

        let mono = cx.theme().mono_font_family.clone();
        let all_known = known_items_for_nle(self.map_source_nle, self.map_target_nle, is_transition);
        let source_suggestions = self.compute_source_suggestions(&all_known, cx);
        let source_active_idx = if source_suggestions.is_empty() {
            0
        } else {
            self.map_source_suggest_idx.min(source_suggestions.len() - 1)
        };
        let target_suggestions = self.compute_target_suggestions(is_transition, cx);
        let target_active_idx = if target_suggestions.is_empty() {
            0
        } else {
            self.map_target_suggest_idx.min(target_suggestions.len() - 1)
        };

        let builder_card = self
            .render_card(card_title, Some(card_desc))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(12.))
                    .pt(px(4.))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(150.))
                                    .child(Select::new(&self.map_source_select).small()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::MUTED))
                                    .child("→"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(150.))
                                    .child(Select::new(&self.map_target_select).small()),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::MUTED))
                                    .child(source_label),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .capture_action(cx.listener(
                                        move |this, _: &MoveDown, _, cx| {
                                            let known = known_items_for_nle(
                                                this.map_source_nle,
                                                this.map_target_nle,
                                                is_transition,
                                            );
                                            let suggestions =
                                                this.compute_source_suggestions(&known, cx);
                                            if suggestions.is_empty() {
                                                return;
                                            }
                                            this.map_source_suggest_idx =
                                                (this.map_source_suggest_idx + 1)
                                                    % suggestions.len();
                                            cx.stop_propagation();
                                            cx.notify();
                                        },
                                    ))
                                    .capture_action(cx.listener(move |this, _: &MoveUp, _, cx| {
                                        let known = known_items_for_nle(
                                            this.map_source_nle,
                                            this.map_target_nle,
                                            is_transition,
                                        );
                                        let suggestions =
                                            this.compute_source_suggestions(&known, cx);
                                        if suggestions.is_empty() {
                                            return;
                                        }
                                        this.map_source_suggest_idx =
                                            if this.map_source_suggest_idx == 0 {
                                                suggestions.len() - 1
                                            } else {
                                                this.map_source_suggest_idx - 1
                                            };
                                        cx.stop_propagation();
                                        cx.notify();
                                    }))
                                    .capture_action(cx.listener(
                                        move |this, _: &Enter, window, cx| {
                                            let known = known_items_for_nle(
                                                this.map_source_nle,
                                                this.map_target_nle,
                                                is_transition,
                                            );
                                            let suggestions =
                                                this.compute_source_suggestions(&known, cx);
                                            if suggestions.is_empty() {
                                                return;
                                            }
                                            let idx = this
                                                .map_source_suggest_idx
                                                .min(suggestions.len() - 1);
                                            let picked = suggestions[idx].clone();
                                            this.apply_source_suggestion(
                                                &picked,
                                                is_transition,
                                                window,
                                                cx,
                                            );
                                            cx.stop_propagation();
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        move |this, _: &Escape, _, cx| {
                                            let known = known_items_for_nle(
                                                this.map_source_nle,
                                                this.map_target_nle,
                                                is_transition,
                                            );
                                            if this
                                                .compute_source_suggestions(&known, cx)
                                                .is_empty()
                                            {
                                                return;
                                            }
                                            this.map_source_suggest_dismissed = true;
                                            cx.stop_propagation();
                                            cx.notify();
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        move |this, _: &DismissOverlay, _, cx| {
                                            let known = known_items_for_nle(
                                                this.map_source_nle,
                                                this.map_target_nle,
                                                is_transition,
                                            );
                                            if this
                                                .compute_source_suggestions(&known, cx)
                                                .is_empty()
                                            {
                                                return;
                                            }
                                            this.map_source_suggest_dismissed = true;
                                            cx.stop_propagation();
                                            cx.notify();
                                        },
                                    ))
                                    .child(Input::new(&self.map_source_input)),
                            )
                            .when(!source_suggestions.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .rounded(px(8.))
                                        .bg(rgb(theme::SURFACE_2))
                                        .border_1()
                                        .border_color(theme::color_alpha(theme::ACCENT, 0.45))
                                        .overflow_hidden()
                                        .children(source_suggestions.into_iter().enumerate().map(
                                            |(i, item)| {
                                                let is_hi = i == source_active_idx;
                                                let picked_item = item.clone();
                                                let show_pat = !item
                                                    .match_pattern
                                                    .eq_ignore_ascii_case(&item.display_name);
                                                let badge_text = item
                                                    .builtin_target
                                                    .as_ref()
                                                    .map(|b| format!("Built-in → {b}"))
                                                    .unwrap_or_else(|| "Unmapped".to_string());
                                                let badge_tone = if item.builtin_target.is_some() {
                                                    PillTone::Neutral
                                                } else {
                                                    PillTone::Amber
                                                };
                                                h_flex()
                                                    .id(("src-suggest", i))
                                                    .w_full()
                                                    .px(px(10.))
                                                    .py(px(6.))
                                                    .gap(px(8.))
                                                    .items_center()
                                                    .justify_between()
                                                    .cursor_pointer()
                                                    .when(i > 0, |row| {
                                                        row.border_t_1()
                                                            .border_color(rgb(theme::BORDER))
                                                    })
                                                    .when(is_hi, |row| {
                                                        row.bg(theme::color_alpha(
                                                            theme::ACCENT,
                                                            0.22,
                                                        ))
                                                    })
                                                    .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.apply_source_suggestion(
                                                                &picked_item,
                                                                is_transition,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        h_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(if is_hi {
                                                                        FontWeight::SEMIBOLD
                                                                    } else {
                                                                        FontWeight::MEDIUM
                                                                    })
                                                                    .text_color(rgb(theme::TEXT))
                                                                    .child(
                                                                        item.display_name.clone(),
                                                                    ),
                                                            )
                                                            .when(show_pat, |row| {
                                                                row.child(
                                                                    div()
                                                                        .font_family(mono.clone())
                                                                        .text_size(px(10.5))
                                                                        .text_color(rgb(
                                                                            theme::MUTED,
                                                                        ))
                                                                        .truncate()
                                                                        .child(
                                                                            item.match_pattern
                                                                                .clone(),
                                                                        ),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .flex_shrink_0()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(theme::pill(
                                                                badge_text, badge_tone,
                                                            ))
                                                            .when(is_hi, |row| {
                                                                row.child(
                                                                    div()
                                                                        .text_size(px(10.5))
                                                                        .text_color(rgb(
                                                                            theme::ACCENT_TEXT,
                                                                        ))
                                                                        .child("↵"),
                                                                )
                                                            }),
                                                    )
                                            },
                                        )),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::MUTED))
                                    .child("Default Action:"),
                            )
                            .child(
                                Button::new("map-act-equiv")
                                    .small()
                                    .selected(
                                        self.map_action_kind == CustomActionKind::MapToEquivalent,
                                    )
                                    .label("Map to Target Equivalent")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.map_action_kind = CustomActionKind::MapToEquivalent;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("map-act-marker")
                                    .small()
                                    .selected(
                                        self.map_action_kind == CustomActionKind::PlaceMarkerOnly,
                                    )
                                    .label("Drop + Review Marker")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.map_action_kind = CustomActionKind::PlaceMarkerOnly;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("map-act-skip")
                                    .small()
                                    .selected(self.map_action_kind == CustomActionKind::Skip)
                                    .label("Skip")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.map_action_kind = CustomActionKind::Skip;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(is_map_to, |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::MUTED))
                                        .child(format!(
                                            "Target {} {target_kind_label} Name",
                                            self.map_target_nle.display_name()
                                        )),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .capture_action(cx.listener(
                                            move |this, _: &MoveDown, _, cx| {
                                                let suggestions = this
                                                    .compute_target_suggestions(is_transition, cx);
                                                if suggestions.is_empty() {
                                                    return;
                                                }
                                                this.map_target_suggest_idx =
                                                    (this.map_target_suggest_idx + 1)
                                                        % suggestions.len();
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ))
                                        .capture_action(cx.listener(
                                            move |this, _: &MoveUp, _, cx| {
                                                let suggestions = this
                                                    .compute_target_suggestions(is_transition, cx);
                                                if suggestions.is_empty() {
                                                    return;
                                                }
                                                this.map_target_suggest_idx =
                                                    if this.map_target_suggest_idx == 0 {
                                                        suggestions.len() - 1
                                                    } else {
                                                        this.map_target_suggest_idx - 1
                                                    };
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ))
                                        .capture_action(cx.listener(
                                            move |this, _: &Enter, window, cx| {
                                                let suggestions = this
                                                    .compute_target_suggestions(is_transition, cx);
                                                if suggestions.is_empty() {
                                                    return;
                                                }
                                                let idx = this
                                                    .map_target_suggest_idx
                                                    .min(suggestions.len() - 1);
                                                let picked = suggestions[idx].0.clone();
                                                this.apply_target_suggestion(picked, window, cx);
                                                cx.stop_propagation();
                                            },
                                        ))
                                        .capture_action(cx.listener(
                                            move |this, _: &Escape, _, cx| {
                                                if this
                                                    .compute_target_suggestions(is_transition, cx)
                                                    .is_empty()
                                                {
                                                    return;
                                                }
                                                this.map_target_suggest_dismissed = true;
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ))
                                        .capture_action(cx.listener(
                                            move |this, _: &DismissOverlay, _, cx| {
                                                if this
                                                    .compute_target_suggestions(is_transition, cx)
                                                    .is_empty()
                                                {
                                                    return;
                                                }
                                                this.map_target_suggest_dismissed = true;
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ))
                                        .child(Input::new(&self.map_target_input)),
                                )
                                .when(!target_suggestions.is_empty(), |box_el| {
                                    box_el.child(
                                        v_flex()
                                            .w_full()
                                            .rounded(px(8.))
                                            .bg(rgb(theme::SURFACE_2))
                                            .border_1()
                                            .border_color(theme::color_alpha(theme::ACCENT, 0.45))
                                            .overflow_hidden()
                                            .children(
                                                target_suggestions.into_iter().enumerate().map(
                                                    |(i, (name, kind))| {
                                                        let is_hi = i == target_active_idx;
                                                        let pick = name.clone();
                                                        h_flex()
                                                            .id(("tgt-suggest", i))
                                                            .w_full()
                                                            .px(px(10.))
                                                            .py(px(6.))
                                                            .gap(px(8.))
                                                            .items_center()
                                                            .justify_between()
                                                            .cursor_pointer()
                                                            .when(i > 0, |row| {
                                                                row.border_t_1().border_color(rgb(
                                                                    theme::BORDER,
                                                                ))
                                                            })
                                                            .when(is_hi, |row| {
                                                                row.bg(theme::color_alpha(
                                                                    theme::ACCENT,
                                                                    0.22,
                                                                ))
                                                            })
                                                            .hover(|s| {
                                                                s.bg(rgb(theme::SURFACE_HOVER))
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.apply_target_suggestion(
                                                                        pick.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(if is_hi {
                                                                        FontWeight::SEMIBOLD
                                                                    } else {
                                                                        FontWeight::MEDIUM
                                                                    })
                                                                    .text_color(rgb(theme::TEXT))
                                                                    .child(name),
                                                            )
                                                            .child(
                                                                h_flex()
                                                                    .flex_shrink_0()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .child(theme::pill(
                                                                        kind,
                                                                        PillTone::Neutral,
                                                                    ))
                                                                    .when(is_hi, |row| {
                                                                        row.child(
                                                                            div()
                                                                                .text_size(px(10.5))
                                                                                .text_color(rgb(
                                                                                    theme::ACCENT_TEXT,
                                                                                ))
                                                                                .child("↵"),
                                                                        )
                                                                    }),
                                                            )
                                                    },
                                                ),
                                            ),
                                    )
                                })
                                .when(!quick_targets.is_empty(), |box_el| {
                                    box_el.child(
                                        h_flex()
                                            .w_full()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(theme::MUTED))
                                                    .child("Quick pick:"),
                                            )
                                            .children(quick_targets.iter().enumerate().map(
                                                |(i, &preset)| {
                                                    Button::new(("quick-target", i))
                                                        .xsmall()
                                                        .label(preset)
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.apply_target_suggestion(
                                                                    preset.to_string(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                },
                                            )),
                                    )
                                }),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::MUTED))
                                        .child("Optional Reminder Note (included in review marker)"),
                                )
                                .child(Input::new(&self.map_note_input)),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::MUTED))
                                        .child("Place a purple review marker on the timeline when mapped"),
                                )
                                .child(
                                    Switch::new("map-add-marker")
                                        .checked(self.map_add_marker)
                                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                            this.map_add_marker = *checked;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .pt(px(2.))
                            .child(
                                Button::new("map-add-rule-btn")
                                    .primary()
                                    .small()
                                    .label(format!("Save Default {target_kind_label} Mapping"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.on_add_custom_mapping_rule(is_transition, window, cx);
                                    })),
                            ),
                    ),
            );

        let filtered_rules: Vec<&CustomMappingRule> = settings
            .custom_mapping_rules
            .iter()
            .filter(|r| r.is_transition == is_transition)
            .collect();

        // Searchable catalog of known transitions/effects for the chosen Source → Target NLE pair
        let search_query = self
            .map_catalog_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered_known: Vec<_> = all_known
            .iter()
            .filter(|item| {
                search_query.is_empty()
                    || item.display_name.to_ascii_lowercase().contains(&search_query)
                    || item.match_pattern.to_ascii_lowercase().contains(&search_query)
                    || item.kind_label.to_ascii_lowercase().contains(&search_query)
                    || item
                        .builtin_target
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(&search_query))
            })
            .collect();
        let catalog_count_label = if search_query.is_empty() {
            format!("{} known", all_known.len())
        } else {
            format!("{} of {} shown", filtered_known.len(), all_known.len())
        };
        let browse_title = format!(
            "Known {} {} ({})",
            self.map_source_nle.display_name(),
            if is_transition {
                "Transitions"
            } else {
                "Effects"
            },
            catalog_count_label
        );
        let browse_card = self
            .render_card(
                browse_title,
                Some(
                    "Search and click any item to populate the override form above (custom rules already saved appear in green).",
                ),
            )
            .child(Input::new(&self.map_catalog_search_input).small())
            .child(if filtered_known.is_empty() {
                div()
                    .w_full()
                    .py(px(14.))
                    .text_center()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("No known items match your search — you can still type any custom name or match name above.")
                    .into_any_element()
            } else {
                div()
                    .id(if is_transition {
                        "known-transitions-scroll"
                    } else {
                        "known-effects-scroll"
                    })
                    .w_full()
                    .max_h(px(260.))
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(6.))
                            .pr(px(8.))
                            .children(filtered_known.into_iter().enumerate().map(|(idx, item)| {
                                let existing_rule = settings.custom_mapping_rules.iter().rev().find(
                                    |r| {
                                        r.source_nle == self.map_source_nle
                                            && r.target_nle == self.map_target_nle
                                            && r.is_transition == is_transition
                                            && r.matches_group(
                                                &item.match_pattern,
                                                &item.match_pattern,
                                                &item.display_name,
                                            )
                                    },
                                );
                                let status_pill = if let Some(rule) = existing_rule {
                                    let lbl = match &rule.action {
                                        MappingAction::MapToEquivalent {
                                            target_display_name,
                                            ..
                                        } => format!("Override → {target_display_name}"),
                                        MappingAction::PlaceMarkerOnly => {
                                            "Override → Marker Only".to_string()
                                        }
                                        MappingAction::Skip => "Override → Skip".to_string(),
                                        MappingAction::NativeConvert => {
                                            "Override → Native".to_string()
                                        }
                                    };
                                    theme::pill(lbl, PillTone::Green)
                                } else if let Some(builtin) = &item.builtin_target {
                                    theme::pill(format!("Built-in → {builtin}"), PillTone::Neutral)
                                } else {
                                    theme::pill("Unmapped", PillTone::Amber)
                                };

                                let pick_name = item.display_name.clone();
                                let pick_pat = item.match_pattern.clone();
                                let existing_source_pattern =
                                    existing_rule.map(|r| r.source_pattern.clone());
                                let existing_action = existing_rule.map(|r| r.action.clone());
                                let existing_note =
                                    existing_rule.map(|r| r.note.clone()).unwrap_or_default();
                                let show_pattern = !item
                                    .match_pattern
                                    .eq_ignore_ascii_case(&item.display_name);

                                h_flex()
                                    .id(("known-catalog-item", idx))
                                    .w_full()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .rounded(px(8.))
                                    .bg(rgb(theme::SURFACE_2))
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .hover(|s| {
                                        s.border_color(rgb(theme::BORDER_STRONG))
                                            .bg(rgb(theme::SURFACE_HOVER))
                                    })
                                    .cursor_pointer()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let src_val = if let Some(pat) =
                                            existing_source_pattern.as_ref()
                                        {
                                            pat.clone()
                                        } else if !pick_pat.trim().is_empty() {
                                            pick_pat.clone()
                                        } else {
                                            pick_name.clone()
                                        };
                                        this.map_source_input.update(cx, |inp, cx| {
                                            inp.set_value(src_val, window, cx);
                                        });
                                        if let Some(ref act) = existing_action {
                                            match act {
                                                MappingAction::MapToEquivalent {
                                                    target_effect_id,
                                                    target_display_name,
                                                    add_review_marker,
                                                } => {
                                                    this.map_action_kind =
                                                        CustomActionKind::MapToEquivalent;
                                                    this.map_add_marker = *add_review_marker;
                                                    let tgt = target_input_value_for_rule(
                                                        target_effect_id,
                                                        target_display_name,
                                                        &existing_note,
                                                    );
                                                    this.map_target_input.update(cx, |inp, cx| {
                                                        inp.set_value(tgt, window, cx);
                                                    });
                                                }
                                                MappingAction::PlaceMarkerOnly => {
                                                    this.map_action_kind =
                                                        CustomActionKind::PlaceMarkerOnly;
                                                }
                                                MappingAction::Skip => {
                                                    this.map_action_kind = CustomActionKind::Skip;
                                                }
                                                MappingAction::NativeConvert => {}
                                            }
                                            let note_val = existing_note.clone();
                                            this.map_note_input.update(cx, |inp, cx| {
                                                inp.set_value(note_val, window, cx);
                                            });
                                        }
                                        this.save_error = None;
                                        cx.notify();
                                    }))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(theme::TEXT))
                                                            .child(item.display_name.clone()),
                                                    )
                                                    .child(theme::pill(
                                                        item.kind_label.clone(),
                                                        if is_transition {
                                                            PillTone::Cyan
                                                        } else {
                                                            PillTone::Purple
                                                        },
                                                    )),
                                            )
                                            .when(show_pattern, |col| {
                                                col.child(
                                                    div()
                                                        .font_family(mono.clone())
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(theme::MUTED))
                                                        .truncate()
                                                        .child(item.match_pattern.clone()),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(status_pill),
                                    )
                            })),
                    )
                    .into_any_element()
            });

        let rules_card = self
            .render_card(
                saved_title,
                Some(
                    "These rules apply automatically whenever a matching project is opened or converted.",
                ),
            )
            .child(if filtered_rules.is_empty() {
                v_flex()
                    .w_full()
                    .py(px(16.))
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(empty_label),
                    )
                    .when(is_transition, |col| {
                        col.child(
                            Button::new("map-add-whip-example")
                                .small()
                                .label("Add Example: Premiere Whip → Resolve Push Right (Motion Blur)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let example = CustomMappingRule {
                                        id: next_rule_id(),
                                        source_nle: NleFormat::PremierePro,
                                        target_nle: NleFormat::DaVinciResolve,
                                        is_transition: true,
                                        source_pattern: "AE.Impact_Whip".to_string(),
                                        action: MappingAction::MapToEquivalent {
                                            target_effect_id: "Push Right (Motion Blur)"
                                                .to_string(),
                                            target_display_name: "Push Right (Motion Blur)"
                                                .to_string(),
                                            add_review_marker: false,
                                        },
                                        note: "Native Resolve Push Right with 100% Motion Blur"
                                            .to_string(),
                                    };
                                    this.mutate_settings(cx, |s| {
                                        s.upsert_custom_mapping_rule(example)
                                    });
                                    this.save_feedback = Some(
                                        "Added default transition mapping: Premiere Whip → Resolve Push Right (Motion Blur)."
                                            .to_string(),
                                    );
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .pt(px(4.))
                    .children(filtered_rules.into_iter().enumerate().map(|(idx, rule)| {
                        let rule_id = rule.id.clone();
                        let action_desc = match &rule.action {
                            MappingAction::MapToEquivalent {
                                target_display_name,
                                add_review_marker,
                                ..
                            } => {
                                if *add_review_marker {
                                    format!("→ {target_display_name} · Review Marker")
                                } else {
                                    format!("→ {target_display_name}")
                                }
                            }
                            MappingAction::PlaceMarkerOnly => {
                                "→ Drop + Place Review Marker".to_string()
                            }
                            MappingAction::Skip => "→ Skip".to_string(),
                            MappingAction::NativeConvert => "→ Native Auto-Convert".to_string(),
                        };
                        h_flex()
                            .id(("saved-mapping-rule", idx))
                            .w_full()
                            .px(px(12.))
                            .py(px(10.))
                            .rounded(px(8.))
                            .bg(rgb(theme::SURFACE_2))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(6.))
                                            .child(theme::pill(
                                                format!(
                                                    "{} → {}",
                                                    rule.source_nle.display_name(),
                                                    rule.target_nle.display_name()
                                                ),
                                                PillTone::Neutral,
                                            ))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme::TEXT))
                                                    .child(format!("\"{}\"", rule.source_pattern)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::GREEN_TEXT))
                                                    .child(action_desc),
                                            ),
                                    )
                                    .when(!rule.note.trim().is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::MUTED))
                                                .child(format!("Note: {}", rule.note.trim())),
                                        )
                                    }),
                            )
                            .child(
                                Button::new(("remove-mapping-rule", idx))
                                    .small()
                                    .label("Remove")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let id = rule_id.clone();
                                        this.mutate_settings(cx, |s| {
                                            s.remove_custom_mapping_rule(&id)
                                        });
                                    })),
                            )
                    }))
                    .into_any_element()
            });

        v_flex()
            .w_full()
            .gap(px(16.))
            .child(builder_card)
            .child(browse_card)
            .child(rules_card)
    }

    fn render_relinking_section(&self, settings: &AppSettings, cx: &mut Context<Self>) -> Div {
        v_flex().w_full().gap(px(16.)).child(
            self.render_card(
                "Default Media Path Prefix Rewrite",
                Some(
                    "Useful when regularly migrating projects between a Windows edit bay and a macOS grading suite (e.g. D:\\Media → /Volumes/RAID/Media).",
                ),
            )
            .child(self.render_setting_row(
                "Auto-Fill Relinker on Startup & Project Load",
                "Automatically populate the Media Path Relinker fields when empty.",
                Switch::new("set-auto-fill-relink")
                    .checked(settings.auto_fill_relink)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let val = *checked;
                        this.mutate_settings(cx, |s| s.auto_fill_relink = val);
                    })),
            ))
            .child(
                v_flex()
                    .w_full()
                    .pt(px(12.))
                    .gap(px(10.))
                    .child(
                        v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT))
                                    .child("Default Source Prefix (From)"),
                            )
                            .child(Input::new(&self.relink_from_input)),
                    )
                    .child(
                        v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT))
                                    .child("Default Destination Prefix (To)"),
                            )
                            .child(Input::new(&self.relink_to_input)),
                    )
                    .when(
                        !settings.default_relink_from.is_empty()
                            || !settings.default_relink_to.is_empty(),
                        |col| {
                            col.child(
                                h_flex().justify_end().pt(px(4.)).child(
                                    Button::new("set-relink-clear")
                                        .small()
                                        .label("Clear Default Prefixes")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.relink_from_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.relink_to_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.mutate_settings(cx, |s| {
                                                s.default_relink_from.clear();
                                                s.default_relink_to.clear();
                                            });
                                        })),
                                ),
                            )
                        },
                    ),
            ),
        )
    }

    fn render_plugins_section(&self, cx: &mut Context<Self>) -> Div {
        let mono = cx.theme().mono_font_family.clone();
        let all_plugins = self.all_plugins.as_deref().unwrap_or(&[]);
        let is_cross_nle = |g: &&CrossNlePluginSummary| -> bool {
            g.installations.first().is_some_and(|first| {
                g.installations
                    .iter()
                    .any(|i| i.target_nle != first.target_nle)
            })
        };
        let cross_count = all_plugins.iter().filter(is_cross_nle).count();
        let visible: Vec<&CrossNlePluginSummary> = all_plugins
            .iter()
            .filter(|g| self.show_all_plugins || is_cross_nle(g))
            .collect();

        let header_controls = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.))
            .py(px(8.))
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        Button::new("plugins-filter-cross")
                            .small()
                            .primary()
                            .when(self.show_all_plugins, |b| b.ghost())
                            .label(format!("Cross-NLE ({cross_count})"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_all_plugins = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("plugins-filter-all")
                            .small()
                            .when(self.show_all_plugins, |b| b.primary())
                            .label(format!("All Installed ({})", all_plugins.len()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_all_plugins = true;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                Button::new("plugins-rescan")
                    .small()
                    .icon(IconName::RotateCw)
                    .label(if self.plugins_scanning {
                        "Scanning..."
                    } else {
                        "Rescan Plugins"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load_plugins_snapshot(true, cx);
                    })),
            );

        let body: AnyElement = if self.plugins_scanning && self.all_plugins.is_none() {
            div()
                .w_full()
                .py(px(24.))
                .text_center()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .child("Scanning local MediaCore, OpenFX, FxPlug, AU, and VST3 directories...")
                .into_any_element()
        } else if visible.is_empty() {
            div()
                .w_full()
                .py(px(24.))
                .text_center()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .child(if self.show_all_plugins {
                    "No third-party NLE plugins detected in standard system plugin directories."
                } else {
                    "No cross-NLE third-party plugins (installed in 2+ NLEs) detected. Click \"All Installed\" above to view single-NLE plugins."
                })
                .into_any_element()
        } else {
            let cards = visible.iter().enumerate().map(|(idx, g)| {
                let host_rows = g.installations.iter().enumerate().map(|(i, inst)| {
                    let ver = inst
                        .version
                        .as_deref()
                        .filter(|v| !v.is_empty())
                        .map(|v| format!(" v{v}"))
                        .unwrap_or_default();
                    h_flex()
                        .id(SharedString::from(format!("plugin-inst-{idx}-{i}")))
                        .w_full()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(theme::pill(
                            format!(
                                "{} · {}{ver}",
                                inst.target_nle.short_name(),
                                inst.format.short_label()
                            ),
                            if inst.format.supports_direct_attachment(inst.target_nle) {
                                PillTone::Cyan
                            } else {
                                PillTone::Neutral
                            },
                        ))
                        .child(
                            div()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(inst.native_id.clone()),
                        )
                });

                v_flex()
                    .id(("plugin-card", idx))
                    .w_full()
                    .p(px(12.))
                    .rounded(px(9.))
                    .bg(rgb(theme::SURFACE_2))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(g.name.clone()),
                            )
                            .child(theme::pill(
                                format!("{:?}", g.media_kind),
                                PillTone::Purple,
                            )),
                    )
                    .child(v_flex().gap(px(4.)).children(host_rows))
            });

            v_flex()
                .w_full()
                .gap(px(8.))
                .children(cards)
                .into_any_element()
        };

        v_flex().w_full().gap(px(16.)).child(
            self.render_card(
                "Detected Local Third-Party Plugins",
                Some(
                    "Plugins installed in both the source and target NLEs are matched automatically and attached directly where supported.",
                ),
            )
            .child(header_controls)
            .when(self.total_plugin_installations > 0, |card| {
                card.child(
                    div()
                        .pb(px(6.))
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(format!(
                            "Scanned {} total plugin installations across Premiere MediaCore, Resolve OFX, FCP FxPlug/Motion, AU, and VST3.",
                            self.total_plugin_installations
                        )),
                )
            })
            .child(body),
        )
    }

    fn render_shortcuts_section(&self) -> Div {
        let categories = [
            "File & Project",
            "Sequences & Effects",
            "Application & Window",
        ];

        let mut container = v_flex().w_full().gap(px(16.));
        for cat in categories {
            let mut card = self.render_card(cat, None);
            for entry in SHORTCUT_CATALOG.iter().filter(|e| e.category == cat) {
                let badge: AnyElement = match Keystroke::parse(entry.keystroke) {
                    Ok(stroke) => Kbd::new(stroke).outline().into_any_element(),
                    Err(_) => theme::pill(entry.keystroke, PillTone::Neutral).into_any_element(),
                };
                card = card.child(self.render_setting_row(entry.label, entry.description, badge));
            }
            container = container.child(card);
        }
        container
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = cx.global::<AppSettingsGlobal>().0.clone();

        let sidebar_items =
            SettingsSection::ALL
                .iter()
                .enumerate()
                .map(|(idx, &(section, title, _, ref icon))| {
                    let is_active = self.active_section == section;
                    h_flex()
                        .id(("settings-nav", idx))
                        .w_full()
                        .items_center()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(9.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .when(is_active, |el| {
                            el.bg(theme::color_alpha(theme::ACCENT, 0.22))
                                .border_1()
                                .border_color(theme::color_alpha(theme::ACCENT, 0.48))
                                .text_color(rgb(theme::TEXT))
                        })
                        .when(!is_active, |el| {
                            el.border_1()
                                .border_color(theme::color_alpha(0xffffff, 0.0))
                                .text_color(rgb(theme::MUTED))
                                .hover(|s| s.bg(rgb(theme::SURFACE_2)).text_color(rgb(theme::TEXT)))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_section(section, cx);
                        }))
                        .child(Icon::new(icon.clone()).small())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .child(title),
                        )
                });

        let sidebar = v_flex()
            .w(px(240.))
            .flex_shrink_0()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .rounded(px(12.))
            .p(px(14.))
            .gap(px(12.))
            .child(
                v_flex()
                    .px(px(6.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Settings"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child("Changes save automatically"),
                    ),
            )
            .child(v_flex().gap(px(4.)).children(sidebar_items))
            .child(
                v_flex()
                    .mt(px(8.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .gap(px(10.))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(4.))
                            .child(
                                img(assets::APP_ICON_ASSET)
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded(px(7.)),
                            )
                            .child(
                                v_flex()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .child(format!("v{APP_VERSION}")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child("GPL-3.0-or-later"),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("settings-open-about")
                            .small()
                            .icon(IconName::Info)
                            .label("About App...")
                            .on_click(|_, _, cx| {
                                open_about_window(cx);
                            }),
                    ),
            );

        let section_body = match self.active_section {
            SettingsSection::General => self.render_general_section(&settings, cx),
            SettingsSection::ConversionDefaults => {
                self.render_conversion_defaults_section(&settings, cx)
            }
            SettingsSection::EffectMappings => {
                self.render_mappings_section(&settings, false, cx)
            }
            SettingsSection::TransitionMappings => {
                self.render_mappings_section(&settings, true, cx)
            }
            SettingsSection::MediaRelinking => self.render_relinking_section(&settings, cx),
            SettingsSection::Plugins => self.render_plugins_section(cx),
            SettingsSection::Shortcuts => self.render_shortcuts_section(),
        };

        let show_apply_to_project = self.has_loaded_project
            && matches!(
                self.active_section,
                SettingsSection::ConversionDefaults
                    | SettingsSection::EffectMappings
                    | SettingsSection::TransitionMappings
                    | SettingsSection::MediaRelinking
            );

        let content_header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(12.))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT))
                            .child(self.active_section.title()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(self.active_section.subtitle()),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .when(show_apply_to_project, |row| {
                        row.child(
                            Button::new("settings-apply-current")
                                .primary()
                                .small()
                                .label("Apply to Current Project")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flush_pending_settings(cx);
                                    cx.emit(SettingsViewEvent::ApplyDefaultsToProject);
                                    this.save_feedback = Some(
                                        "Applied defaults to the currently loaded project."
                                            .to_string(),
                                    );
                                    cx.notify();
                                })),
                        )
                    })
                    .when(
                        !matches!(
                            self.active_section,
                            SettingsSection::Shortcuts | SettingsSection::Plugins
                        ),
                        |row| {
                            row.child(
                                Button::new("settings-reset-defaults")
                                    .small()
                                    .icon(IconName::RotateCw)
                                    .label("Reset Defaults")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_all_to_defaults(window, cx);
                                    })),
                            )
                        },
                    )
                    .child(
                        Button::new("settings-back-btn")
                            .small()
                            .icon(IconName::ArrowLeft)
                            .label("Back")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.flush_pending_settings(cx);
                                cx.emit(SettingsViewEvent::BackToConverter);
                            })),
                    ),
            );

        h_flex()
            .w_full()
            .items_start()
            .gap(px(20.))
            .child(sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(16.))
                    .child(content_header)
                    .when_some(self.save_error.as_ref(), |col, err| {
                        col.child(
                            h_flex()
                                .w_full()
                                .px(px(14.))
                                .py(px(10.))
                                .rounded(px(9.))
                                .bg(theme::color_alpha(theme::RED, 0.16))
                                .border_1()
                                .border_color(theme::color_alpha(theme::RED, 0.45))
                                .text_xs()
                                .text_color(rgb(theme::RED_BANNER_TEXT))
                                .child(err.clone()),
                        )
                    })
                    .when_some(self.save_feedback.as_ref(), |col, msg| {
                        col.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .px(px(14.))
                                .py(px(10.))
                                .rounded(px(9.))
                                .bg(theme::color_alpha(theme::GREEN, 0.16))
                                .border_1()
                                .border_color(theme::color_alpha(theme::GREEN, 0.45))
                                .text_xs()
                                .text_color(rgb(theme::GREEN_BANNER_TEXT))
                                .child(msg.clone())
                                .child(
                                    Button::new("settings-dismiss-feedback")
                                        .small()
                                        .label("OK")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_feedback = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(section_body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{resolve_target_effect_id, target_input_value_for_rule};
    use nle_core::NleFormat;

    #[test]
    fn resolve_target_effect_id_maps_display_names_and_leaf_names_to_canonical_ids() {
        let (id, display) =
            resolve_target_effect_id(NleFormat::DaVinciResolve, false, "Gaussian Blur");
        assert_eq!(id, "resolve.ofx.gaussian_blur");
        assert_eq!(display, "Resolve FX Blur → Gaussian Blur");

        let (id_full, display_full) = resolve_target_effect_id(
            NleFormat::DaVinciResolve,
            false,
            "Resolve FX Blur → Gaussian Blur",
        );
        assert_eq!(id_full, "resolve.ofx.gaussian_blur");
        assert_eq!(display_full, "Resolve FX Blur → Gaussian Blur");

        let (id_by_id, display_by_id) = resolve_target_effect_id(
            NleFormat::DaVinciResolve,
            false,
            "resolve.ofx.gaussian_blur",
        );
        assert_eq!(id_by_id, "resolve.ofx.gaussian_blur");
        assert_eq!(display_by_id, "Resolve FX Blur → Gaussian Blur");

        // Transitions check catalog and known_items_for_nle
        let (tr_id, tr_display) =
            resolve_target_effect_id(NleFormat::DaVinciResolve, true, "Smooth Cut");
        assert_eq!(tr_id, "resolve.transition.smooth_cut");
        assert_eq!(tr_display, "Video Transitions → Smooth Cut");

        let (tr_slide_id, tr_slide_display) =
            resolve_target_effect_id(NleFormat::DaVinciResolve, true, "Slide Right");
        assert_eq!(tr_slide_id, "Templates/Edit/Transitions/Slide Right");
        assert_eq!(tr_slide_display, "Slide Right");

        // Truly custom names fall back verbatim
        let (custom_id, custom_display) =
            resolve_target_effect_id(NleFormat::DaVinciResolve, false, "My Custom Vendor FX");
        assert_eq!(custom_id, "My Custom Vendor FX");
        assert_eq!(custom_display, "My Custom Vendor FX");
    }

    #[test]
    fn target_input_value_strips_appended_note_without_clobbering_builtin_parens() {
        assert_eq!(
            target_input_value_for_rule(
                "resolve.ofx.gaussian_blur",
                "Resolve FX Blur → Gaussian Blur (Strength 0.5)",
                "Strength 0.5"
            ),
            "Resolve FX Blur → Gaussian Blur"
        );
        assert_eq!(
            target_input_value_for_rule(
                "Push Right (Motion Blur)",
                "Push Right (Motion Blur)",
                "Native Resolve Push Right with 100% Motion Blur"
            ),
            "Push Right (Motion Blur)"
        );
    }
}
