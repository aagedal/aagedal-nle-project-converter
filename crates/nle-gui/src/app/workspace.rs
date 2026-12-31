use super::ConverterApp;
use super::state::{BulkEffectMode, EffectFilter};
use crate::backend::{LoadedPremiereProduction, LoadedProject};
use crate::settings::AppSettingsGlobal;
use crate::settings_view::SettingsSection;
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::Input,
        select::Select,
        spinner::Spinner,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::EffectCategory;
use nle_effects::{CustomMappingRule, MappingFidelity};

impl ConverterApp {
    pub(super) fn render_workspace(
        &self,
        loaded: &LoadedProject,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let plan = &loaded.effect_plan;
        let mono = cx.theme().mono_font_family.clone();

        let active_filter = self.effect_filter;
        let effect_query = self
            .effect_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered_effects: Vec<_> = plan
            .effects
            .iter()
            .filter(|fx| match active_filter {
                EffectFilter::All => true,
                EffectFilter::NeedsReview => fx.fidelity == MappingFidelity::AskUserSuggested,
                EffectFilter::Unmapped => fx.fidelity == MappingFidelity::Unmapped,
                EffectFilter::Native => fx.fidelity == MappingFidelity::NativeAutomatic,
            })
            .filter(|fx| {
                effect_query.is_empty()
                    || fx.display_name.to_ascii_lowercase().contains(&effect_query)
                    || fx.match_name.to_ascii_lowercase().contains(&effect_query)
            })
            .collect();

        let fx_body: AnyElement = if plan.effects.is_empty() {
            div()
                .w_full()
                .px(px(24.))
                .py(px(32.))
                .text_center()
                .text_sm()
                .text_color(theme::muted())
                .child(
                    "No non-default or app-exclusive effects detected in the selected sequences.",
                )
                .into_any_element()
        } else if filtered_effects.is_empty() {
            let empty_msg = if !effect_query.is_empty() {
                "No effects match the selected filter or search query."
            } else {
                "No effects match the selected filter — click \"All\" above to show every detected effect."
            };
            div()
                .w_full()
                .px(px(24.))
                .py(px(32.))
                .text_center()
                .text_sm()
                .text_color(theme::muted())
                .child(empty_msg)
                .into_any_element()
        } else {
            let rows = filtered_effects.iter().enumerate().map(|(idx, fx)| {
                let (dot_color, badge_tone, badge_txt) = match fx.fidelity {
                    MappingFidelity::AskUserSuggested => (
                        theme::amber(),
                        PillTone::Amber,
                        "Suggested Equivalent",
                    ),
                    MappingFidelity::Unmapped => {
                        (theme::red(), PillTone::Red, "Unmapped / Plugin")
                    }
                    MappingFidelity::NativeAutomatic => {
                        (theme::green(), PillTone::Green, "Native Auto")
                    }
                };

                let match_line = if fx.has_keyframes {
                    format!("{} · Animated (keyframes)", fx.match_name)
                } else {
                    fx.match_name.clone()
                };

                let sample_line = if fx.sample_clips.is_empty() {
                    None
                } else {
                    Some(format!("Clips: {}", fx.sample_clips.join(", ")))
                };

                let select_el = self
                    .effect_selects
                    .get(&fx.key)
                    .map(|state| Select::new(state).small().into_any_element());
                let has_notes = !fx.notes.trim().is_empty();
                let fx_note_key = format!("fx_note_{}", fx.key);
                let fx_note_open = self.is_info_open(&fx_note_key);
                let fx_note_click_key = fx_note_key.clone();

                v_flex()
                    .id(("fx-card", idx))
                    .w_full()
                    .px(px(18.))
                    .py(px(14.))
                    .gap(px(8.))
                    .when(idx > 0, |row| {
                        row.border_t_1().border_color(theme::row_divider())
                    })
                    .child(
                        h_flex()
                            .items_start()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(7.))
                                            .child(theme::status_dot(dot_color))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text())
                                                    .child(fx.display_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::muted())
                                                    .child(format!("×{} clips", fx.clip_count)),
                                            )
                                            .when(has_notes, |row| {
                                                row.child(
                                                    Button::new(("fx-note-info", idx))
                                                        .xsmall()
                                                        .ghost()
                                                        .icon(IconName::Info)
                                                        .selected(fx_note_open)
                                                        .tooltip("Effect details")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.toggle_info(
                                                                    &fx_note_click_key,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .pl(px(14.))
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(theme::muted())
                                            .child(match_line),
                                    ),
                            )
                            .child(theme::pill(badge_txt, badge_tone)),
                    )
                    .when(has_notes && fx_note_open, |card| {
                        card.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .pl(px(14.))
                                .text_xs()
                                .text_color(theme::muted())
                                .child(fx.notes.clone()),
                        )
                    })
                    .when_some(select_el, |card, el| {
                        let show_save_default =
                            fx.fidelity != MappingFidelity::NativeAutomatic;
                        let save_fx_key = fx.key.clone();
                        let save_fx_name = fx.display_name.clone();
                        let save_fx_match = fx.match_name.clone();
                        let save_is_tr = fx.category == EffectCategory::Transition;
                        let save_src_fmt = loaded.project.source_format;
                        let save_tgt_fmt = self.target_format;
                        card.child(
                            h_flex()
                                .w_full()
                                .pl(px(14.))
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().min_w_0().child(el))
                                .when(show_save_default, |row| {
                                    row.child(
                                        Button::new(("fx-save-default", idx))
                                            .small()
                                            .ghost()
                                            .label("Save Default")
                                            .tooltip(
                                                "Save this choice as your default mapping in Settings",
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let Some(action) =
                                                    this.decisions.get(&save_fx_key).cloned()
                                                else {
                                                    return;
                                                };
                                                let pat = if save_fx_match.trim().is_empty() {
                                                    save_fx_name.clone()
                                                } else {
                                                    save_fx_match.clone()
                                                };
                                                let ts = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map(|d| d.as_millis())
                                                    .unwrap_or(0);
                                                let action_for_defaults = action.clone();
                                                let rule = CustomMappingRule {
                                                    id: format!(
                                                        "rule-{ts}-{}",
                                                        save_fx_key.len()
                                                    ),
                                                    source_nle: save_src_fmt,
                                                    target_nle: save_tgt_fmt,
                                                    is_transition: save_is_tr,
                                                    source_pattern: pat,
                                                    action,
                                                    note: String::new(),
                                                };
                                                if cx.has_global::<AppSettingsGlobal>() {
                                                    let updated = {
                                                        let g =
                                                            cx.global_mut::<AppSettingsGlobal>();
                                                        g.0.upsert_custom_mapping_rule(rule);
                                                        g.0.clone()
                                                    };
                                                    Self::persist_settings_coalesced(updated, cx);
                                                }
                                                this.effect_plan_defaults.insert(
                                                    save_fx_key.clone(),
                                                    action_for_defaults,
                                                );
                                                this.last_custom_matched
                                                    .insert(save_fx_key.clone());
                                                this.set_toast(
                                                    format!(
                                                        "Saved default mapping for '{}'",
                                                        save_fx_name
                                                    ),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                    })
                    .when_some(sample_line, |card, line| {
                        card.child(
                            div()
                                .pl(px(14.))
                                .font_family(mono.clone())
                                .text_size(px(11.))
                                .text_color(theme::muted())
                                .child(line),
                        )
                    })
            });

            v_flex().w_full().children(rows).into_any_element()
        };

        let installed_plugin_summary = self
            .cross_plugins
            .as_deref()
            .filter(|plugins| !plugins.is_empty())
            .map(|cross_plugins| {
                let names: Vec<&str> = cross_plugins
                    .iter()
                    .take(4)
                    .map(|p| p.name.as_str())
                    .collect();
                let more = if cross_plugins.len() > 4 {
                    format!(" +{} more", cross_plugins.len() - 4)
                } else {
                    String::new()
                };
                (cross_plugins.len(), format!("{}{more}", names.join(", ")))
            });
        let fx_info_open = self.is_info_open("fx_mapping_help");
        // While the plan is being recomputed the rows below are stale, and the bulk/preset
        // actions are ignored, so say so instead of leaving dead buttons.
        let analyzing = self.analyzing_effects;
        let fx_locked = analyzing || self.busy;
        let fx_locked_reason = if analyzing {
            "Wait for effect analysis to finish"
        } else {
            "Wait for the current operation to finish"
        };

        let effects_section = v_flex()
            .w_full()
            .gap(px(12.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child("Effect Translation & Mapping"),
                            )
                            .when(analyzing, |row| {
                                let n = self.selected_seq_ids.len();
                                row.child(
                                    h_flex()
                                        .gap(px(6.))
                                        .items_center()
                                        .text_xs()
                                        .text_color(theme::muted())
                                        .child(Spinner::new().xsmall().color(theme::muted()))
                                        .child(format!(
                                            "Analyzing effects for {n} sequence{}…",
                                            if n == 1 { "" } else { "s" }
                                        )),
                                )
                            })
                            .child(
                                Button::new("info-fx-mapping")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Info)
                                    .selected(fx_info_open)
                                    .tooltip("About effect translation & local plugin detection")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_info("fx_mapping_help", cx);
                                    })),
                            )
                            .when_some(installed_plugin_summary.as_ref(), |row, (count, _)| {
                                row.child(
                                    div()
                                        .id("workspace-plugins-banner")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_settings_section(
                                                SettingsSection::Plugins,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(theme::pill(
                                            format!("{count} local plugins →"),
                                            PillTone::Cyan,
                                        )),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap(px(4.))
                            .flex_shrink_0()
                            .child(
                                Button::new("open-default-mappings")
                                    .small()
                                    .ghost()
                                    .label("Default Mappings...")
                                    .tooltip("Configure default effect and transition mappings in Settings")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_settings_section(
                                            SettingsSection::EffectMappings,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("load-preset")
                                    .small()
                                    .ghost()
                                    .label("Load Preset")
                                    .disabled(fx_locked)
                                    .when(fx_locked, |b| b.tooltip(fx_locked_reason))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_load_preset(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("save-preset")
                                    .small()
                                    .ghost()
                                    .label("Save Preset")
                                    .disabled(fx_locked)
                                    .when(fx_locked, |b| b.tooltip(fx_locked_reason))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_save_preset(window, cx);
                                    })),
                            ),
                    ),
            )
            .when(fx_info_open, |col| {
                let plugin_note = installed_plugin_summary
                    .as_ref()
                    .map(|(count, names)| {
                        format!(
                            " Detected {count} cross-NLE plugin(s) installed on this machine: {names}."
                        )
                    })
                    .unwrap_or_default();
                col.child(self.render_info_callout(format!(
                    "App-exclusive effects and third-party plugins are detected automatically — matching plugins installed for the target NLE are matched and attached directly where supported.{plugin_note}"
                )))
            })
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        theme::segmented_track()
                            .child(
                                theme::segment_item(
                                    "fx-filter-all",
                                    format!("All ({})", plan.effects.len()),
                                    active_filter == EffectFilter::All,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.effect_filter = EffectFilter::All;
                                    cx.notify();
                                })),
                            )
                            .child(
                                theme::segment_item(
                                    "fx-filter-review",
                                    format!("Suggested ({})", plan.needs_user_review_count),
                                    active_filter == EffectFilter::NeedsReview,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.effect_filter =
                                        if this.effect_filter == EffectFilter::NeedsReview {
                                            EffectFilter::All
                                        } else {
                                            EffectFilter::NeedsReview
                                        };
                                    cx.notify();
                                })),
                            )
                            .child(
                                theme::segment_item(
                                    "fx-filter-unmapped",
                                    format!("Unmapped ({})", plan.unmapped_count),
                                    active_filter == EffectFilter::Unmapped,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.effect_filter =
                                        if this.effect_filter == EffectFilter::Unmapped {
                                            EffectFilter::All
                                        } else {
                                            EffectFilter::Unmapped
                                        };
                                    cx.notify();
                                })),
                            )
                            .child(
                                theme::segment_item(
                                    "fx-filter-native",
                                    format!("Native ({})", plan.native_auto_count),
                                    active_filter == EffectFilter::Native,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.effect_filter =
                                        if this.effect_filter == EffectFilter::Native {
                                            EffectFilter::All
                                        } else {
                                            EffectFilter::Native
                                        };
                                    cx.notify();
                                })),
                            ),
                    )
                    .when(!plan.effects.is_empty(), |row| {
                        row.child(
                            h_flex()
                                .gap(px(4.))
                                .child(
                                    Button::new("fx-bulk-recommended")
                                        .small()
                                        .ghost()
                                        .label("Recommended")
                                        .disabled(fx_locked)
                                        .when(fx_locked, |b| b.tooltip(fx_locked_reason))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_bulk_effect_action(
                                                BulkEffectMode::Recommended,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("fx-bulk-markers")
                                        .small()
                                        .ghost()
                                        .label("All → Markers")
                                        .disabled(fx_locked)
                                        .when(fx_locked, |b| b.tooltip(fx_locked_reason))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_bulk_effect_action(
                                                BulkEffectMode::MarkerOnly,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("fx-bulk-skip")
                                        .small()
                                        .ghost()
                                        .label("Skip All")
                                        .disabled(fx_locked)
                                        .when(fx_locked, |b| b.tooltip(fx_locked_reason))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_bulk_effect_action(
                                                BulkEffectMode::SkipAll,
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        )
                    }),
            )
            .when(plan.effects.len() > 5 || !effect_query.is_empty(), |col| {
                col.child(Input::new(&self.effect_search_input).small())
            })
            .child(
                theme::card()
                    .overflow_hidden()
                    .when(analyzing, |card| card.opacity(0.55))
                    .child(fx_body),
            );

        v_flex()
            .w_full()
            .max_w(px(920.))
            .mx_auto()
            .gap(px(20.))
            .when_some(self.report.as_ref(), |el, rep| {
                el.child(self.render_report_panel(rep, cx))
            })
            .when_some(self.render_downgrade_preview_card(cx), |el, card| {
                el.child(card)
            })
            .child(effects_section)
    }

    pub(super) fn render_downgrade_preview_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let mono = cx.theme().mono_font_family.clone();
        if self.downgrade_preview_loading && self.downgrade_preview.is_none() {
            return Some(
                theme::card().px(px(18.)).py(px(12.)).child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child("Scanning project for Premiere Pro version compatibility..."),
                ),
            );
        }

        if self.downgrade_preview.is_none()
            && let Some(err) = &self.downgrade_preview_error
        {
            return Some(
                theme::card()
                    .px(px(18.))
                    .py(px(12.))
                    .child(div().text_xs().text_color(theme::muted()).child(format!(
                        "Couldn't scan for version-specific features: {err}. The downgrade may still work; check the result in Premiere Pro."
                    ))),
            );
        }

        let preview = self.downgrade_preview.as_ref()?;

        let header_title = if preview.kind == "ir_export" {
            format!("Premiere Compatibility · → {}", preview.target_release)
        } else {
            format!(
                "Downgrade Preview · {} → {}",
                preview.source_release, preview.target_release
            )
        };

        let card_info_open = self.is_info_open("downgrade_preview_help");
        let card_info_text = if preview.kind == "ir_export" {
            format!(
                "Exporting to {} runs sparse-to-dense XML adaptation when targeting Premiere Pro 2025 (v43) or older. Click any row's info icon for feature details.",
                preview.target_release
            )
        } else {
            let sparse_note = if preview.sparse_reconstruction_needed {
                " Premiere Pro 2026+ sparse VideoComponentParam bounds (LowerBound/UpperBound) are reconstructed automatically so older versions open the project without reporting damage."
            } else {
                ""
            };
            format!(
                "Direct lossless downgrade saves a native copy preserving 100% of original XML, plugins, bins, effects, and workspaces without IR translation.{sparse_note} Click any row's info icon for details."
            )
        };

        let rows: Vec<_> = preview
            .items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let (tone, badge_label) = match item.impact {
                    nle_pipeline::DowngradeImpact::Loss => (PillTone::Red, "Will Be Lost"),
                    nle_pipeline::DowngradeImpact::Partial => (PillTone::Amber, "Partial"),
                    nle_pipeline::DowngradeImpact::AutoHandled => (PillTone::Green, "Auto-Handled"),
                };
                let title_with_count = if item.count > 0 {
                    format!("{} · {}×", item.feature, item.count)
                } else {
                    item.feature.clone()
                };
                let examples_inline = (!item.examples.is_empty()).then(|| item.examples.join(", "));
                let item_key = format!("dg_item_{}", item.code);
                let item_info_open = self.is_info_open(&item_key);
                let click_key = item_key.clone();

                v_flex()
                    .id(("dg-preview-item", idx))
                    .w_full()
                    .px(px(18.))
                    .py(px(10.))
                    .gap(px(6.))
                    .border_t_1()
                    .border_color(theme::row_divider())
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(theme::pill(badge_label, tone))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text())
                                            .child(title_with_count),
                                    )
                                    .when_some(examples_inline, |row, ex| {
                                        row.child(
                                            div()
                                                .min_w_0()
                                                .font_family(mono.clone())
                                                .text_xs()
                                                .text_color(theme::muted())
                                                .child(ex),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .flex_shrink_0()
                                    .child(theme::pill(
                                        format!("Requires {}+", item.introduced_in_release),
                                        PillTone::Neutral,
                                    ))
                                    .child(
                                        Button::new(("dg-item-info", idx))
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Info)
                                            .selected(item_info_open)
                                            .tooltip("Show details")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_info(&click_key, cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(item_info_open, |col| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::muted())
                                .child(item.detail.clone()),
                        )
                    })
            })
            .collect();

        let no_issues = preview.loss_count == 0 && preview.partial_count == 0;
        let scanning_note = self.downgrade_preview_loading.then_some("Updating...");

        Some(
            theme::card()
                .overflow_hidden()
                .child(
                    v_flex()
                        .w_full()
                        .px(px(18.))
                        .py(px(14.))
                        .gap(px(10.))
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child(header_title),
                                        )
                                        .child(
                                            Button::new("info-downgrade-preview")
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Info)
                                                .selected(card_info_open)
                                                .tooltip("About lossless Premiere Pro downgrading")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_info("downgrade_preview_help", cx);
                                                })),
                                        )
                                        .when_some(scanning_note, |row, note| {
                                            row.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::muted())
                                                    .child(note),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .when(preview.loss_count > 0, |row| {
                                            row.child(theme::pill(
                                                format!("{} May Be Lost", preview.loss_count),
                                                PillTone::Red,
                                            ))
                                        })
                                        .when(preview.partial_count > 0, |row| {
                                            row.child(theme::pill(
                                                format!("{} Partial", preview.partial_count),
                                                PillTone::Amber,
                                            ))
                                        })
                                        .when(preview.auto_handled_count > 0, |row| {
                                            row.child(theme::pill(
                                                format!(
                                                    "{} Auto-Handled",
                                                    preview.auto_handled_count
                                                ),
                                                PillTone::Green,
                                            ))
                                        })
                                        .when(no_issues, |row| {
                                            row.child(theme::pill(
                                                "No Known Feature Loss",
                                                PillTone::Green,
                                            ))
                                        }),
                                ),
                        )
                        .when(card_info_open, |card| {
                            card.child(self.render_info_callout(card_info_text))
                        }),
                )
                .when(!preview.items.is_empty(), |card| {
                    card.child(v_flex().w_full().children(rows))
                }),
        )
    }

    pub(super) fn render_production_workspace(
        &self,
        prod: &LoadedPremiereProduction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let can_downgrade = self.production_target_version < prod.version_info.project_version
            && self.production_target_version >= nle_pipeline::PREMIERE_FIRST_PRODUCTION_VERSION;

        v_flex()
            .w_full()
            .max_w(px(780.))
            .mx_auto()
            .gap(px(18.))
            .when_some(self.report.as_ref(), |el, rep| {
                el.child(self.render_report_panel(rep, cx))
            })
            .child(
                theme::card()
                    .px(px(22.))
                    .py(px(20.))
                    .gap(px(16.))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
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
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(px(17.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text())
                                                    .child(prod.name.clone()),
                                            )
                                            .child(theme::pill(
                                                if prod.is_folder {
                                                    "Premiere Pro Production"
                                                } else {
                                                    "Production Settings (.prodset)"
                                                },
                                                PillTone::Neutral,
                                            ))
                                            .child(theme::pill(
                                                prod.version_info.release_label.clone(),
                                                PillTone::Neutral,
                                            ))
                                            .child(
                                                Button::new("info-production-help")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(IconName::Info)
                                                    .selected(self.is_info_open("production_help"))
                                                    .tooltip("How Production downgrading works")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_info("production_help", cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(theme::muted())
                                            .child(prod.source_path.to_string_lossy().into_owned()),
                                    ),
                            ),
                    )
                    .when(self.is_info_open("production_help"), |card| {
                        card.child(self.render_info_callout(if prod.is_folder {
                            "Creates a complete copy of the Production folder, renames and re-encodes the .prodset settings (UTF-16LE for Premiere 2025 and older), downgrades every newer .prproj inside (reconstructing Premiere 2026 sparse parameter bounds), and leaves your original Production untouched."
                        } else {
                            "Rewrites mProjectVersion and mMinCompatibleProjectVersion in-place without re-escaping embedded XML and converts encoding (UTF-16LE for Premiere 2025 and older, UTF-8 for 2026+)."
                        }))
                    })
                    .when(prod.is_folder, |card| {
                        card.child(
                            h_flex()
                                .gap(px(8.))
                                .child(self.stat_box(
                                    prod.prproj_count.to_string(),
                                    "Projects (.prproj)",
                                    &mono,
                                ))
                                .child(self.stat_box(
                                    format!("v{}", prod.version_info.project_version),
                                    "Source Schema",
                                    &mono,
                                ))
                                .child(self.stat_box(
                                    prod.version_info
                                        .min_compatible_project_version
                                        .map(|v| format!("v{v}"))
                                        .unwrap_or_else(|| "—".into()),
                                    "Min Compatible",
                                    &mono,
                                )),
                        )
                    })
                    .when(!can_downgrade, |card| {
                        card.child(theme::separator()).child(
                            div()
                                .text_xs()
                                .text_color(theme::amber_text())
                                .child(format!(
                                    "Choose a target release older than {} in the header above (Premiere Pro 2020.1 / v38 is the oldest release that supports Productions).",
                                    prod.version_info.release_label
                                )),
                        )
                    }),
            )
            .when_some(self.render_downgrade_preview_card(cx), |col, card| {
                col.child(card)
            })
    }
}
