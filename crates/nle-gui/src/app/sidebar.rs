use super::ConverterApp;
use super::helpers::shortcut_hint_badge;
use super::state::ActivePage;
use crate::about::open_about_window;
use crate::actions::{OPEN_CAPCUT_KEYSTROKE, OPEN_PROJECT_KEYSTROKE, SETTINGS_KEYSTROKE};
use crate::assets;
use crate::settings::AppAppearance;
use crate::settings_view::SettingsSection;
use crate::terminology::open_terminology_window;
use crate::theme;
use gpui_kit::{
    component::{
        Disableable as _, Icon, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::NleFormat;
use std::path::PathBuf;

impl ConverterApp {
    pub(super) fn sidebar_nav_row(
        id: impl Into<ElementId>,
        icon: IconName,
        label: impl Into<SharedString>,
        active: bool,
        trailing: Option<AnyElement>,
    ) -> Stateful<Div> {
        h_flex()
            .id(id)
            .w_full()
            .h(px(32.))
            .px(px(10.))
            .gap(px(9.))
            .items_center()
            .rounded(px(theme::RADIUS_SM))
            .cursor_pointer()
            .when(active, |el| {
                el.bg(theme::surface_selected()).text_color(theme::text())
            })
            .when(!active, |el| {
                el.text_color(theme::sidebar_text())
                    .hover(|s| s.bg(theme::surface_hover()).text_color(theme::text()))
            })
            .child(Icon::new(icon).small().text_color(if active {
                theme::text()
            } else {
                theme::muted()
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(label.into()),
            )
            .when_some(trailing, |row, el| row.child(el))
    }

    pub(super) fn render_sidebar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let settings = self.current_settings(cx);
        let in_settings = self.active_page == ActivePage::Settings;
        let show_hints = settings.show_shortcut_hints;
        let left_inset = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            px(80.)
        } else {
            px(12.)
        };

        let appearance_icon = match settings.appearance {
            AppAppearance::Light => IconName::Sun,
            AppAppearance::Dark => IconName::Moon,
            AppAppearance::System => IconName::Palette,
        };
        let appearance_tip = format!(
            "Appearance: {} (click to cycle System / Light / Dark)",
            settings.appearance.label()
        );

        let top_bar = self
            .decorate_drag_header("sidebar-top-bar", cx)
            .pl(left_inset)
            .pr(px(10.))
            .child(div().flex_1())
            .child(
                h_flex()
                    .items_center()
                    .gap(px(2.))
                    .when(
                        !in_settings && (self.loaded.is_some() || self.loaded_production.is_some()),
                        |row| {
                            row.child(
                                Button::new("sidebar-quick-open")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::FolderOpen)
                                    .tooltip("Open another project...")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_open_file(window, cx);
                                    })),
                            )
                        },
                    )
                    .child(
                        Button::new("sidebar-collapse-btn")
                            .xsmall()
                            .ghost()
                            .icon(IconName::PanelLeftClose)
                            .tooltip("Hide sidebar")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_open = false;
                                cx.notify();
                            })),
                    ),
            );

        let body: AnyElement = if in_settings {
            let active_sec = self.settings_view.read(cx).active_section();
            let nav_rows = SettingsSection::ALL.iter().enumerate().map(
                |(idx, &(section, title, _, ref icon))| {
                    Self::sidebar_nav_row(
                        ("sidebar-settings-sec", idx),
                        icon.clone(),
                        title,
                        active_sec == section,
                        None,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_view.update(cx, |view, cx| {
                            view.set_section(section, cx);
                        });
                        cx.notify();
                    }))
                },
            );
            v_flex()
                .w_full()
                .gap(px(12.))
                .child(
                    Self::sidebar_nav_row(
                        "sidebar-back-converter",
                        IconName::ArrowLeft,
                        "Back to Converter",
                        false,
                        None,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_settings(window, cx);
                    })),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(2.))
                        .child(
                            div()
                                .px(px(10.))
                                .pb(px(4.))
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::muted())
                                .child("SETTINGS"),
                        )
                        .children(nav_rows),
                )
                .into_any_element()
        } else if let Some(loaded) = &self.loaded {
            self.render_sidebar_project_content(loaded, cx)
                .into_any_element()
        } else if let Some(prod) = &self.loaded_production {
            v_flex()
                .w_full()
                .gap(px(14.))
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
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text())
                                        .child(prod.name.clone()),
                                )
                                .child(
                                    Button::new("sidebar-close-prod")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Close)
                                        .tooltip("Close production")
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.trigger_close_project(window, cx);
                                        })),
                                ),
                        )
                        .child(div().text_size(px(11.5)).text_color(theme::muted()).child(
                            if prod.is_folder {
                                format!(
                                    "{} · {} .prproj file(s)",
                                    prod.version_info.release_label, prod.prproj_count
                                )
                            } else {
                                format!("{} · .prodset settings", prod.version_info.release_label)
                            },
                        )),
                )
                .child(theme::separator())
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(2.))
                        .child(
                            Self::sidebar_nav_row(
                                "sidebar-prod-open",
                                IconName::FolderOpen,
                                "Open Another Project...",
                                false,
                                None,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.on_open_file(window, cx);
                                },
                            )),
                        )
                        .child(
                            Self::sidebar_nav_row(
                                "sidebar-prod-capcut",
                                IconName::LayoutDashboard,
                                "CapCut Projects...",
                                self.show_capcut_overlay,
                                None,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.trigger_open_capcut_overlay(window, cx);
                                },
                            )),
                        ),
                )
                .into_any_element()
        } else {
            // Start screen sunken sidebar: Quiet-style app identity, primary actions, and recent files
            let recent_projects = settings.recent_projects;
            let recent_rows = recent_projects.iter().enumerate().map(|(idx, raw_path)| {
                let path_buf = PathBuf::from(raw_path);
                let file_name = path_buf
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(raw_path)
                    .to_string();
                let fmt_badge = path_buf
                    .extension()
                    .and_then(|s| s.to_str())
                    .and_then(NleFormat::from_extension)
                    .map(|f| f.short_name())
                    .unwrap_or_else(|| {
                        if raw_path.contains("com.lveditor.draft")
                            || file_name.eq_ignore_ascii_case("draft_info.json")
                            || file_name.eq_ignore_ascii_case("draft_content.json")
                        {
                            "CapCut"
                        } else {
                            "Project"
                        }
                    });
                let click_path = path_buf.clone();
                let tip_path = raw_path.clone();

                Self::sidebar_nav_row(
                    ("recent-proj", idx),
                    IconName::File,
                    file_name,
                    false,
                    Some(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child(fmt_badge)
                            .into_any_element(),
                    ),
                )
                .tooltip(move |window, cx| Tooltip::new(tip_path.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_project_path(click_path.clone(), window, cx);
                }))
            });

            v_flex()
                .w_full()
                .gap(px(14.))
                .child(
                    h_flex()
                        .w_full()
                        .px(px(10.))
                        .pt(px(2.))
                        .items_center()
                        .gap(px(9.))
                        .child(
                            img(assets::APP_ICON_ASSET)
                                .w(px(20.))
                                .h(px(20.))
                                .rounded(px(5.)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child("Aagedal NLE"),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(2.))
                        .child(
                            Self::sidebar_nav_row(
                                "sidebar-open-file",
                                IconName::FolderOpen,
                                "Open Project...",
                                false,
                                show_hints
                                    .then(|| shortcut_hint_badge(OPEN_PROJECT_KEYSTROKE, false))
                                    .flatten()
                                    .map(|el| el.into_any_element()),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.on_open_file(window, cx);
                                },
                            )),
                        )
                        .child(
                            Self::sidebar_nav_row(
                                "sidebar-open-folder",
                                IconName::Folder,
                                "Open Bundle / Production...",
                                false,
                                None,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.on_open_folder(window, cx);
                                },
                            )),
                        )
                        .child(
                            Self::sidebar_nav_row(
                                "sidebar-open-capcut",
                                IconName::LayoutDashboard,
                                "CapCut Projects...",
                                self.show_capcut_overlay,
                                show_hints
                                    .then(|| shortcut_hint_badge(OPEN_CAPCUT_KEYSTROKE, false))
                                    .flatten()
                                    .map(|el| el.into_any_element()),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.trigger_open_capcut_overlay(window, cx);
                                },
                            )),
                        ),
                )
                .when(!recent_projects.is_empty(), |col| {
                    col.child(
                        v_flex()
                            .w_full()
                            .gap(px(3.))
                            .child(
                                h_flex()
                                    .w_full()
                                    .px(px(10.))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::muted())
                                            .child("RECENT"),
                                    )
                                    .child(
                                        Button::new("recent-clear")
                                            .xsmall()
                                            .ghost()
                                            .label("Clear")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_recent_projects(cx);
                                            })),
                                    ),
                            )
                            .child(v_flex().w_full().gap(px(1.)).children(recent_rows)),
                    )
                })
                .into_any_element()
        };

        // Pinned Quiet-style sidebar footer
        let footer = h_flex()
            .w_full()
            .flex_shrink_0()
            .px(px(10.))
            .py(px(8.))
            .border_t_1()
            .border_color(theme::row_divider())
            .items_center()
            .justify_between()
            .gap(px(4.))
            .child(
                div().flex_1().min_w_0().child(
                    Self::sidebar_nav_row(
                        "sidebar-footer-settings",
                        IconName::Settings,
                        "Settings",
                        in_settings,
                        (show_hints && !in_settings)
                            .then(|| shortcut_hint_badge(SETTINGS_KEYSTROKE, false))
                            .flatten()
                            .map(|el| el.into_any_element()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_settings_in_window(window, cx);
                    })),
                ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        Button::new("sidebar-glossary")
                            .xsmall()
                            .ghost()
                            .icon(IconName::BookOpen)
                            .tooltip("NLE Terminology Guide (Sequence vs. Timeline vs. Project)")
                            .on_click(|_, _, cx| {
                                open_terminology_window(cx);
                            }),
                    )
                    .child(
                        Button::new("sidebar-appearance")
                            .xsmall()
                            .ghost()
                            .icon(appearance_icon)
                            .tooltip(appearance_tip)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cycle_appearance(window, cx);
                            })),
                    )
                    .child(
                        Button::new("sidebar-about")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Info)
                            .tooltip("About Aagedal NLE Project Converter")
                            .on_click(|_, _, cx| {
                                open_about_window(cx);
                            }),
                    ),
            );

        v_flex()
            .id("quiet-sidebar")
            .w(px(theme::SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(theme::sidebar_bg())
            .child(top_bar)
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(10.))
                            .pt(px(4.))
                            .pb(px(16.))
                            .child(body),
                    ),
            )
            .child(footer)
    }
}
