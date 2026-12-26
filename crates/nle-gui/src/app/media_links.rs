use super::ConverterApp;
use super::state::{
    CachedMediaLinkRow, MediaLinkCache, MediaLinkCacheKey, MediaStatusFilter, MediaTimelineFilter,
};
use crate::backend;
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Sizable as _, VirtualListScrollHandle,
        button::Button,
        h_flex,
        scroll::{Scrollbar, ScrollbarMode},
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::{PathRelinkRule, RelinkTarget};
use std::rc::Rc;

/// Isolated virtualized media list view.
///
/// Owns its `VirtualListScrollHandle` so scroll events notify only this view
/// rather than invalidating sibling cached panes (`SidebarPane`, `MainHeaderPane`).
pub(super) struct MediaLinkListView {
    parent: WeakEntity<ConverterApp>,
    scroll_handle: VirtualListScrollHandle,
    rows: Rc<Vec<CachedMediaLinkRow>>,
    item_sizes: Rc<Vec<Size<Pixels>>>,
    empty_msg: SharedString,
    can_reset_filters: bool,
}

impl MediaLinkListView {
    pub(super) fn new(parent: WeakEntity<ConverterApp>) -> Self {
        Self {
            parent,
            scroll_handle: VirtualListScrollHandle::new(),
            rows: Rc::new(Vec::new()),
            item_sizes: Rc::new(Vec::new()),
            empty_msg: SharedString::default(),
            can_reset_filters: false,
        }
    }

    pub(super) fn set_data(
        &mut self,
        rows: Rc<Vec<CachedMediaLinkRow>>,
        item_sizes: Rc<Vec<Size<Pixels>>>,
        empty_msg: SharedString,
        can_reset_filters: bool,
    ) {
        self.rows = rows;
        self.item_sizes = item_sizes;
        self.empty_msg = empty_msg;
        self.can_reset_filters = can_reset_filters;
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.rows = Rc::new(Vec::new());
        self.item_sizes = Rc::new(Vec::new());
        self.empty_msg = SharedString::default();
        self.can_reset_filters = false;
        self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn render_row(
        &self,
        row: &CachedMediaLinkRow,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let media_idx = row.media_idx;
        let row_tooltip = row.row_tooltip.clone();
        let parent = self.parent.clone();

        h_flex()
            .id(("media-link-row", media_idx))
            .w_full()
            .h(row.row_height)
            .overflow_hidden()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(16.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::row_divider())
            .hover(|s| s.bg(theme::surface_hover()))
            .tooltip(move |window, cx| Tooltip::new(row_tooltip.clone()).build(window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.))
                            .child(theme::pill(row.status_label, row.status_tone))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child(row.name.clone()),
                            )
                            .when_some(row.companion_badge.clone(), |el, (lbl, tone)| {
                                el.child(theme::pill(lbl, tone))
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .child(row.res_fps.clone()),
                            )
                            .child(theme::pill(row.usage_label.clone(), row.usage_tone)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(theme::muted())
                            .child(row.orig_path_display.clone()),
                    )
                    .when_some(
                        row.rewritten_display.clone(),
                        |col, (display_line, exists)| {
                            let color = if exists {
                                theme::green_text()
                            } else {
                                theme::red_text()
                            };
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(color)
                                    .child(display_line),
                            )
                        },
                    ),
            )
            .when(row.can_locate, |el| {
                let locate_name = row.locate_name.clone();
                let locate_old_path = row.locate_old_path.clone();
                let default_target = row.default_target;
                el.child(
                    h_flex()
                        .id(("media-locate", media_idx))
                        .flex_shrink_0()
                        .h(px(26.))
                        .px(px(9.))
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::RADIUS_SM))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .hover(|s| s.bg(theme::surface_selected()).text_color(theme::text()))
                        .on_click(cx.listener(move |_, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(app) = parent.upgrade() {
                                app.update(cx, |this, cx| {
                                    this.on_locate_media_file(
                                        locate_name.clone(),
                                        locate_old_path.clone(),
                                        default_target,
                                        window,
                                        cx,
                                    );
                                });
                            }
                        }))
                        .child("Locate..."),
                )
            })
            .into_any_element()
    }
}

impl Render for MediaLinkListView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.rows.is_empty() {
            let parent = self.parent.clone();
            return v_flex()
                .size_full()
                .bg(theme::surface())
                .rounded(px(theme::RADIUS_CARD))
                .border_1()
                .border_color(theme::border())
                .items_center()
                .justify_center()
                .gap(px(8.))
                .p(px(28.))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::muted())
                        .child(self.empty_msg.clone()),
                )
                .when(self.can_reset_filters, |col| {
                    col.child(
                        Button::new("media-link-reset-filters")
                            .small()
                            .label("Reset Filters")
                            .on_click(move |_, window, cx| {
                                if let Some(app) = parent.upgrade() {
                                    app.update(cx, |this, cx| {
                                        this.reset_media_link_filters(window, cx);
                                    });
                                }
                            }),
                    )
                })
                .into_any_element();
        }

        let mono = cx.theme().mono_font_family.clone();
        let rows = Rc::clone(&self.rows);
        let item_sizes = Rc::clone(&self.item_sizes);

        // Crisp hairline frame (no multi-pass full-area blur BoxShadow over a large scroll viewport).
        div()
            .relative()
            .size_full()
            .bg(theme::surface())
            .rounded(px(theme::RADIUS_CARD))
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .child(
                v_virtual_list(
                    cx.entity().clone(),
                    "media-link-list-scroll",
                    item_sizes,
                    move |this, visible_range, _window, cx| {
                        visible_range
                            .filter_map(|row_ix| {
                                let row = rows.get(row_ix)?;
                                Some(this.render_row(row, &mono, cx))
                            })
                            .collect()
                    },
                )
                .size_full()
                .pr(px(10.))
                .track_scroll(&self.scroll_handle),
            )
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.scroll_handle)
                        .id("media-link-list-scrollbar")
                        .mode(ScrollbarMode::Always)
                        .viewport_from_layout(),
                ),
            )
            .into_any_element()
    }
}

impl ConverterApp {
    pub(super) fn ensure_media_link_cache(&mut self, cx: &mut Context<Self>) {
        if let Some(cache) = self.media_link_cache.as_ref()
            && cache.checked_app_epoch == self.app_notify_epoch
            && self.loaded.is_some()
        {
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            self.media_link_cache = None;
            return;
        };
        let tab = self.media_link_tab;
        let is_proxy = tab.is_proxy();
        let default_target = tab.default_target();
        let active_rules = self.active_relink_rules(cx);
        let rules_key: Vec<(String, String, RelinkTarget)> = active_rules
            .iter()
            .map(|r| (r.from_prefix.clone(), r.to_prefix.clone(), r.target))
            .collect();
        let search_query = self
            .media_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let selected_seq_ids = if self.media_timeline_filter == MediaTimelineFilter::SelectedTimelines
        {
            let mut ids: Vec<String> = self.selected_seq_ids.iter().cloned().collect();
            ids.sort();
            ids
        } else {
            Vec::new()
        };
        let key = MediaLinkCacheKey {
            project_epoch: self.project_epoch,
            verify_epoch: self.media_verify_epoch,
            media_verifying: self.media_verifying,
            tab,
            status_filter: self.media_status_filter,
            timeline_filter: self.media_timeline_filter.clone(),
            selected_seq_ids,
            search_query,
            rules: rules_key,
        };
        if let Some(cache) = self.media_link_cache.as_mut()
            && cache.key == key
        {
            cache.checked_app_epoch = self.app_notify_epoch;
            return;
        }

        let insp = &loaded.inspection;
        let ((hires_linked, hires_missing, hires_relinked), (proxy_linked, proxy_missing, proxy_relinked)) =
            self.cached_effective_media_counts(loaded);
        let (total_linked, total_missing, relinked_verified) = if is_proxy {
            (proxy_linked, proxy_missing, proxy_relinked)
        } else {
            (hires_linked, hires_missing, hires_relinked)
        };
        let tab_active_rules: Vec<PathRelinkRule> = active_rules
            .into_iter()
            .filter(|r| r.target.applies_to(is_proxy))
            .collect();
        let (relink_matched, relink_total) = backend::count_matching_relink_rules_for_target(
            &loaded.project,
            &tab_active_rules,
            is_proxy,
        );

        let mut scoped_total = 0usize;
        let mut scoped_linked = 0usize;
        let mut rows = Vec::new();
        let mut item_sizes = Vec::new();

        for (media_idx, m) in insp.media_preview.iter().enumerate() {
            if !self.media_matches_timeline_filter(loaded, &m.id) {
                continue;
            }
            if is_proxy
                && !m
                    .proxy_path
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty())
            {
                continue;
            }
            scoped_total += 1;
            let (hires_rw, hires_exists) = self.media_effective_status(m);
            let proxy_status = self.proxy_effective_status(m);
            let (orig_path_str, orig_exists, rewritten_opt, exists) = if is_proxy {
                let p = m.proxy_path.as_deref().unwrap_or("");
                let (rw, ex) = proxy_status.unwrap_or((None, false));
                (p, m.proxy_exists_on_disk, rw, ex)
            } else {
                (m.path.as_str(), m.exists_on_disk, hires_rw, hires_exists)
            };
            if exists {
                scoped_linked += 1;
            }

            let matches_status = match key.status_filter {
                MediaStatusFilter::All => true,
                MediaStatusFilter::Linked => exists,
                MediaStatusFilter::Missing => !exists,
            };
            if !matches_status {
                continue;
            }
            if !key.search_query.is_empty()
                && !m.name.to_ascii_lowercase().contains(&key.search_query)
                && !orig_path_str
                    .to_ascii_lowercase()
                    .contains(&key.search_query)
                && !rewritten_opt.is_some_and(|p| p.to_ascii_lowercase().contains(&key.search_query))
            {
                continue;
            }

            let row_height = if rewritten_opt.is_some() {
                px(88.)
            } else {
                px(68.)
            };
            let (status_label, status_tone) = if exists {
                if rewritten_opt.is_some() && !orig_exists {
                    ("Relinked", PillTone::Cyan)
                } else {
                    ("Linked", PillTone::Green)
                }
            } else if rewritten_opt.is_some() {
                ("Not Found", PillTone::Red)
            } else {
                ("Missing", PillTone::Amber)
            };

            let (companion_badge, companion_tip_line): (Option<(SharedString, PillTone)>, Option<String>) =
                if is_proxy {
                    let (lbl, tone) = if hires_exists {
                        (SharedString::from("HiRes ✓"), PillTone::Green)
                    } else {
                        (SharedString::from("HiRes ✗"), PillTone::Neutral)
                    };
                    let tip = if m.path.is_empty() {
                        "HiRes: (none)".to_string()
                    } else if let Some(rw) = hires_rw {
                        format!("HiRes (relinked): {rw}")
                    } else {
                        format!("HiRes: {}", m.path)
                    };
                    (Some((lbl, tone)), Some(tip))
                } else if let Some((prw, pex)) = proxy_status {
                    let (lbl, tone) = if pex {
                        (SharedString::from("Proxy ✓"), PillTone::Green)
                    } else {
                        (SharedString::from("Proxy ✗"), PillTone::Neutral)
                    };
                    let ppath = prw.or(m.proxy_path.as_deref()).unwrap_or("(none)");
                    let tip = if prw.is_some() {
                        format!("Proxy (relinked): {ppath}")
                    } else {
                        format!("Proxy: {ppath}")
                    };
                    (Some((lbl, tone)), Some(tip))
                } else {
                    (None, None)
                };

            let seq_names = loaded
                .media_sequence_names
                .get(&m.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let usage_label = match seq_names.len() {
                0 => SharedString::from("Unused"),
                1 => SharedString::from("1 timeline"),
                n => SharedString::from(format!("{n} timelines")),
            };
            let usage_tone = if seq_names.is_empty() {
                PillTone::Neutral
            } else {
                PillTone::Purple
            };

            let orig_path_display = if orig_path_str.is_empty() {
                SharedString::from("(no recorded path)")
            } else {
                SharedString::from(orig_path_str.to_string())
            };
            let rewritten_display = rewritten_opt.map(|rewritten| {
                let display_line = if exists {
                    SharedString::from(format!("✓ → {rewritten}"))
                } else {
                    SharedString::from(format!("✗ → {rewritten} (not found on disk)"))
                };
                (display_line, exists)
            });

            let mut tip_lines = Vec::with_capacity(5);
            tip_lines.push(m.name.clone());
            tip_lines.push(format!("Path: {orig_path_display}"));
            if let Some(rewritten) = rewritten_opt {
                tip_lines.push(format!("Relinked: {rewritten}"));
            }
            if let Some(comp_line) = companion_tip_line {
                tip_lines.push(comp_line);
            }
            if seq_names.is_empty() {
                tip_lines.push("Not used in any timeline (bin media only)".to_string());
            } else {
                tip_lines.push(format!("Used in: {}", seq_names.join(", ")));
            }
            let row_tooltip = SharedString::from(tip_lines.join("\n"));

            rows.push(CachedMediaLinkRow {
                media_idx,
                row_height,
                status_label,
                status_tone,
                name: SharedString::from(m.name.clone()),
                companion_badge,
                res_fps: SharedString::from(format!("{} · {} fps", m.resolution, m.fps_label)),
                usage_label,
                usage_tone,
                orig_path_display,
                rewritten_display,
                row_tooltip,
                can_locate: !orig_path_str.is_empty(),
                locate_name: m.name.clone(),
                locate_old_path: orig_path_str.to_string(),
                default_target,
            });
            item_sizes.push(size(px(0.), row_height));
        }

        let empty_msg: SharedString = if is_proxy && insp.proxy_count == 0 {
            "No proxy media paths are recorded in this project.".into()
        } else if is_proxy {
            "No proxy media files match the current filters.".into()
        } else {
            "No HiRes media files match the current filters.".into()
        };
        let can_reset_filters = (!is_proxy || insp.proxy_count > 0)
            && (key.status_filter != MediaStatusFilter::All
                || !key.search_query.is_empty()
                || key.timeline_filter != MediaTimelineFilter::All);

        let rows_rc = Rc::new(rows);
        let item_sizes_rc = Rc::new(item_sizes);
        self.media_list_view.update(cx, |list, _| {
            list.set_data(rows_rc, item_sizes_rc, empty_msg, can_reset_filters);
        });

        let scoped_missing = scoped_total.saturating_sub(scoped_linked);
        self.media_link_cache = Some(MediaLinkCache {
            checked_app_epoch: self.app_notify_epoch,
            key,
            total_linked,
            total_missing,
            relinked_verified,
            relink_matched,
            relink_total,
            scoped_total,
            scoped_linked,
            scoped_missing,
        });
    }

}
