use super::SettingsView;
use crate::actions::SHORTCUT_CATALOG;
use crate::settings::{AppAppearance, AppSettings, AppSettingsGlobal};
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::Input,
        kbd::Kbd,
        select::Select,
        switch::Switch,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_effects::CrossNlePluginSummary;

impl SettingsView {
    pub(super) fn render_general_section(
        &self,
        settings: &AppSettings,
        cx: &mut Context<Self>,
    ) -> Div {
        let mono = cx.theme().mono_font_family.clone();
        let config_path_display = AppSettings::settings_path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Unavailable".to_string());
        let config_path_reveal = AppSettings::settings_path();

        let appearance_control =
            theme::segmented_track().children(AppAppearance::ALL.iter().enumerate().map(
                |(idx, &(mode, label))| {
                    let active = settings.appearance == mode;
                    theme::segment_item(("set-appearance", idx), label, active).on_click(
                        cx.listener(move |this, _, _window, cx| {
                            let current = cx
                                .try_global::<AppSettingsGlobal>()
                                .map(|g| g.0.appearance)
                                .unwrap_or_default();
                            if current == mode {
                                return;
                            }
                            this.mutate_settings(cx, |s| s.appearance = mode);
                            theme::apply_appearance(mode, None, cx);
                        }),
                    )
                },
            ));

        v_flex()
            .w_full()
            .gap(px(18.))
            .child(
                self.render_card(
                    "Appearance & Interface",
                    Some("Theme mode and keyboard discoverability."),
                )
                .child(self.render_setting_row(
                    "Appearance",
                    "Follow your macOS/OS appearance or lock to Light or Dark mode.",
                    appearance_control,
                ))
                .child(self.render_setting_row(
                    "Show Keyboard Shortcut Hints",
                    "Display compact shortcut keycaps next to primary actions.",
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
                    "Workflow & Output",
                    Some("Control default conversion targets and post-export behavior."),
                )
                .child(self.render_setting_row(
                    "Default Target Format",
                    "Selected automatically on launch and when loading new projects (if different from source).",
                    div()
                        .w(px(280.))
                        .child(Select::new(&self.default_target_select)),
                ))
                .child(self.render_setting_row(
                    "Default Effect Mapping Policy",
                    "Initial action assigned to detected effects whenever a new project is opened.",
                    div()
                        .w(px(280.))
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
                    "Configuration File",
                    Some("Settings are saved automatically in JSON format on your machine."),
                )
                .child(
                    h_flex()
                        .w_full()
                        .pt(px(10.))
                        .border_t_1()
                        .border_color(theme::row_divider())
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::surface_subtle())
                                .font_family(mono)
                                .text_xs()
                                .text_color(theme::muted())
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

    pub(super) fn render_conversion_defaults_section(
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

    pub(super) fn render_relinking_section(
        &self,
        settings: &AppSettings,
        cx: &mut Context<Self>,
    ) -> Div {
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
                                    .text_color(theme::text())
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
                                    .text_color(theme::text())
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

    pub(super) fn render_plugins_section(&self, cx: &mut Context<Self>) -> Div {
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
                .text_color(theme::muted())
                .child("Scanning local MediaCore, OpenFX, FxPlug, AU, and VST3 directories...")
                .into_any_element()
        } else if visible.is_empty() {
            div()
                .w_full()
                .py(px(24.))
                .text_center()
                .text_xs()
                .text_color(theme::muted())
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
                                .text_color(theme::muted())
                                .child(inst.native_id.clone()),
                        )
                });

                v_flex()
                    .id(("plugin-card", idx))
                    .w_full()
                    .py(px(11.))
                    .border_t_1()
                    .border_color(theme::row_divider())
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
                                    .text_color(theme::text())
                                    .child(g.name.clone()),
                            )
                            .child(theme::pill(
                                format!("{:?}", g.media_kind),
                                PillTone::Neutral,
                            )),
                    )
                    .child(v_flex().gap(px(4.)).children(host_rows))
            });

            v_flex().w_full().children(cards).into_any_element()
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
                        .pb(px(8.))
                        .text_xs()
                        .text_color(theme::muted())
                        .child(format!(
                            "Scanned {} total plugin installations across Premiere MediaCore, Resolve OFX, FCP FxPlug/Motion, AU, and VST3.",
                            self.total_plugin_installations
                        )),
                )
            })
            .child(body),
        )
    }

    pub(super) fn render_shortcuts_section(&self) -> Div {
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
