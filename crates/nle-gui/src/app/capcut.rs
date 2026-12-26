use super::ConverterApp;
use super::helpers::{format_capcut_duration_us, format_capcut_modified_us};
use super::state::ActivePage;
use crate::backend;
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::Input,
        scroll::ScrollableElement as _,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};

impl ConverterApp {
    pub fn trigger_open_capcut_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.active_page == ActivePage::Settings {
            self.settings_view
                .update(cx, |view, cx| view.flush_pending_settings(cx));
        }
        self.active_page = ActivePage::Converter;
        self.show_media_link_overlay = false;
        self.show_capcut_overlay = true;
        self.error_msg = None;
        self.capcut_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        window.focus(&self.focus_handle, cx);
        self.scan_capcut_projects(window, cx);
    }

    pub(super) fn scan_capcut_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capcut_scan_epoch = self.capcut_scan_epoch.wrapping_add(1);
        let epoch = self.capcut_scan_epoch;
        self.capcut_scanning = true;
        let custom_root = self.capcut_custom_root.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let (searched_roots, first_existing_root, projects) = cx
                .background_executor()
                .spawn(async move {
                    let (searched, projects) = if let Some(root) = custom_root {
                        let projects = backend::discover_capcut_projects_in_root(&root);
                        (vec![root], projects)
                    } else {
                        let res = backend::discover_local_capcut_projects();
                        (res.searched_roots, res.projects)
                    };
                    let first_existing = searched.iter().find(|p| p.is_dir()).cloned();
                    (searched, first_existing, projects)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.capcut_scan_epoch == epoch {
                    this.capcut_scanning = false;
                    this.capcut_searched_roots = searched_roots;
                    this.capcut_first_existing_root = first_existing_root;
                    this.capcut_projects = projects;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn on_browse_capcut_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let start_dir = self
            .capcut_custom_root
            .clone()
            .or_else(|| self.capcut_searched_roots.first().cloned());

        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move { start_dir.filter(|p| p.is_dir()) })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new().set_title(
                "Select CapCut Projects Folder (com.lveditor.draft) or Single Project Folder",
            );
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let Some(handle) = dialog.pick_folder().await else {
                return;
            };
            let picked = handle.path().to_path_buf();
            let check_path = picked.clone();
            let is_single_project = cx
                .background_executor()
                .spawn(async move { backend::is_capcut_project_dir(&check_path) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.busy {
                    return;
                }
                if is_single_project {
                    this.show_capcut_overlay = false;
                    this.open_project_path(picked, window, cx);
                } else {
                    this.capcut_custom_root = Some(picked);
                    this.scan_capcut_projects(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn on_select_capcut_project(
        &mut self,
        entry: backend::CapCutProjectEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if entry.is_encrypted {
            self.error_msg = Some(format!(
                "CapCut project '{}' appears to be encrypted and cannot be read directly.",
                entry.name
            ));
            self.show_capcut_overlay = false;
            cx.notify();
            return;
        }
        self.show_capcut_overlay = false;
        self.open_project_path(entry.draft_dir, window, cx);
    }


    pub(super) fn render_capcut_overlay(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let query = self
            .capcut_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let total_count = self.capcut_projects.len();
        let filtered: Vec<backend::CapCutProjectEntry> = self
            .capcut_projects
            .iter()
            .filter(|entry| {
                if query.is_empty() {
                    return true;
                }
                entry.name.to_ascii_lowercase().contains(&query)
                    || entry
                        .draft_dir
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect();
        let has_custom_root = self.capcut_custom_root.is_some();

        let root_summary: String = if let Some(custom) = &self.capcut_custom_root {
            format!("Custom folder: {}", custom.display())
        } else if let Some(first_existing) = &self.capcut_first_existing_root {
            format!("Detected in: {}", first_existing.display())
        } else if let Some(first) = self.capcut_searched_roots.first() {
            format!("Default location: {}", first.display())
        } else {
            "Scanning local CapCut draft locations".to_string()
        };

        let body: AnyElement = if self.capcut_scanning {
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .py(px(48.))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .child("Scanning local CapCut projects..."),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(theme::muted())
                        .child(root_summary.clone()),
                )
                .into_any_element()
        } else if total_count == 0 {
            let searched_list = self.capcut_searched_roots.iter().map(|p| {
                div()
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(theme::muted())
                    .child(p.to_string_lossy().into_owned())
            });
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .px(px(28.))
                .py(px(40.))
                .child(
                    div()
                        .w(px(44.))
                        .h(px(44.))
                        .rounded(px(12.))
                        .bg(theme::surface_subtle())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::muted())
                        .child(Icon::new(IconName::FolderOpen)),
                )
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child("No local CapCut projects found"),
                )
                .child(
                    div()
                        .max_w(px(520.))
                        .text_xs()
                        .text_color(theme::muted())
                        .text_center()
                        .child(
                            "CapCut desktop automatically saves local drafts even on the Free plan. \
                             Browse to your CapCut drafts directory (com.lveditor.draft) or pick an individual project folder directly.",
                        ),
                )
                .when(!self.capcut_searched_roots.is_empty(), |col| {
                    col.child(
                        v_flex()
                            .w_full()
                            .max_w(px(580.))
                            .bg(theme::surface_subtle())
                            .rounded(px(theme::RADIUS_SM))
                            .px(px(12.))
                            .py(px(10.))
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::muted())
                                    .child("CHECKED LOCATIONS"),
                            )
                            .children(searched_list),
                    )
                })
                .child(
                    h_flex()
                        .gap(px(8.))
                        .pt(px(6.))
                        .child(
                            Button::new("capcut-empty-browse")
                                .primary()
                                .icon(IconName::FolderOpen)
                                .label("Browse CapCut Folder...")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_browse_capcut_folder(window, cx);
                                })),
                        )
                        .when(has_custom_root, |row| {
                            row.child(
                                Button::new("capcut-empty-reset")
                                    .label("Reset to Default")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.capcut_custom_root = None;
                                        this.scan_capcut_projects(window, cx);
                                    })),
                            )
                        }),
                )
                .into_any_element()
        } else if filtered.is_empty() {
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .py(px(40.))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::muted())
                        .child("No CapCut projects match your filter."),
                )
                .into_any_element()
        } else {
            let rows = filtered.into_iter().enumerate().map(|(idx, entry)| {
                let is_encrypted = entry.is_encrypted;
                let duration_str = format_capcut_duration_us(entry.duration_us);
                let modified_str = format_capcut_modified_us(entry.modified_us);
                let res_str = match (entry.width, entry.height) {
                    (Some(w), Some(h)) if w > 0 && h > 0 => Some(format!("{w}×{h}")),
                    _ => None,
                };
                let path_display = entry.draft_dir.to_string_lossy().into_owned();
                let cover_el: AnyElement = if let Some(cover) = &entry.cover_path {
                    div()
                        .w(px(84.))
                        .h(px(48.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(theme::surface_subtle())
                        .child(img(cover.clone()).w_full().h_full().object_fit(ObjectFit::Cover))
                        .into_any_element()
                } else {
                    div()
                        .w(px(84.))
                        .h(px(48.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .bg(theme::surface_subtle())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::muted())
                        .child(Icon::new(IconName::LayoutDashboard))
                        .into_any_element()
                };

                let entry_for_row = entry.clone();
                let entry_for_btn = entry.clone();

                h_flex()
                    .id(("capcut-proj-row", idx))
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .px(px(16.))
                    .py(px(12.))
                    .when(idx > 0, |row| {
                        row.border_t_1().border_color(theme::row_divider())
                    })
                    .when(!is_encrypted, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(theme::surface_hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.on_select_capcut_project(entry_for_row.clone(), window, cx);
                            }))
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(12.))
                            .child(cover_el)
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
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text())
                                                    .child(entry.name.clone()),
                                            )
                                            .when_some(res_str, |r, res| {
                                                r.child(theme::pill(res, PillTone::Neutral))
                                            })
                                            .when(!duration_str.is_empty(), |r| {
                                                r.child(theme::pill(duration_str, PillTone::Neutral))
                                            })
                                            .child(if is_encrypted {
                                                theme::pill("Encrypted", PillTone::Amber)
                                            } else {
                                                theme::pill("Ready", PillTone::Green)
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(10.))
                                            .when(!modified_str.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::muted())
                                                        .child(format!("Modified {modified_str}")),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(mono.clone())
                                                    .text_xs()
                                                    .text_color(theme::muted())
                                                    .child(path_display),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(("capcut-import-btn", idx))
                            .small()
                            .when(!is_encrypted, |btn| btn.primary())
                            .disabled(is_encrypted || self.busy)
                            .label(if is_encrypted { "Encrypted" } else { "Import" })
                            .when(is_encrypted, |btn| {
                                btn.tooltip(
                                    "This CapCut draft is encrypted and cannot be imported directly.",
                                )
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.on_select_capcut_project(entry_for_btn.clone(), window, cx);
                            })),
                    )
            });

            div()
                .id("capcut-project-list")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .w_full()
                        .pb(px(16.))
                        .child(theme::card().overflow_hidden().children(rows)),
                )
                .into_any_element()
        };

        v_flex()
            .id("capcut-overlay-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(920.))
            .mx_auto()
            .px(px(26.))
            .py(px(18.))
            .gap(px(14.))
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
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono)
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .child(root_summary),
                            )
                            .when(has_custom_root, |row| {
                                row.child(
                                    Button::new("capcut-reset-root")
                                        .small()
                                        .ghost()
                                        .label("Default Folder")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.capcut_custom_root = None;
                                            this.scan_capcut_projects(window, cx);
                                        })),
                                )
                            }),
                    )
                    .when(total_count > 0, |row| {
                        row.child(
                            div()
                                .w(px(220.))
                                .child(Input::new(&self.capcut_search_input).small()),
                        )
                    }),
            )
            .child(body)
    }
}
