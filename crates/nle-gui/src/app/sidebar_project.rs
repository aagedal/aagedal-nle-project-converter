use super::ConverterApp;
use super::helpers::format_timeline_spec;
use super::state::{SequenceSortOrder, visible_sequence_indices};
use crate::backend::LoadedProject;
use crate::terminology::{
    open_terminology_window, sequence_pair_callout, sequence_term, sequence_term_plural,
};
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        h_flex,
        input::Input,
        tooltip::Tooltip,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::{NleFormat, SequenceKind};
use std::collections::HashSet;
use std::path::Path;

impl ConverterApp {
    pub(super) fn render_sidebar_project_content(
        &self,
        loaded: &LoadedProject,
        cx: &mut Context<Self>,
    ) -> Div {
        let insp = &loaded.inspection;
        let mono = cx.theme().mono_font_family.clone();

        let seq_query = self
            .seq_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let visible_seq_indices = visible_sequence_indices(
            &insp.sequences,
            &loaded.project.sequences,
            &seq_query,
            self.seq_sort_order,
        );
        let filtered_seqs: Vec<_> = visible_seq_indices
            .into_iter()
            .map(|idx| (idx, &insp.sequences[idx]))
            .collect();

        let open_seq_set: HashSet<String> =
            loaded.project.open_sequence_ids().into_iter().collect();
        let active_seq_id = loaded.project.active_sequence_id().map(str::to_string);

        let sequence_rows = filtered_seqs.into_iter().map(|(idx, seq)| {
            let sid = seq.id.clone();
            let is_selected = self.selected_seq_ids.contains(&sid);
            let format_spec = format_timeline_spec(seq);
            let scan_word = if seq.interlaced {
                "interlaced"
            } else {
                "progressive"
            };
            let mut stats_parts: Vec<String> = vec![
                format!("V:{} ({})", seq.video_track_count, seq.video_clip_count),
                format!("A:{} ({})", seq.audio_track_count, seq.audio_clip_count),
            ];
            let mut stats_tooltip_parts: Vec<String> = vec![
                format!(
                    "{}×{} · {} fps ({scan_word})",
                    seq.width, seq.height, seq.fps_label
                ),
                format!(
                    "{} video track(s), {} clip(s)",
                    seq.video_track_count, seq.video_clip_count
                ),
                format!(
                    "{} audio track(s), {} clip(s)",
                    seq.audio_track_count, seq.audio_clip_count
                ),
            ];
            if let Some(raw_cs) = seq.color_space.as_deref().filter(|s| !s.trim().is_empty()) {
                stats_tooltip_parts.insert(1, raw_cs.to_string());
            }
            if seq.effect_count > 0 {
                stats_parts.push(format!("{} fx", seq.effect_count));
                stats_tooltip_parts.push(format!("{} effect(s)", seq.effect_count));
            }
            if seq.marker_count > 0 {
                stats_parts.push(format!("{} mk", seq.marker_count));
                stats_tooltip_parts.push(format!("{} marker(s)", seq.marker_count));
            }
            if seq.transition_count > 0 {
                stats_parts.push(format!("{} tr", seq.transition_count));
                stats_tooltip_parts.push(format!("{} transition(s)", seq.transition_count));
            }
            if seq.retimed_clip_count > 0 {
                stats_parts.push(format!("{} spd", seq.retimed_clip_count));
                stats_tooltip_parts.push(format!("{} retimed clip(s)", seq.retimed_clip_count));
            }
            if seq.nested_clip_count > 0 {
                stats_parts.push(format!("{} nest", seq.nested_clip_count));
                stats_tooltip_parts.push(format!("{} nested clip(s)", seq.nested_clip_count));
            }
            if seq.title_clip_count > 0 {
                stats_parts.push(format!("{} txt", seq.title_clip_count));
                stats_tooltip_parts.push(format!("{} title(s)", seq.title_clip_count));
            }
            if seq.adjustment_layer_count > 0 {
                stats_parts.push(format!("{} adj", seq.adjustment_layer_count));
                stats_tooltip_parts
                    .push(format!("{} adjustment layer(s)", seq.adjustment_layer_count));
            }
            if seq.subtitle_cue_count > 0 {
                stats_parts.push(format!(
                    "ST:{} ({})",
                    seq.subtitle_track_count, seq.subtitle_cue_count
                ));
                stats_tooltip_parts.push(format!(
                    "{} subtitle track(s), {} cue(s)",
                    seq.subtitle_track_count, seq.subtitle_cue_count
                ));
            }
            let meta_line = format!("{format_spec} · {}", stats_parts.join(" · "));
            let meta_tooltip = stats_tooltip_parts.join(" · ");

            let kind_badge = match seq.kind {
                SequenceKind::CompoundClip => {
                    Some(theme::pill("Compound", PillTone::Cyan).h(px(17.)).px(px(6.)).text_size(px(10.)))
                }
                SequenceKind::MulticamClip => {
                    Some(theme::pill("Multicam", PillTone::Purple).h(px(17.)).px(px(6.)).text_size(px(10.)))
                }
                SequenceKind::Timeline => None,
            };
            let is_open_in_source = open_seq_set.contains(&sid)
                || active_seq_id.as_deref() == Some(sid.as_str());
            let open_badge = is_open_in_source.then(|| {
                theme::pill("Open", PillTone::Green)
                    .h(px(17.))
                    .px(px(6.))
                    .text_size(px(10.))
                    .id(("seq-open-badge", idx))
                    .tooltip(|window, cx| {
                        Tooltip::new(
                            "Open in source project — transferred as the active timeline/sequence when converting",
                        )
                        .build(window, cx)
                    })
            });

            let sid_text = sid.clone();
            let full_seq_name = seq.name.clone();
            let duration_tc = seq.duration_tc.clone();

            h_flex()
                .id(("seq-row", idx))
                .w_full()
                .overflow_hidden()
                .items_start()
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(theme::RADIUS_SM))
                .hover(|s| s.bg(theme::surface_hover()))
                .child(
                    div().pt(px(2.)).child(
                        Checkbox::new(("seq-chk", idx))
                            .checked(is_selected)
                            .on_click(cx.listener(move |this, checked: &bool, window, cx| {
                                if *checked {
                                    this.selected_seq_ids.insert(sid.clone());
                                } else {
                                    this.selected_seq_ids.remove(&sid);
                                }
                                this.reanalyze_effects(window, cx);
                            })),
                    ),
                )
                .child(
                    v_flex()
                        .id(("seq-info", idx))
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.selected_seq_ids.contains(&sid_text) {
                                this.selected_seq_ids.remove(&sid_text);
                            } else {
                                this.selected_seq_ids.insert(sid_text.clone());
                            }
                            this.reanalyze_effects(window, cx);
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .id(("seq-name", idx))
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(12.5))
                                                .font_weight(if is_selected {
                                                    FontWeight::MEDIUM
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(if is_selected {
                                                    theme::text()
                                                } else {
                                                    theme::muted()
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(full_seq_name.clone())
                                                        .build(window, cx)
                                                })
                                                .child(seq.name.clone()),
                                        )
                                        .when_some(open_badge, |row, badge| row.child(badge))
                                        .when_some(kind_badge, |row, badge| row.child(badge)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(mono.clone())
                                        .text_size(px(10.5))
                                        .text_color(theme::muted())
                                        .child(duration_tc),
                                ),
                        )
                        .child(
                            div()
                                .id(("seq-meta", idx))
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .text_size(px(10.5))
                                .text_color(theme::muted())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(meta_tooltip.clone()).build(window, cx)
                                })
                                .child(meta_line),
                        ),
                )
        });

        let src_term_plural = sequence_term_plural(loaded.project.source_format);
        let src_term_plural_lower = src_term_plural.to_ascii_lowercase();
        let src_term = sequence_term(loaded.project.source_format);
        let tgt_term = sequence_term(self.target_format);
        let total_seq_count = insp.sequences.len();
        let non_empty_count = insp
            .sequences
            .iter()
            .filter(|s| s.duration_frames > 0)
            .count();
        let sort_order = self.seq_sort_order;
        let term_info_open = self.is_info_open("seq_terminology");
        let term_tooltip = format!(
            "NLE terminology: {src_term} ({}) → {tgt_term} ({})",
            loaded.project.source_format.display_name(),
            self.target_format.display_name(),
        );

        let project_title = insp
            .source_path
            .as_deref()
            .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
            .map(str::to_string)
            .unwrap_or_else(|| insp.name.clone());
        let project_path_tip = insp.source_path.clone();

        let auto_flat_target = matches!(
            self.target_format,
            NleFormat::OpenTimelineIo
                | NleFormat::Fcp7Xml
                | NleFormat::Edl
                | NleFormat::OpenShot
                | NleFormat::Shotcut
        );
        let limited_edl = self.target_format == NleFormat::Edl;
        let bins_label = if limited_edl {
            "Preserve bins (not in EDL)"
        } else {
            "Preserve nested project bins"
        };
        let unused_label = if limited_edl {
            "Preserve unused media (not in EDL)"
        } else {
            "Preserve unplaced bin media"
        };
        let grades_label = if limited_edl {
            "Translate color grades (not in EDL)"
        } else {
            "Translate color grades (Lumetri ↔ Resolve)"
        };
        let flatten_label = if auto_flat_target {
            "Flatten nested & multicam (auto)"
        } else {
            "Flatten nested, compound & multicam"
        };

        v_flex()
            .w_full()
            .gap(px(14.))
            // Compact project identity block (flat on sunken sidebar, no card box)
            .child(
                v_flex()
                    .w_full()
                    .px(px(8.))
                    .gap(px(4.))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("sidebar-project-title")
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .when_some(project_path_tip.clone(), |el, p| {
                                        el.tooltip(move |window, cx| {
                                            Tooltip::new(p.clone()).build(window, cx)
                                        })
                                    })
                                    .child(project_title),
                            )
                            .child(
                                Button::new("close-project-btn")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Close)
                                    .tooltip("Close project and return to start screen")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_close_project(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(format!(
                                "{} {} · {} bins · {} media",
                                insp.sequences.len(),
                                src_term_plural_lower,
                                insp.bin_count,
                                insp.media_count
                            )),
                    ),
            )
            // Media Linking flat row
            .when(insp.media_count > 0, |col| {
                let ((linked_count, missing_count, _), (proxy_linked, proxy_missing, _)) =
                    self.cached_effective_media_counts(loaded);
                let dot_color = if missing_count > 0 {
                    theme::amber()
                } else {
                    theme::green()
                };
                let summary_str = if insp.proxy_count > 0 {
                    format!(
                        "HiRes {linked_count}/{} · Proxy {proxy_linked}/{}",
                        linked_count + missing_count,
                        proxy_linked + proxy_missing
                    )
                } else if missing_count > 0 {
                    format!("{missing_count} missing · {linked_count} linked")
                } else {
                    format!("{linked_count} linked")
                };
                let is_active = self.show_media_link_overlay && !self.show_capcut_overlay;

                col.child(
                    h_flex()
                        .id("open-media-link")
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .gap(px(9.))
                        .items_center()
                        .rounded(px(theme::RADIUS_SM))
                        .cursor_pointer()
                        .when(is_active, |el| el.bg(theme::surface_selected()))
                        .when(!is_active, |el| {
                            el.hover(|s| s.bg(theme::surface_hover()))
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.media_link_cache = None;
                            if this.show_capcut_overlay {
                                this.show_capcut_overlay = false;
                                this.show_media_link_overlay = true;
                            } else {
                                this.show_media_link_overlay = !this.show_media_link_overlay;
                            }
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(theme::status_dot(dot_color))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text())
                                        .child("Media Linking"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(if missing_count > 0 {
                                            theme::amber_text()
                                        } else {
                                            theme::muted()
                                        })
                                        .truncate()
                                        .child(summary_str),
                                ),
                        )
                        .child(Icon::new(IconName::ChevronRight).xsmall().text_color(theme::muted())),
                )
            })
            .when(loaded.otioz_embedded_media_count > 0, |col| {
                col.child(
                    div()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::cyan_soft())
                        .text_size(px(11.))
                        .text_color(theme::cyan_text())
                        .child(format!(
                            "{} embedded .otioz media file(s) will be extracted alongside output.",
                            loaded.otioz_embedded_media_count
                        )),
                )
            })
            .child(theme::separator())
            // Timelines / Sequences section
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .w_full()
                            .px(px(8.))
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::muted())
                                            .child(format!(
                                                "{} ({}/{})",
                                                src_term_plural.to_uppercase(),
                                                self.selected_seq_ids.len(),
                                                total_seq_count
                                            )),
                                    )
                                    .child(
                                        Button::new("info-seq-terminology")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Info)
                                            .selected(term_info_open)
                                            .tooltip(term_tooltip)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_info("seq_terminology", cx);
                                            })),
                                    ),
                            )
                            .when(total_seq_count > 1, |row| {
                                row.child(
                                    Button::new("seq-sort-duration")
                                        .xsmall()
                                        .ghost()
                                        .selected(sort_order != SequenceSortOrder::ProjectOrder)
                                        .label(sort_order.button_label())
                                        .tooltip(sort_order.tooltip())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.seq_sort_order = this.seq_sort_order.next();
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .when(term_info_open, |col| {
                        let callout_text = sequence_pair_callout(
                            loaded.project.source_format,
                            self.target_format,
                        );
                        col.child(
                            v_flex()
                                .w_full()
                                .px(px(4.))
                                .gap(px(6.))
                                .child(self.render_info_callout(callout_text))
                                .child(
                                    h_flex().justify_end().child(
                                        Button::new("open-glossary-from-callout")
                                            .xsmall()
                                            .ghost()
                                            .label("Open NLE Glossary...")
                                            .on_click(|_, _, cx| {
                                                open_terminology_window(cx);
                                            }),
                                    ),
                                ),
                        )
                    })
                    .when(total_seq_count > 1, |col| {
                        col.child(
                            h_flex()
                                .w_full()
                                .px(px(6.))
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    Button::new("seq-select-all")
                                        .xsmall()
                                        .ghost()
                                        .label("All")
                                        .tooltip(format!(
                                            "Select all {total_seq_count} {src_term_plural_lower}"
                                        ))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.trigger_select_all_sequences(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("seq-select-non-empty")
                                        .xsmall()
                                        .ghost()
                                        .label("Non-Empty")
                                        .tooltip(format!(
                                            "Select only {src_term_plural_lower} with duration > 0 ({non_empty_count}/{total_seq_count})"
                                        ))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.trigger_select_non_empty_sequences(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("seq-select-none")
                                        .xsmall()
                                        .ghost()
                                        .label("None")
                                        .tooltip(format!(
                                            "Deselect all {src_term_plural_lower}"
                                        ))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.trigger_deselect_all_sequences(window, cx);
                                        })),
                                ),
                        )
                    })
                    .when(insp.sequences.len() > 5, |col| {
                        col.child(
                            div()
                                .px(px(4.))
                                .child(Input::new(&self.seq_search_input).small()),
                        )
                    })
                    .child(v_flex().w_full().gap(px(2.)).children(sequence_rows)),
            )
            .child(theme::separator())
            // Collapsible Conversion Options section
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .id("sidebar-options-toggle")
                            .w_full()
                            .px(px(8.))
                            .py(px(4.))
                            .items_center()
                            .justify_between()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::surface_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.options_expanded = !this.options_expanded;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::muted())
                                    .child("CONVERSION OPTIONS"),
                            )
                            .child(
                                Icon::new(if self.options_expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .xsmall()
                                .text_color(theme::muted()),
                            ),
                    )
                    .when(self.options_expanded, |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .px(px(8.))
                                .gap(px(8.))
                                .child(
                                    Checkbox::new("opt-bins")
                                        .checked(self.include_bins && !limited_edl)
                                        .disabled(limited_edl)
                                        .label(bins_label)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.include_bins = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("opt-unused-media")
                                        .checked(self.include_unused_media && !limited_edl)
                                        .disabled(limited_edl)
                                        .label(unused_label)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.include_unused_media = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("opt-lumetri")
                                        .checked(self.include_lumetri && !limited_edl)
                                        .disabled(limited_edl)
                                        .label(grades_label)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.include_lumetri = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("opt-markers")
                                        .checked(self.include_markers)
                                        .label("Preserve timeline markers")
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.include_markers = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("opt-colors")
                                        .checked(self.include_clip_colors)
                                        .label("Preserve clip label colors")
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.include_clip_colors = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("opt-fx-markers")
                                        .checked(self.inject_fx_markers)
                                        .label("Inject effect review markers")
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.inject_fx_markers = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("opt-flatten-nested")
                                        .checked(
                                            self.flatten_nested_and_multicam || auto_flat_target,
                                        )
                                        .disabled(auto_flat_target)
                                        .label(flatten_label)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.flatten_nested_and_multicam = *checked;
                                            cx.notify();
                                        })),
                                )
                                .when(loaded.otioz_embedded_media_count > 0, |opts| {
                                    opts.child(
                                        Checkbox::new("opt-extract-otioz")
                                            .checked(self.extract_bundle_media)
                                            .label(format!(
                                                "Extract {} embedded .otioz media",
                                                loaded.otioz_embedded_media_count
                                            ))
                                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                                this.extract_bundle_media = *checked;
                                                cx.notify();
                                            })),
                                    )
                                })
                                .when(limited_edl, |opts| {
                                    let selected_timelines = insp
                                        .sequences
                                        .iter()
                                        .filter(|s| {
                                            self.selected_seq_ids.contains(&s.id)
                                                && s.kind == SequenceKind::Timeline
                                        })
                                        .count();
                                    let edl_file_count = if selected_timelines > 0 {
                                        selected_timelines
                                    } else {
                                        self.selected_seq_ids.len()
                                    };
                                    opts.when(edl_file_count > 1, |opts| {
                                        opts.child(
                                            div()
                                                .w_full()
                                                .px(px(10.))
                                                .py(px(7.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::cyan_soft())
                                                .text_size(px(11.))
                                                .text_color(theme::cyan_text())
                                                .child(format!(
                                                    "EDL saves 1 timeline per file ({edl_file_count} .edl files)."
                                                )),
                                        )
                                    })
                                }),
                        )
                    }),
            )
    }

}
