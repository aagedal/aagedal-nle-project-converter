mod mappings;
mod mappings_catalog;
mod sections;
#[cfg(test)]
mod tests;
mod types;

pub use types::{SettingsSection, SettingsViewEvent};

use crate::settings::{AppSettings, AppSettingsGlobal};
use crate::theme;
use gpui_kit::{
    component::{
        IconName, IndexPath, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{InputEvent, InputState},
        select::{SelectEvent, SelectState},
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::NleFormat;
use nle_effects::{CrossNlePluginSummary, InstalledPluginRegistry};
use types::{
    CustomActionKind, FcpNoteMappingOption, MAPPING_SOURCE_NLES, MAPPING_TARGET_NLES,
    PolicyOption, TargetOption, fcp_note_mapping_options, policy_options, target_options,
};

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

    pub fn active_section(&self) -> SettingsSection {
        self.active_section
    }

    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.flush_pending_settings(cx);
        self.active_section = section;
        self.save_feedback = None;
        self.save_error = None;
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

        let default_appearance = defaults.appearance;
        self.mutate_settings(cx, |s| {
            let recent_projects = std::mem::take(&mut s.recent_projects);
            let last_directory = s.last_directory.take();
            *s = defaults;
            s.recent_projects = recent_projects;
            s.last_directory = last_directory;
        });
        theme::apply_appearance(default_appearance, None, cx);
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
            .py(px(13.))
            .border_t_1()
            .border_color(theme::row_divider())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(description),
                    ),
            )
            .child(div().flex_shrink_0().child(control))
    }

    fn render_card(&self, title: impl Into<SharedString>, subtitle: Option<&'static str>) -> Div {
        theme::card()
            .px(px(18.))
            .py(px(16.))
            .gap(px(2.))
            .child(
                v_flex()
                    .pb(px(10.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(title.into()),
                    )
                    .when_some(subtitle, |col, sub| {
                        col.child(div().text_xs().text_color(theme::muted()).child(sub))
                    }),
            )
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = cx.global::<AppSettingsGlobal>().0.clone();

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
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(self.active_section.title()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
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
                                    .ghost()
                                    .icon(IconName::RotateCw)
                                    .label("Reset Defaults")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_all_to_defaults(window, cx);
                                    })),
                            )
                        },
                    ),
            );

        v_flex()
            .w_full()
            .max_w(px(780.))
            .mx_auto()
            .gap(px(18.))
            .child(content_header)
            .when_some(self.save_error.as_ref(), |col, err| {
                col.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::red_soft())
                        .text_xs()
                        .text_color(theme::red_banner_text())
                        .child(err.clone())
                        .child(
                            Button::new("settings-dismiss-error")
                                .small()
                                .ghost()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_error = None;
                                    cx.notify();
                                })),
                        ),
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
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::green_soft())
                        .text_xs()
                        .text_color(theme::green_banner_text())
                        .child(msg.clone())
                        .child(
                            Button::new("settings-dismiss-feedback")
                                .small()
                                .ghost()
                                .label("OK")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_feedback = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(section_body)
    }
}

