use super::ConverterApp;
use super::helpers::{reveal_label, shortcut_hint_badge};
use crate::actions::{OPEN_CAPCUT_KEYSTROKE, OPEN_PROJECT_KEYSTROKE};
use crate::theme;
use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        scroll::ScrollableElement as _,
        spinner::Spinner,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::{ConversionReport, NleFormat, Severity};
use std::path::Path;

impl ConverterApp {
    pub(super) fn render_banners(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();

        if self.busy {
            let label = self
                .busy_label
                .clone()
                .unwrap_or_else(|| "Working...".into());
            out.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::surface_subtle())
                    .text_color(theme::text())
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(Spinner::new().small().color(theme::accent()))
                    .child(div().flex_1().min_w_0().child(label))
                    .when(self.busy_cancellable, |row| {
                        row.child(
                            Button::new("cancel-busy")
                                .small()
                                .ghost()
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_busy_op(cx))),
                        )
                    })
                    .into_any_element(),
            );
        }

        if let Some(err) = &self.error_msg {
            out.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(11.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::red_soft())
                    .text_color(theme::red_banner_text())
                    .text_sm()
                    .child(div().flex_1().min_w_0().child(err.clone()))
                    .child(
                        Button::new("dismiss-err")
                            .small()
                            .ghost()
                            .label("Dismiss")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error_msg = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }

        if let Some(msg) = &self.status_toast {
            out.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::green_soft())
                    .text_color(theme::green_banner_text())
                    .text_sm()
                    .child(div().flex_1().min_w_0().child(msg.clone()))
                    .child(
                        Button::new("dismiss-toast")
                            .small()
                            .ghost()
                            .label("OK")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status_toast = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }

        out
    }

    pub(super) fn render_hero(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let show_hints = self.current_settings(cx).show_shortcut_hints;

        v_flex()
            .w_full()
            .items_center()
            .pt(px(88.))
            .pb(px(40.))
            .child(
                v_flex()
                    .id("hero-dropzone")
                    .w_full()
                    .max_w(px(540.))
                    .bg(theme::surface())
                    .border_1()
                    .border_dashed()
                    .border_color(theme::border_strong())
                    .rounded(px(16.))
                    .px(px(40.))
                    .py(px(52.))
                    .items_center()
                    .gap(px(14.))
                    .hover(|s| s.border_color(theme::ring()))
                    .drag_over::<ExternalPaths>(|style, _, _, _| {
                        style
                            .border_color(theme::accent())
                            .bg(theme::accent_soft())
                    })
                    .child(
                        v_flex()
                            .id("hero-dropzone-trigger")
                            .w_full()
                            .items_center()
                            .gap(px(14.))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_open_file(window, cx);
                            }))
                            .child(
                                div()
                                    .w(px(48.))
                                    .h(px(48.))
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
                                    .text_size(px(19.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .text_center()
                                    .child("Drop a project file or bundle here"),
                            )
                            .child(
                                div()
                                    .max_w(px(440.))
                                    .text_xs()
                                    .line_height(px(18.))
                                    .text_color(theme::muted())
                                    .text_center()
                                    .child(
                                        "Premiere Pro (+ Productions) · DaVinci Resolve · Final Cut Pro · Avid · CapCut · Kdenlive · FilmCraft · OpenShot · Shotcut · OTIO · XML · EDL · AAF",
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_center()
                            .flex_wrap()
                            .gap(px(10.))
                            .pt(px(10.))
                            .child(
                                Button::new("hero-open")
                                    .primary()
                                    .icon(IconName::FolderOpen)
                                    .label("Open Project...")
                                    .disabled(self.busy)
                                    .when(show_hints, |btn| {
                                        btn.when_some(
                                            shortcut_hint_badge(OPEN_PROJECT_KEYSTROKE, true),
                                            |btn, kbd| btn.child(kbd),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_open_file(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hero-open-capcut")
                                    .icon(IconName::LayoutDashboard)
                                    .label("CapCut Projects...")
                                    .disabled(self.busy)
                                    .when(show_hints, |btn| {
                                        btn.when_some(
                                            shortcut_hint_badge(OPEN_CAPCUT_KEYSTROKE, false),
                                            |btn, kbd| btn.child(kbd),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_open_capcut_overlay(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    pub(super) fn stat_box(
        &self,
        value: impl Into<SharedString>,
        label: &'static str,
        mono: &SharedString,
    ) -> Div {
        v_flex()
            .flex_1()
            .min_w(px(88.))
            .bg(theme::surface_subtle())
            .rounded(px(theme::RADIUS_SM))
            .px(px(11.))
            .py(px(9.))
            .gap(px(2.))
            .child(
                div()
                    .font_family(mono.clone())
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(value.into()),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .child(label.to_uppercase()),
            )
    }

    pub(super) fn render_report_panel(&self, rep: &ConversionReport, cx: &mut Context<Self>) -> Div {
        let out_path_reveal = rep.output_path.clone();
        let mono = cx.theme().mono_font_family.clone();
        let warn_count = rep
            .messages
            .iter()
            .filter(|m| m.severity == Severity::Warning)
            .count();
        let err_count = rep
            .messages
            .iter()
            .filter(|m| m.severity == Severity::Error)
            .count();
        let sev_filter = self.report_severity_filter;
        let show_log = self.show_report_log;

        let log_btn_label: SharedString = if show_log {
            "Hide Log".into()
        } else if err_count > 0 && warn_count > 0 {
            format!("Log ({err_count} err, {warn_count} warn)").into()
        } else if err_count > 0 {
            format!("Log ({err_count} err)").into()
        } else if warn_count > 0 {
            format!("Log ({warn_count} warn)").into()
        } else {
            "Show Log".into()
        };

        theme::card()
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.))
                    .px(px(18.))
                    .py(px(14.))
                    .bg(theme::green_soft())
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(theme::green())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(0xffffff))
                                    .child(Icon::new(IconName::Check).xsmall()),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::green_banner_text())
                                            .child("Conversion Complete"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(theme::green_text())
                                            .child(rep.output_path.clone()),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .flex_shrink_0()
                            .when(!rep.messages.is_empty(), |row| {
                                row.child(
                                    Button::new("report-toggle-log")
                                        .small()
                                        .ghost()
                                        .icon(IconName::SquareTerminal)
                                        .selected(show_log)
                                        .label(log_btn_label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_report_log = !this.show_report_log;
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("report-reveal")
                                    .primary()
                                    .small()
                                    .label(reveal_label())
                                    .on_click(move |_, _, cx| {
                                        cx.reveal_path(Path::new(&out_path_reveal));
                                    }),
                            )
                            .child(
                                Button::new("report-hide")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Close)
                                    .tooltip("Dismiss report")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.report = None;
                                        this.report_severity_filter = None;
                                        this.show_report_log = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .px(px(18.))
                    .py(px(14.))
                    .gap(px(12.))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(self.stat_box(
                                rep.sequences_converted.to_string(),
                                "Sequences",
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.video_clips_converted.to_string(),
                                "Video Clips",
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.audio_clips_converted.to_string(),
                                "Audio Clips",
                                &mono,
                            ))
                            .child(self.stat_box(rep.bins_created.to_string(), "Bins", &mono))
                            .child(self.stat_box(
                                rep.grades_attached.to_string(),
                                if rep.target_format == NleFormat::DaVinciResolve {
                                    "DRX Grades"
                                } else {
                                    "Color Grades"
                                },
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.markers_written.to_string(),
                                "Markers",
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.effect_markers_injected.to_string(),
                                "FX Markers",
                                &mono,
                            )),
                    )
                    .when(show_log && !rep.messages.is_empty(), |panel| {
                        let filtered_entries: Vec<_> = rep
                            .messages
                            .iter()
                            .filter(|m| sev_filter.is_none_or(|s| m.severity == s))
                            .enumerate()
                            .map(|(idx, m)| {
                                let color = match m.severity {
                                    Severity::Info => theme::info_log(),
                                    Severity::Warning => theme::amber_text(),
                                    Severity::Error => theme::red_text(),
                                };
                                let prefix = match (&m.sequence, &m.clip) {
                                    (Some(s), Some(c)) => format!("[{s} · {c}] "),
                                    (Some(s), None) => format!("[{s}] "),
                                    _ => String::new(),
                                };
                                div()
                                    .id(("log-entry", idx))
                                    .py(px(4.))
                                    .when(idx > 0, |row| {
                                        row.border_t_1().border_color(theme::row_divider())
                                    })
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(color)
                                    .child(format!("{}{} ({})", prefix, m.message, m.code))
                            })
                            .collect();

                        panel
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(if warn_count > 0 || err_count > 0 {
                                        theme::segmented_track()
                                            .child(
                                                theme::segment_item(
                                                    "log-filter-all",
                                                    format!("All ({})", rep.messages.len()),
                                                    sev_filter.is_none(),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.report_severity_filter = None;
                                                    cx.notify();
                                                })),
                                            )
                                            .when(warn_count > 0, |track| {
                                                track.child(
                                                    theme::segment_item(
                                                        "log-filter-warn",
                                                        format!("Warnings ({warn_count})"),
                                                        sev_filter == Some(Severity::Warning),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.report_severity_filter =
                                                            if this.report_severity_filter
                                                                == Some(Severity::Warning)
                                                            {
                                                                None
                                                            } else {
                                                                Some(Severity::Warning)
                                                            };
                                                        cx.notify();
                                                    })),
                                                )
                                            })
                                            .when(err_count > 0, |track| {
                                                track.child(
                                                    theme::segment_item(
                                                        "log-filter-err",
                                                        format!("Errors ({err_count})"),
                                                        sev_filter == Some(Severity::Error),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.report_severity_filter =
                                                            if this.report_severity_filter
                                                                == Some(Severity::Error)
                                                            {
                                                                None
                                                            } else {
                                                                Some(Severity::Error)
                                                            };
                                                        cx.notify();
                                                    })),
                                                )
                                            })
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::muted())
                                            .child(format!(
                                                "Conversion Log ({} entries)",
                                                rep.messages.len()
                                            ))
                                            .into_any_element()
                                    })
                                    .child(
                                        Button::new("report-copy-log")
                                            .small()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .label("Copy Log")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trigger_copy_conversion_log(cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_h(px(220.))
                                    .bg(theme::surface_subtle())
                                    .rounded(px(theme::RADIUS_SM))
                                    .px(px(12.))
                                    .py(px(8.))
                                    .child(
                                        v_flex()
                                            .id("report-log-scroll")
                                            .max_h(px(200.))
                                            .overflow_y_scrollbar()
                                            .children(filtered_entries),
                                    ),
                            )
                    }),
            )
    }

}
