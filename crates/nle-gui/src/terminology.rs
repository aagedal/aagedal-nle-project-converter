use crate::actions::{CloseWindow, DismissOverlay, MinimizeWindow, ZoomWindow};
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        IconName, Sizable as _,
        button::Button,
        h_flex,
        scroll::ScrollableElement as _,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::NleFormat;

/// Tracks the single-instance NLE Terminology Guide window handle across the application.
#[derive(Default)]
struct TerminologyWindowSlot(Option<AnyWindowHandle>);

impl Global for TerminologyWindowSlot {}

pub struct TermEntry {
    pub concept: &'static str,
    pub description: &'static str,
    pub premiere: &'static str,
    pub resolve: &'static str,
    pub fcp: &'static str,
}

pub struct TermSection {
    pub title: &'static str,
    pub entries: &'static [TermEntry],
}

pub const TERMINOLOGY_SECTIONS: &[TermSection] = &[
    TermSection {
        title: "Projects, Timelines & Organization",
        entries: &[
            TermEntry {
                concept: "Editable Cut",
                description: "The main timeline where clips are arranged and edited.",
                premiere: "Sequence",
                resolve: "Timeline",
                fcp: "Project",
            },
            TermEntry {
                concept: "Project File / Container",
                description: "Top-level file or bundle holding media links and edits.",
                premiere: "Project (.prproj)",
                resolve: "Project (.drp)",
                fcp: "Library (.fcpbundle)",
            },
            TermEntry {
                concept: "Media Folders",
                description: "Organizational containers for footage, audio, and edits.",
                premiere: "Bin",
                resolve: "Bin (Media Pool)",
                fcp: "Event / Keyword Collection",
            },
            TermEntry {
                concept: "Track Layering",
                description: "How stacked video and audio clips are structured vertically.",
                premiere: "Video & Audio Tracks",
                resolve: "Video & Audio Tracks",
                fcp: "Primary Storyline + Lanes",
            },
        ],
    },
    TermSection {
        title: "Clips, Grouping & Overlays",
        entries: &[
            TermEntry {
                concept: "Grouped Sub-Timeline",
                description: "Multiple clips bundled into a single reusable timeline clip.",
                premiere: "Nested Sequence",
                resolve: "Compound Clip",
                fcp: "Compound Clip",
            },
            TermEntry {
                concept: "Multi-Angle Sync",
                description: "Synchronized camera angles cut live on one timeline.",
                premiere: "Multi-Camera Sequence",
                resolve: "Multicam Clip",
                fcp: "Multicam Clip",
            },
            TermEntry {
                concept: "Global Effect Layer",
                description: "Empty overlay clip applying grades or transforms to tracks below.",
                premiere: "Adjustment Layer",
                resolve: "Adjustment Clip",
                fcp: "Adjustment Clip",
            },
            TermEntry {
                concept: "Subtitles / Captions",
                description: "Timed text cues for accessibility or translations.",
                premiere: "Caption Track",
                resolve: "Subtitle Track",
                fcp: "Captions",
            },
        ],
    },
    TermSection {
        title: "Audio Routing & Transitions",
        entries: &[
            TermEntry {
                concept: "Audio Grouping / Stems",
                description: "Grouping dialogue, music, and SFX tracks for mixing and export.",
                premiere: "Submix Track",
                resolve: "Bus / FlexBus",
                fcp: "Audio Role (Submix)",
            },
            TermEntry {
                concept: "Audio Crossfade",
                description: "Smooth volume blend across an audio edit point.",
                premiere: "Constant Power / Gain / Exp.",
                resolve: "Cross Fade +3 / 0 / -3 dB",
                fcp: "Audio Crossfade",
            },
            TermEntry {
                concept: "Optical-Flow Cut",
                description: "AI/optical-flow transition that smooths jump cuts.",
                premiere: "Morph Cut",
                resolve: "Smooth Cut",
                fcp: "Flow",
            },
            TermEntry {
                concept: "Fade Through Color",
                description: "Transition fading out to black/color and back in.",
                premiere: "Dip to Black / Dip to Color",
                resolve: "Dip To Color Dissolve",
                fcp: "Fade To Color",
            },
        ],
    },
    TermSection {
        title: "Color & Graphics",
        entries: &[
            TermEntry {
                concept: "Color Grading",
                description: "Primary exposure, balance, wheels, curves, and secondary masks.",
                premiere: "Lumetri Color",
                resolve: "Color Page (Nodes)",
                fcp: "Color Board / Wheels / Curves",
            },
            TermEntry {
                concept: "Native Text Titles",
                description: "Editable on-screen text graphics rendered natively.",
                premiere: "Essential Graphics (Text)",
                resolve: "Basic Title / Text+",
                fcp: "Title",
            },
        ],
    },
];

/// Return the native singular name each NLE uses for an editable sequence/timeline.
pub fn sequence_term(format: NleFormat) -> &'static str {
    match format {
        NleFormat::PremierePro
        | NleFormat::AvidMediaComposer
        | NleFormat::FilmCraft
        | NleFormat::Fcp7Xml => "Sequence",
        NleFormat::DaVinciResolve
        | NleFormat::OpenTimelineIo
        | NleFormat::Kdenlive
        | NleFormat::OpenShot => "Timeline",
        NleFormat::FinalCutPro => "Project",
        NleFormat::CapCut => "Draft",
        NleFormat::Edl | NleFormat::Aaf | NleFormat::NleProject => "Sequence / Timeline",
    }
}

/// Return the native plural name each NLE uses for editable sequences/timelines.
pub fn sequence_term_plural(format: NleFormat) -> &'static str {
    match format {
        NleFormat::PremierePro
        | NleFormat::AvidMediaComposer
        | NleFormat::FilmCraft
        | NleFormat::Fcp7Xml => "Sequences",
        NleFormat::DaVinciResolve
        | NleFormat::OpenTimelineIo
        | NleFormat::Kdenlive
        | NleFormat::OpenShot => "Timelines",
        NleFormat::FinalCutPro => "Projects",
        NleFormat::CapCut => "Drafts",
        NleFormat::Edl | NleFormat::Aaf | NleFormat::NleProject => "Sequences",
    }
}

/// Short contextual explainer for the active source → target pair.
pub fn sequence_pair_callout(source: NleFormat, target: NleFormat) -> String {
    let src_name = source.display_name();
    let tgt_name = target.display_name();
    let src_term = sequence_term(source);
    let tgt_term = sequence_term(target);
    if src_term == tgt_term {
        format!(
            "Different NLEs use different names for the same cut: Premiere Pro calls it a \"Sequence\", DaVinci Resolve calls it a \"Timeline\", and Final Cut Pro calls it a \"Project\". Both {src_name} and {tgt_name} use \"{src_term}\"."
        )
    } else {
        format!(
            "Terminology mapping: {src_name} calls an editable cut a \"{src_term}\", while {tgt_name} calls it a \"{tgt_term}\" (and Final Cut Pro calls it a \"Project\")."
        )
    }
}

pub struct TerminologyWindow {
    focus_handle: FocusHandle,
}

impl TerminologyWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self { focus_handle }
    }
}

/// Open the NLE Terminology Guide window, or bring the existing window to the foreground.
pub fn open_terminology_window(cx: &mut App) {
    if !cx.has_global::<TerminologyWindowSlot>() {
        cx.set_global(TerminologyWindowSlot::default());
    }

    if let Some(existing) = cx.global::<TerminologyWindowSlot>().0 {
        let activated = cx
            .update_window(existing, |_, window, _| {
                window.activate_window();
            })
            .is_ok();
        if activated {
            return;
        }
    }

    let bounds = Bounds::centered(None, size(px(820.), px(640.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(680.), px(460.))),
        is_resizable: true,
        titlebar: Some(TitlebarOptions {
            title: Some("NLE Terminology Guide".into()),
            ..Default::default()
        }),
        ..Default::default()
    };

    if let Ok((handle, _)) = gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| TerminologyWindow::new(window, cx))
    }) {
        cx.global_mut::<TerminologyWindowSlot>().0 = Some(handle);
    }
}

impl Render for TerminologyWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("terminology-window-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &DismissOverlay, window, _| window.remove_window())
            .on_action(|_: &MinimizeWindow, window, _| window.minimize_window())
            .on_action(|_: &ZoomWindow, window, _| window.zoom_window())
            .child(
                h_flex()
                    .w_full()
                    .px(px(24.))
                    .py(px(16.))
                    .bg(rgb(theme::SURFACE))
                    .border_b_1()
                    .border_color(rgb(theme::BORDER))
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .gap(px(3.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .child("NLE Terminology Guide"),
                                    )
                                    .child(theme::pill("Cross-NLE Glossary", PillTone::Purple)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child("Different editing apps use different names for the same concepts — for example, a Sequence in Premiere is a Timeline in Resolve and a Project in Final Cut Pro."),
                            ),
                    )
                    .child(
                        Button::new("terminology-close")
                            .small()
                            .icon(IconName::Check)
                            .label("Done")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                // Sticky column header bar
                h_flex()
                    .w_full()
                    .px(px(24.))
                    .py(px(10.))
                    .bg(rgb(theme::SURFACE_2))
                    .border_b_1()
                    .border_color(rgb(theme::BORDER))
                    .gap(px(12.))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        div()
                            .w(px(230.))
                            .flex_shrink_0()
                            .text_color(rgb(theme::MUTED))
                            .child("CONCEPT"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(theme::ACCENT_TEXT))
                            .child("PREMIERE PRO"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(theme::CYAN_TEXT))
                            .child("DAVINCI RESOLVE"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(theme::GREEN_TEXT))
                            .child("FINAL CUT PRO"),
                    ),
            )
            .child(
                div()
                    .id("terminology-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(24.))
                            .py(px(18.))
                            .gap(px(18.))
                            .children(TERMINOLOGY_SECTIONS.iter().map(|section| {
                                v_flex()
                                    .w_full()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::MUTED))
                                            .child(section.title.to_uppercase()),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .bg(rgb(theme::SURFACE))
                                            .border_1()
                                            .border_color(rgb(theme::BORDER))
                                            .rounded(px(10.))
                                            .overflow_hidden()
                                            .children(section.entries.iter().enumerate().map(
                                                |(i, entry)| {
                                                    h_flex()
                                                        .w_full()
                                                        .px(px(14.))
                                                        .py(px(10.))
                                                        .gap(px(12.))
                                                        .items_center()
                                                        .when(i > 0, |row| {
                                                            row.border_t_1()
                                                                .border_color(rgb(theme::BORDER))
                                                        })
                                                        .child(
                                                            v_flex()
                                                                .w(px(216.))
                                                                .flex_shrink_0()
                                                                .gap(px(2.))
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(
                                                                            theme::TEXT,
                                                                        ))
                                                                        .child(entry.concept),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(10.5))
                                                                        .line_height(px(14.))
                                                                        .text_color(rgb(
                                                                            theme::MUTED,
                                                                        ))
                                                                        .child(entry.description),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(theme::TEXT))
                                                                .child(entry.premiere),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(theme::TEXT))
                                                                .child(entry.resolve),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(theme::TEXT))
                                                                .child(entry.fcp),
                                                        )
                                                },
                                            )),
                                    )
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{sequence_pair_callout, sequence_term, sequence_term_plural};
    use nle_core::NleFormat;

    #[test]
    fn sequence_terms_match_native_nle_conventions() {
        assert_eq!(sequence_term(NleFormat::PremierePro), "Sequence");
        assert_eq!(sequence_term(NleFormat::DaVinciResolve), "Timeline");
        assert_eq!(sequence_term(NleFormat::FinalCutPro), "Project");
        assert_eq!(sequence_term_plural(NleFormat::DaVinciResolve), "Timelines");
        assert_eq!(sequence_term_plural(NleFormat::FinalCutPro), "Projects");
        let hint = sequence_pair_callout(NleFormat::PremierePro, NleFormat::DaVinciResolve);
        assert!(hint.contains("Sequence") && hint.contains("Timeline") && hint.contains("Project"));
    }
}
