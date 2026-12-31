use super::ConverterApp;
use super::helpers::shortcut_hint_badge;
use super::state::{ActivePage, MediaLinkTab};
use crate::actions::CONVERT_KEYSTROKE;
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        Disableable as _, Icon, IconName, InteractiveElementExt as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::Input,
        select::Select,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::NleFormat;

impl ConverterApp {
    pub(super) fn decorate_drag_header(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        h_flex()
            .id(id)
            .w_full()
            .h(px(theme::HEADER_HEIGHT))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .window_control_area(WindowControlArea::Drag)
            .when(cfg!(target_os = "macos"), |el| {
                el.on_double_click(|_, window, _| window.titlebar_double_click())
            })
            .when(cfg!(target_os = "linux"), |el| {
                el.on_double_click(|_, window, _| window.zoom_window())
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| {
                    this.window_drag_pending = !window.default_prevented();
                }),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, _| {
                this.window_drag_pending = false;
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.window_drag_pending = false;
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    this.window_drag_pending = false;
                    return;
                }
                if this.window_drag_pending {
                    this.window_drag_pending = false;
                    cx.stop_active_drag(window);
                    window.start_window_move();
                }
            }))
    }

    pub(super) fn render_window_controls(&self, window: &Window) -> Option<Div> {
        if cfg!(target_os = "macos") {
            return None;
        }
        let is_windows = cfg!(target_os = "windows");
        let is_linux = cfg!(target_os = "linux");
        let max_icon = if window.is_maximized() {
            IconName::WindowRestore
        } else {
            IconName::WindowMaximize
        };

        let make_btn = |id: &'static str, icon: IconName, area: WindowControlArea, danger: bool| {
            div()
                .id(id)
                .w(px(36.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::muted())
                .hover(move |s| {
                    if danger {
                        s.bg(theme::red()).text_color(rgb(0xffffff))
                    } else {
                        s.bg(theme::surface_hover()).text_color(theme::text())
                    }
                })
                .when(is_windows, |el| el.window_control_area(area))
                .when(is_linux, |el| {
                    el.on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        match area {
                            WindowControlArea::Min => window.minimize_window(),
                            WindowControlArea::Max => window.zoom_window(),
                            WindowControlArea::Close => window.remove_window(),
                            _ => {}
                        }
                    })
                })
                .child(Icon::new(icon).small())
        };

        Some(
            h_flex()
                .h_full()
                .flex_shrink_0()
                .items_center()
                .child(make_btn(
                    "win-ctrl-min",
                    IconName::WindowMinimize,
                    WindowControlArea::Min,
                    false,
                ))
                .child(make_btn(
                    "win-ctrl-max",
                    max_icon,
                    WindowControlArea::Max,
                    false,
                ))
                .child(make_btn(
                    "win-ctrl-close",
                    IconName::WindowClose,
                    WindowControlArea::Close,
                    true,
                )),
        )
    }

    pub(super) fn render_main_header(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let show_hints = self.current_settings(cx).show_shortcut_hints;
        let in_settings = self.active_page == ActivePage::Settings;
        let media_link_active =
            self.show_media_link_overlay && !in_settings && self.loaded.is_some();
        let capcut_active = self.show_capcut_overlay && !in_settings;

        let left_pad = if !self.sidebar_open && cfg!(target_os = "macos") && !window.is_fullscreen()
        {
            px(80.)
        } else {
            px(18.)
        };

        let sidebar_expand_btn = (!self.sidebar_open).then(|| {
            Button::new("header-expand-sidebar")
                .xsmall()
                .ghost()
                .icon(IconName::PanelLeftOpen)
                .tooltip("Show sidebar")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar_open = true;
                    cx.notify();
                }))
        });

        let (left_content, right_content): (AnyElement, AnyElement) = if in_settings {
            let section_title = self.settings_view.read(cx).active_section().title();
            (
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .when_some(sidebar_expand_btn, |row, btn| row.child(btn))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme::muted())
                            .child("Settings"),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .xsmall()
                            .text_color(theme::muted()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(section_title),
                    )
                    .into_any_element(),
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Button::new("header-settings-done")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .label("Back to Converter")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_settings(window, cx);
                            })),
                    )
                    .into_any_element(),
            )
        } else if capcut_active {
            let total_count = self.capcut_projects.len();
            let status_pill: AnyElement = if self.capcut_scanning {
                theme::pill("Scanning...", PillTone::Cyan).into_any_element()
            } else if total_count == 0 {
                theme::pill("None Found", PillTone::Amber).into_any_element()
            } else {
                theme::pill(
                    format!(
                        "{total_count} Local Project{}",
                        if total_count == 1 { "" } else { "s" }
                    ),
                    PillTone::Green,
                )
                .into_any_element()
            };
            (
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .when_some(sidebar_expand_btn, |row, btn| row.child(btn))
                    .child(
                        Button::new("capcut-header-back")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .tooltip("Close CapCut browser")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_capcut_overlay = false;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("CapCut Projects"),
                    )
                    .child(status_pill)
                    .into_any_element(),
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Button::new("capcut-refresh")
                            .small()
                            .ghost()
                            .icon(IconName::RotateCw)
                            .label("Refresh")
                            .disabled(self.capcut_scanning)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.scan_capcut_projects(window, cx);
                            })),
                    )
                    .child(
                        Button::new("capcut-browse")
                            .small()
                            .icon(IconName::FolderOpen)
                            .label("Browse Folder...")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_browse_capcut_folder(window, cx);
                            })),
                    )
                    .into_any_element(),
            )
        } else if media_link_active {
            let loaded = self
                .loaded
                .as_ref()
                .expect("media link requires loaded project");
            let insp = &loaded.inspection;
            let is_proxy = self.media_link_tab.is_proxy();
            (
                h_flex()
                    .items_center()
                    .gap(px(10.))
                    .when_some(sidebar_expand_btn, |row, btn| row.child(btn))
                    .child(
                        Button::new("media-link-header-back")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .tooltip("Return to project workspace")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_media_link_overlay = false;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("Media Linking"),
                    )
                    .child(
                        theme::segmented_track()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .child(
                                theme::segment_item(
                                    "media-tab-hires",
                                    format!("HiRes ({})", insp.media_count),
                                    !is_proxy,
                                )
                                .tooltip(|window, cx| {
                                    Tooltip::new(
                                        "Relink full-resolution / camera original media paths",
                                    )
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.media_link_tab != MediaLinkTab::HiRes {
                                        this.media_link_tab = MediaLinkTab::HiRes;
                                        this.media_list_view
                                            .update(cx, |list, cx| list.scroll_to_top(cx));
                                        cx.notify();
                                    }
                                })),
                            )
                            .child(
                                theme::segment_item(
                                    "media-tab-proxies",
                                    format!("Proxies ({})", insp.proxy_count),
                                    is_proxy,
                                )
                                .tooltip(|window, cx| {
                                    Tooltip::new(
                                        "Relink attached proxy media paths (kept as proxies on export)",
                                    )
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.media_link_tab != MediaLinkTab::Proxies {
                                        this.media_link_tab = MediaLinkTab::Proxies;
                                        this.media_list_view
                                            .update(cx, |list, cx| list.scroll_to_top(cx));
                                        cx.notify();
                                    }
                                })),
                            ),
                    )
                    .into_any_element(),
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .when(self.media_folder_scanning || self.media_verifying, |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(theme::muted())
                                .child(if self.media_folder_scanning {
                                    "Searching folder..."
                                } else {
                                    "Verifying..."
                                }),
                        )
                    })
                    .child(
                        Button::new("media-link-close")
                            .primary()
                            .small()
                            .label("Done")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_media_link_overlay = false;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            )
        } else if let Some(loaded) = &self.loaded {
            let insp = &loaded.inspection;
            let direct_downgrade = self.is_direct_premiere_downgrade();
            let convert_label: SharedString = if self.busy {
                self.busy_label
                    .clone()
                    .unwrap_or_else(|| "Converting...".into())
            } else if self.convert_after_analysis {
                "Waiting for analysis...".into()
            } else if direct_downgrade {
                "Downgrade & Save...".into()
            } else {
                "Convert & Save...".into()
            };
            let same_format = insp.source_format == self.target_format;
            let source_badge = if let Some(ver) = &insp.source_version {
                if ver
                    .to_ascii_lowercase()
                    .starts_with(&insp.source_format.short_name().to_ascii_lowercase())
                {
                    ver.clone()
                } else {
                    format!("{} · {}", insp.source_format.short_name(), ver)
                }
            } else {
                insp.source_format.display_name().to_string()
            };

            // Explain why the primary action is greyed out instead of leaving a dead button.
            let convert_disabled_reason = if self.busy || direct_downgrade {
                None
            } else if self.convert_after_analysis {
                Some("Conversion starts as soon as effect analysis finishes")
            } else if self.selected_seq_ids.is_empty() {
                Some("Select at least one sequence in the sidebar")
            } else if self.analyzing_effects {
                Some("Analyzing effects for the selected sequences…")
            } else {
                None
            };

            (
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .when_some(sidebar_expand_btn, |row, btn| row.child(btn))
                    .child(
                        div()
                            .w(px(190.))
                            .flex_shrink_0()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .child(Input::new(&self.output_name_input).small()),
                    )
                    .child(theme::pill(source_badge, PillTone::Neutral))
                    .when(same_format && !direct_downgrade, |row| {
                        row.child(theme::pill("Same Format", PillTone::Amber))
                    })
                    .into_any_element(),
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Icon::new(IconName::ArrowRight)
                            .xsmall()
                            .text_color(theme::muted()),
                    )
                    .child(
                        div()
                            .w(px(205.))
                            .child(Select::new(&self.target_select).small().disabled(self.busy)),
                    )
                    .when(self.target_format == NleFormat::PremierePro, |row| {
                        row.child(
                            div().w(px(178.)).child(
                                Select::new(&self.premiere_version_select)
                                    .small()
                                    .disabled(self.busy),
                            ),
                        )
                    })
                    .child(
                        Button::new("convert-btn")
                            .primary()
                            .small()
                            .label(convert_label)
                            // `loading` shows a spinner and is as inert as `disabled`.
                            .loading(self.busy || self.convert_after_analysis)
                            .disabled(
                                !self.busy
                                    && !self.convert_after_analysis
                                    && !direct_downgrade
                                    && (self.analyzing_effects || self.selected_seq_ids.is_empty()),
                            )
                            .when_some(convert_disabled_reason, |btn, reason| btn.tooltip(reason))
                            .when(show_hints, |btn| {
                                btn.when_some(
                                    shortcut_hint_badge(CONVERT_KEYSTROKE, true),
                                    |btn, kbd| btn.child(kbd),
                                )
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_convert(window, cx);
                            })),
                    )
                    .into_any_element(),
            )
        } else if let Some(prod) = &self.loaded_production {
            let can_downgrade = self.production_target_version < prod.version_info.project_version
                && self.production_target_version
                    >= nle_pipeline::PREMIERE_FIRST_PRODUCTION_VERSION;
            let btn_label: SharedString = if self.busy {
                self.busy_label
                    .clone()
                    .unwrap_or_else(|| "Downgrading...".into())
            } else if prod.is_folder {
                "Downgrade Production...".into()
            } else {
                "Downgrade .prodset...".into()
            };
            (
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .when_some(sidebar_expand_btn, |row, btn| row.child(btn))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(prod.name.clone()),
                    )
                    .child(theme::pill(
                        prod.version_info.release_label.clone(),
                        PillTone::Neutral,
                    ))
                    .into_any_element(),
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div().w(px(195.)).child(
                            Select::new(&self.production_version_select)
                                .small()
                                .disabled(self.busy),
                        ),
                    )
                    .child(
                        Button::new("header-downgrade-prod")
                            .primary()
                            .small()
                            .label(btn_label)
                            .disabled(self.busy || !can_downgrade)
                            .when(show_hints, |btn| {
                                btn.when_some(
                                    shortcut_hint_badge(CONVERT_KEYSTROKE, true),
                                    |btn, kbd| btn.child(kbd),
                                )
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_downgrade_production(window, cx);
                            })),
                    )
                    .into_any_element(),
            )
        } else {
            // Calm, minimal Quiet-style start header
            (
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .when_some(sidebar_expand_btn, |row, btn| row.child(btn))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child("Project Converter"),
                    )
                    .into_any_element(),
                h_flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Button::new("header-open-project")
                            .xsmall()
                            .ghost()
                            .icon(IconName::FolderOpen)
                            .tooltip("Open Project...")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_open_file(window, cx);
                            })),
                    )
                    .when(!self.sidebar_open, |row| {
                        row.child(
                            Button::new("header-settings")
                                .xsmall()
                                .ghost()
                                .icon(IconName::Settings)
                                .tooltip("Settings")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_settings_in_window(window, cx);
                                })),
                        )
                    })
                    .into_any_element(),
            )
        };

        let win_controls = self.render_window_controls(window);
        let right_pad = if win_controls.is_some() {
            px(4.)
        } else {
            px(16.)
        };

        self.decorate_drag_header("main-plane-header", cx)
            .pl(left_pad)
            .pr(right_pad)
            .gap(px(12.))
            .border_b_1()
            .border_color(theme::row_divider())
            .child(left_content)
            .child(
                h_flex()
                    .h_full()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.))
                    .child(right_content)
                    .when_some(win_controls, |row, ctrls| row.child(ctrls)),
            )
    }
}
