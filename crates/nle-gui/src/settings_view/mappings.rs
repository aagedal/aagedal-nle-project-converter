use super::SettingsView;
use super::types::{
    CustomActionKind, next_rule_id, quick_target_effects, quick_target_transitions,
    resolve_target_effect_id, target_input_value_for_rule,
};
use crate::actions::DismissOverlay;
use crate::settings::{AppSettings, AppSettingsGlobal};
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Enter, Escape, Input, MoveDown, MoveUp},
        select::Select,
        switch::Switch,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_effects::{CustomMappingRule, KnownNleItem, MappingAction, known_items_for_nle};

impl SettingsView {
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


    pub(super) fn render_mappings_section(
        &self,
        settings: &AppSettings,
        is_transition: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let all_known =
            known_items_for_nle(self.map_source_nle, self.map_target_nle, is_transition);
        let builder_card = self.render_mapping_builder_card(is_transition, &all_known, cx);
        let browse_card = self.render_known_catalog_card(settings, is_transition, &all_known, cx);
        let rules_card = self.render_saved_rules_card(settings, is_transition, cx);

        v_flex()
            .w_full()
            .gap(px(16.))
            .child(builder_card)
            .child(browse_card)
            .child(rules_card)
    }

    fn render_mapping_builder_card(
        &self,
        is_transition: bool,
        all_known: &[KnownNleItem],
        cx: &mut Context<Self>,
    ) -> Div {
        let is_map_to = self.map_action_kind == CustomActionKind::MapToEquivalent;
        let quick_targets = if is_transition {
            quick_target_transitions(self.map_target_nle)
        } else {
            quick_target_effects(self.map_target_nle)
        };
        let (card_title, card_desc, source_label, target_kind_label) = if is_transition {
            (
                "Add Default Transition Mapping",
                "Map NLE-specific transitions automatically across conversions — e.g. Premiere \"Whip\" → Resolve \"Push\" with a reminder to enable Motion Blur.",
                "Source Transition Name or Match Name (e.g. Whip, AE.Impact_Whip, Zoom Blur)",
                "Transition",
            )
        } else {
            (
                "Add Default Effect Mapping",
                "Override built-in effect mappings or define defaults for app-exclusive effects and plugins across conversions.",
                "Source Effect Name or Match Name (e.g. Essential Sound, AE.ADBE Tint)",
                "Effect",
            )
        };

        let mono = cx.theme().mono_font_family.clone();
        let source_suggestions = self.compute_source_suggestions(all_known, cx);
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

        self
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
                                    .text_color(theme::muted())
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
                                    .text_color(theme::muted())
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
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::surface())
                                        .shadow(theme::shadow::popover())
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
                                                    .py(px(7.))
                                                    .gap(px(8.))
                                                    .items_center()
                                                    .justify_between()
                                                    .cursor_pointer()
                                                    .when(i > 0, |row| {
                                                        row.border_t_1()
                                                            .border_color(theme::row_divider())
                                                    })
                                                    .when(is_hi, |row| {
                                                        row.bg(theme::surface_selected())
                                                    })
                                                    .hover(|s| s.bg(theme::surface_hover()))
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
                                                                    .text_color(theme::text())
                                                                    .child(
                                                                        item.display_name.clone(),
                                                                    ),
                                                            )
                                                            .when(show_pat, |row| {
                                                                row.child(
                                                                    div()
                                                                        .font_family(mono.clone())
                                                                        .text_size(px(10.5))
                                                                        .text_color(theme::muted())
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
                                                                        .text_color(theme::text())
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
                                    .text_color(theme::muted())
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
                                        .text_color(theme::muted())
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
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::surface())
                                            .shadow(theme::shadow::popover())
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
                                                            .py(px(7.))
                                                            .gap(px(8.))
                                                            .items_center()
                                                            .justify_between()
                                                            .cursor_pointer()
                                                            .when(i > 0, |row| {
                                                                row.border_t_1().border_color(
                                                                    theme::row_divider(),
                                                                )
                                                            })
                                                            .when(is_hi, |row| {
                                                                row.bg(theme::surface_selected())
                                                            })
                                                            .hover(|s| {
                                                                s.bg(theme::surface_hover())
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
                                                                    .text_color(theme::text())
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
                                                                                .text_color(
                                                                                    theme::text(),
                                                                                )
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
                                                    .text_color(theme::muted())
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
                                        .text_color(theme::muted())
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
                                        .text_color(theme::muted())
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
            )
    }
}
