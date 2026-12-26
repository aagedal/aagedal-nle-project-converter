use super::ConverterApp;
use super::state::MediaStatusFilter;
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        Disableable as _, IconName, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::Input,
        scroll::ScrollableElement as _,
        select::Select,
        tooltip::Tooltip,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::RelinkTarget;

impl ConverterApp {
    pub(super) fn render_media_link_overlay(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_media_link_cache(cx);
        let loaded = self
            .loaded
            .as_ref()
            .expect("media link overlay requires a loaded project");
        let tab = self.media_link_tab;
        let is_proxy = tab.is_proxy();
        let default_target = tab.default_target();
        let cache = self
            .media_link_cache
            .as_ref()
            .expect("media link cache populated");
        let total_linked = cache.total_linked;
        let total_missing = cache.total_missing;
        let relinked_verified = cache.relinked_verified;
        let relink_matched = cache.relink_matched;
        let relink_total = cache.relink_total;
        let scoped_total = cache.scoped_total;
        let scoped_linked = cache.scoped_linked;
        let scoped_missing = cache.scoped_missing;
        let has_tab_active_rules = cache
            .key
            .rules
            .iter()
            .any(|(_, _, t)| t.applies_to(is_proxy));

        let visible_rule_indices: Vec<usize> = self
            .relink_rows
            .iter()
            .enumerate()
            .filter_map(|(idx, r)| r.target.applies_to(is_proxy).then_some(idx))
            .collect();
        let relink_has_input = visible_rule_indices.len() > 1
            || visible_rule_indices.iter().any(|&idx| {
                let r = &self.relink_rows[idx];
                !r.from.read(cx).value().trim().is_empty()
                    || !r.to.read(cx).value().trim().is_empty()
            });
        let detected_prefix = if is_proxy {
            loaded.detected_proxy_prefix.clone()
        } else {
            loaded.detected_prefix.clone()
        };
        let show_remove = self.relink_rows.len() > 1;
        let rules_info_open = self.is_info_open("media_link_rules_help");
        let status_filter = self.media_status_filter;

        let relink_input_rows: Vec<AnyElement> = visible_rule_indices
            .iter()
            .map(|&idx| {
                let row = &self.relink_rows[idx];
                let rf = &row.from;
                let rt = &row.to;
                let row_target = row.target;
                let from_nonempty = !rf.read(cx).value().trim().is_empty();
                let to_nonempty = !rt.read(cx).value().trim().is_empty();
                let rule_complete = from_nonempty && to_nonempty;
                let scope_tone = match row_target {
                    RelinkTarget::HiRes => PillTone::Neutral,
                    RelinkTarget::Proxy => PillTone::Purple,
                    RelinkTarget::All => PillTone::Cyan,
                };
                let scope_tip = match row_target {
                    RelinkTarget::HiRes => {
                        "Applies to HiRes media only — click to cycle scope (HiRes → Proxy → Both)"
                    }
                    RelinkTarget::Proxy => {
                        "Applies to Proxy media only — click to cycle scope (Proxy → Both → HiRes)"
                    }
                    RelinkTarget::All => {
                        "Applies to both HiRes & Proxy media — click to cycle scope (Both → HiRes → Proxy)"
                    }
                };
                let row_badge: AnyElement = if !rule_complete {
                    div()
                        .w(px(92.))
                        .flex_shrink_0()
                        .text_center()
                        .text_xs()
                        .text_color(theme::muted())
                        .child(if from_nonempty || to_nonempty {
                            "Incomplete"
                        } else {
                            "—"
                        })
                        .into_any_element()
                } else if self.media_verifying {
                    div()
                        .w(px(92.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .child(theme::pill("Checking...", PillTone::Neutral))
                        .into_any_element()
                } else {
                    let stats = self
                        .media_rule_stats
                        .get(idx)
                        .cloned()
                        .unwrap_or_default();
                    let (tab_matched, tab_verified) = stats.for_tab(is_proxy);
                    let tab_kind_label = if is_proxy { "proxy" } else { "HiRes" };
                    let (label, tone, tip) = if tab_matched == 0 {
                        (
                            "No match".to_string(),
                            PillTone::Red,
                            format!("No {tab_kind_label} paths match this From prefix"),
                        )
                    } else if tab_verified == tab_matched {
                        (
                            format!("{tab_verified} found"),
                            PillTone::Green,
                            format!(
                                "All {tab_verified} matched {tab_kind_label} file(s) verified on disk"
                            ),
                        )
                    } else if tab_verified > 0 {
                        let missing_n = tab_matched.saturating_sub(tab_verified);
                        (
                            format!("{tab_verified}/{tab_matched} found"),
                            PillTone::Cyan,
                            format!(
                                "{tab_verified} of {tab_matched} matched {tab_kind_label} file(s) found on disk ({missing_n} not found at target)"
                            ),
                        )
                    } else {
                        (
                            format!("0/{tab_matched} found"),
                            PillTone::Red,
                            format!(
                                "Rule matched {tab_matched} {tab_kind_label} path(s), but 0 files exist at the target location on disk"
                            ),
                        )
                    };
                    div()
                        .id(("relink-rule-status", idx))
                        .w(px(92.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(theme::pill(label, tone))
                        .into_any_element()
                };

                h_flex()
                    .id(("relink-row", idx))
                    .w_full()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(("relink-scope", idx))
                            .w(px(58.))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |window, cx| Tooltip::new(scope_tip).build(window, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cycle_relink_row_target(idx, cx);
                            }))
                            .child(theme::pill(row_target.label(), scope_tone)),
                    )
                    .child(div().flex_1().min_w_0().child(Input::new(rf).small()))
                    .child(div().flex_1().min_w_0().child(Input::new(rt).small()))
                    .child(
                        Button::new(("relink-browse", idx))
                            .small()
                            .ghost()
                            .icon(IconName::FolderOpen)
                            .tooltip("Choose destination folder for To prefix")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.on_browse_relink_to(idx, window, cx);
                            })),
                    )
                    .child(row_badge)
                    .when(show_remove, |row_el| {
                        row_el.child(
                            Button::new(("relink-remove", idx))
                                .small()
                                .ghost()
                                .icon(IconName::Close)
                                .tooltip("Remove relink rule")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_relink_row(idx, window, cx);
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        // Render without `.cached(...)` because `ensure_media_link_cache` pushes updated rows
        // into `media_list_view` during `ConverterApp::render` (`DrawPhase::Prepaint`); scrolling
        // still skips cached `SidebarPane` and `MainHeaderPane` siblings.
        let list_body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.media_list_view.clone());

        v_flex()
            .id("media-link-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(1020.))
            .mx_auto()
            .px(px(26.))
            .py(px(18.))
            .gap(px(14.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(6.))
                    .child(theme::pill(
                        format!("{total_linked} Linked"),
                        PillTone::Green,
                    ))
                    .when(relinked_verified > 0, |row| {
                        row.child(theme::pill(
                            format!("{relinked_verified} Relinked"),
                            PillTone::Cyan,
                        ))
                    })
                    .when(total_missing > 0, |row| {
                        row.child(theme::pill(
                            format!("{total_missing} Missing"),
                            PillTone::Amber,
                        ))
                    }),
            )
            .child(
                theme::card()
                    .px(px(16.))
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
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text())
                                            .child(if is_proxy {
                                                "Proxy Path Prefix Rules"
                                            } else {
                                                "HiRes Path Prefix Rules"
                                            }),
                                    )
                                    .child(
                                        Button::new("info-relink")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Info)
                                            .selected(rules_info_open)
                                            .tooltip("How HiRes & Proxy path relinking works")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_info("media_link_rules_help", cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("relink-search-folder")
                                            .primary()
                                            .small()
                                            .icon(IconName::FolderOpen)
                                            .disabled(
                                                self.media_folder_scanning || total_missing == 0,
                                            )
                                            .label(if self.media_folder_scanning {
                                                "Searching..."
                                            } else {
                                                "Search Folder..."
                                            })
                                            .tooltip(if total_missing == 0 {
                                                if is_proxy {
                                                    "All proxy media is already linked (or no proxies in project)"
                                                } else {
                                                    "All HiRes project media is already linked on disk"
                                                }
                                            } else if is_proxy {
                                                "Recursively search a folder for missing proxy files (leaves HiRes paths untouched)"
                                            } else {
                                                "Recursively search a folder for missing HiRes media files (leaves proxy paths untouched)"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.on_search_folder_for_media(window, cx);
                                            })),
                                    )
                                    .when_some(detected_prefix, |row, prefix| {
                                        let prefix_click = prefix.clone();
                                        row.child(
                                            Button::new("relink-use-detected")
                                                .small()
                                                .ghost()
                                                .label("Use Detected Prefix")
                                                .tooltip(format!(
                                                    "Fill From prefix with: {prefix}"
                                                ))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.apply_detected_relink_prefix(
                                                            prefix_click.clone(),
                                                            default_target,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                    })
                                    .child(
                                        Button::new("relink-add")
                                            .small()
                                            .ghost()
                                            .label("+ Rule")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.add_relink_row(
                                                    String::new(),
                                                    String::new(),
                                                    default_target,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .when(relink_has_input, |row| {
                                        row.child(
                                            Button::new("relink-clear")
                                                .small()
                                                .ghost()
                                                .label("Clear")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.clear_relink_rows_for_tab(
                                                            tab, window, cx,
                                                        );
                                                    },
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .when(rules_info_open, |panel| {
                        panel.child(self.render_info_callout(
                            "HiRes and Proxy relinking are kept separate so relinking local proxy files never overwrites HiRes paths (and proxies remain attached as proxies in exported projects). Click a rule's Scope badge to switch between HiRes, Proxy, or Both.",
                        ))
                    })
                    .when_some(
                        self.media_relink_feedback.clone(),
                        |panel, (tone, msg)| {
                            let (bg, fg) = match tone {
                                PillTone::Green => (theme::green_soft(), theme::green_text()),
                                PillTone::Cyan => (theme::cyan_soft(), theme::cyan_text()),
                                PillTone::Amber => (theme::amber_soft(), theme::amber_text()),
                                PillTone::Red => (theme::red_soft(), theme::red_text()),
                                PillTone::Purple => (theme::purple_soft(), theme::purple_text()),
                                PillTone::Neutral => (theme::surface_subtle(), theme::muted()),
                            };
                            panel.child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(bg)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(msg),
                                    )
                                    .when(!self.media_folder_scanning, |row| {
                                        row.child(
                                            Button::new("relink-feedback-dismiss")
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Close)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.media_relink_feedback = None;
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                        },
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(6.))
                            .child(
                                div()
                                    .w(px(58.))
                                    .flex_shrink_0()
                                    .text_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::muted())
                                    .child("Scope"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::muted())
                                    .child("From prefix"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::muted())
                                    .child("To prefix"),
                            )
                            .child(div().w(px(28.)))
                            .child(
                                div()
                                    .w(px(92.))
                                    .flex_shrink_0()
                                    .text_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::muted())
                                    .child("Match"),
                            )
                            .when(show_remove, |row| row.child(div().w(px(28.)))),
                    )
                    .child(if relink_input_rows.is_empty() {
                        div()
                            .w_full()
                            .py(px(6.))
                            .text_xs()
                            .text_color(theme::muted())
                            .child(if is_proxy {
                                "No proxy relink rules yet — click Search Folder... or + Rule to relink proxy media."
                            } else {
                                "No HiRes relink rules yet — click Search Folder... or + Rule to relink HiRes media."
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .id("relink-rules-scroll")
                            .w_full()
                            .max_h(px(156.))
                            .gap(px(6.))
                            .overflow_y_scrollbar()
                            .children(relink_input_rows)
                            .into_any_element()
                    })
                    .when(has_tab_active_rules, |panel| {
                        let total_rule_matched: usize = visible_rule_indices
                            .iter()
                            .filter_map(|&idx| self.media_rule_stats.get(idx))
                            .map(|s| s.for_tab(is_proxy).0)
                            .sum();
                        let total_rule_verified: usize = visible_rule_indices
                            .iter()
                            .filter_map(|&idx| self.media_rule_stats.get(idx))
                            .map(|s| s.for_tab(is_proxy).1)
                            .sum();
                        let path_kind = if is_proxy { "proxy" } else { "HiRes media" };
                        let (color, label) = if self.media_verifying {
                            (
                                theme::muted(),
                                format!(
                                    "Checking {relink_matched} of {relink_total} {path_kind} path(s) on disk..."
                                ),
                            )
                        } else if relink_matched == 0 {
                            (
                                theme::red_text(),
                                format!(
                                    "No match — 0 of {relink_total} {path_kind} paths match active rules"
                                ),
                            )
                        } else if total_rule_verified == total_rule_matched
                            && total_rule_matched > 0
                        {
                            (
                                theme::green_text(),
                                format!(
                                    "Match found — all {total_rule_verified} of {total_rule_matched} rewritten path(s) verified on disk"
                                ),
                            )
                        } else if total_rule_verified > 0 {
                            let missing_n =
                                total_rule_matched.saturating_sub(total_rule_verified);
                            (
                                theme::cyan_text(),
                                format!(
                                    "Partial match — {total_rule_verified} of {total_rule_matched} rewritten path(s) found on disk ({missing_n} not found)"
                                ),
                            )
                        } else {
                            (
                                theme::red_text(),
                                format!(
                                    "No files found at target — {total_rule_matched} path(s) matched rules, but 0 exist on disk"
                                ),
                            )
                        };
                        panel.child(div().text_xs().text_color(color).child(label))
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(
                        theme::segmented_track()
                            .child(
                                theme::segment_item(
                                    "media-filter-all",
                                    format!("All ({scoped_total})"),
                                    status_filter == MediaStatusFilter::All,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.media_status_filter = MediaStatusFilter::All;
                                    this.media_list_view
                                        .update(cx, |list, cx| list.scroll_to_top(cx));
                                    cx.notify();
                                })),
                            )
                            .child(
                                theme::segment_item(
                                    "media-filter-linked",
                                    format!("Linked ({scoped_linked})"),
                                    status_filter == MediaStatusFilter::Linked,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.media_status_filter =
                                        if this.media_status_filter == MediaStatusFilter::Linked {
                                            MediaStatusFilter::All
                                        } else {
                                            MediaStatusFilter::Linked
                                        };
                                    this.media_list_view
                                        .update(cx, |list, cx| list.scroll_to_top(cx));
                                    cx.notify();
                                })),
                            )
                            .child(
                                theme::segment_item(
                                    "media-filter-missing",
                                    format!("Missing ({scoped_missing})"),
                                    status_filter == MediaStatusFilter::Missing,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.media_status_filter =
                                        if this.media_status_filter == MediaStatusFilter::Missing {
                                            MediaStatusFilter::All
                                        } else {
                                            MediaStatusFilter::Missing
                                        };
                                    this.media_list_view
                                        .update(cx, |list, cx| list.scroll_to_top(cx));
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::muted())
                                            .child("Timeline:"),
                                    )
                                    .child(
                                        div().w(px(210.)).child(
                                            Select::new(&self.media_timeline_select).small(),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(195.))
                                    .child(Input::new(&self.media_search_input).small()),
                            ),
                    ),
            )
            .child(list_body)
    }

}
