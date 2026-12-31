use super::SettingsView;
use super::types::{CustomActionKind, next_rule_id, target_input_value_for_rule};
use crate::settings::AppSettings;
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Sizable as _, button::Button, h_flex, input::Input,
        scroll::ScrollableElement as _, v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::NleFormat;
use nle_effects::{CustomMappingRule, KnownNleItem, MappingAction};

impl SettingsView {
    pub(super) fn render_known_catalog_card(
        &self,
        settings: &AppSettings,
        is_transition: bool,
        all_known: &[KnownNleItem],
        cx: &mut Context<Self>,
    ) -> Div {
        let mono = cx.theme().mono_font_family.clone();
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
                    || item
                        .display_name
                        .to_ascii_lowercase()
                        .contains(&search_query)
                    || item
                        .match_pattern
                        .to_ascii_lowercase()
                        .contains(&search_query)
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
        self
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
                    .text_color(theme::muted())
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
                                    .rounded(px(theme::RADIUS_SM))
                                    .when(idx > 0, |row| {
                                        row.border_t_1().border_color(theme::row_divider())
                                    })
                                    .hover(|s| s.bg(theme::surface_hover()))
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
                                                            .text_color(theme::text())
                                                            .child(item.display_name.clone()),
                                                    )
                                                    .child(theme::pill(
                                                        item.kind_label.clone(),
                                                        PillTone::Neutral,
                                                    )),
                                            )
                                            .when(show_pattern, |col| {
                                                col.child(
                                                    div()
                                                        .font_family(mono.clone())
                                                        .text_size(px(10.5))
                                                        .text_color(theme::muted())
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
            })
    }

    pub(super) fn render_saved_rules_card(
        &self,
        settings: &AppSettings,
        is_transition: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let (saved_title, empty_label) = if is_transition {
            (
                "Saved Default Transition Mappings",
                "No custom transition mappings yet.",
            )
        } else {
            (
                "Saved Default Effect Mappings",
                "No custom effect mappings yet.",
            )
        };
        let filtered_rules: Vec<&CustomMappingRule> = settings
            .custom_mapping_rules
            .iter()
            .filter(|r| r.is_transition == is_transition)
            .collect();

        self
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
                            .text_color(theme::muted())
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
                            .px(px(6.))
                            .py(px(10.))
                            .border_t_1()
                            .border_color(theme::row_divider())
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
                                                    .text_color(theme::text())
                                                    .child(format!("\"{}\"", rule.source_pattern)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::green_text())
                                                    .child(action_desc),
                                            ),
                                    )
                                    .when(!rule.note.trim().is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::muted())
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
            })
    }
}
