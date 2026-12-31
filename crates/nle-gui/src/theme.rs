use crate::settings::AppAppearance;
use gpui_kit::{
    component::{Theme, ThemeMode, h_flex, v_flex},
    *,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// Global runtime appearance flags so lightweight token helpers can resolve
/// the active Light/Dark palette without passing `&App` everywhere.
static IS_DARK: AtomicBool = AtomicBool::new(false);
static IS_FULLSCREEN: AtomicBool = AtomicBool::new(false);

/// Quiet-inspired base corner radius (12pt -> sm: 8, md: 10, lg: 12, xl: 14–16).
pub const RADIUS_SM: f32 = 8.0;
pub const RADIUS_MD: f32 = 10.0;
pub const RADIUS_LG: f32 = 12.0;
pub const RADIUS_CARD: f32 = 14.0;

/// Sidebar geometry matching Quiet's calm proportions.
pub const SIDEBAR_WIDTH: f32 = 296.0;
pub const HEADER_HEIGHT: f32 = 46.0;

/// Neutral scale (Tailwind / shadcn Neutral).
#[allow(dead_code)]
mod neutral {
    pub const N0: u32 = 0xffffff;
    pub const N50: u32 = 0xfafafa;
    pub const N100: u32 = 0xf5f5f5;
    pub const N200: u32 = 0xe5e5e5;
    pub const N300: u32 = 0xd4d4d4;
    pub const N400: u32 = 0xa1a1a1;
    pub const N500: u32 = 0x737373;
    pub const N600: u32 = 0x525252;
    pub const N700: u32 = 0x404040;
    pub const N800: u32 = 0x262626;
    pub const N850: u32 = 0x1c1c1c;
    pub const N900: u32 = 0x171717;
    pub const N950: u32 = 0x0a0a0a;

    /// Quiet's light window/sidebar base tint.
    pub const WINDOW_LIGHT: u32 = 0xeff0f1;
    /// Quiet's dark window/sidebar base tint.
    pub const WINDOW_DARK: u32 = 0x161616;
}

pub fn is_dark() -> bool {
    IS_DARK.load(Ordering::Relaxed)
}

pub fn is_fullscreen() -> bool {
    IS_FULLSCREEN.load(Ordering::Relaxed)
}

/// Update fullscreen state from the main window render pass. Returns true if changed.
pub fn set_fullscreen(on: bool) -> bool {
    IS_FULLSCREEN.swap(on, Ordering::Relaxed) != on
}

/// Whether this platform uses native window vibrancy behind the sunken sidebar.
pub fn supports_glass() -> bool {
    cfg!(target_os = "macos")
}

/// Window background appearance for the main two-pane shell.
pub fn window_background_appearance() -> WindowBackgroundAppearance {
    if supports_glass() {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

pub fn resolve_is_dark(pref: AppAppearance, window_appearance: WindowAppearance) -> bool {
    match pref {
        AppAppearance::Light => false,
        AppAppearance::Dark => true,
        AppAppearance::System => matches!(
            window_appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

#[inline]
fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

#[inline]
fn pick(light: u32, dark: u32) -> Hsla {
    hex(if is_dark() { dark } else { light })
}

#[inline]
pub fn rgba_u8(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
    .into()
}

#[inline]
pub fn color_alpha(hex_val: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = rgb(hex_val).into();
    c.a = alpha;
    c
}

#[inline]
pub fn with_alpha(mut c: Hsla, alpha: f32) -> Hsla {
    c.a *= alpha;
    c
}

// ---- Core Neutral Surfaces & Ink (Quiet / shadcn Neutral) ----

/// Sunken window / sidebar material behind the full-bleed workspace plane.
/// Uses subtle translucency over macOS vibrancy when windowed, solid opaque when fullscreen or on Linux/Windows.
pub fn sidebar_bg() -> Hsla {
    let opaque = !supports_glass() || is_fullscreen();
    if is_dark() {
        if opaque {
            hex(neutral::WINDOW_DARK)
        } else {
            color_alpha(neutral::WINDOW_DARK, 0.80)
        }
    } else if opaque {
        hex(neutral::WINDOW_LIGHT)
    } else {
        color_alpha(neutral::WINDOW_LIGHT, 0.72)
    }
}

/// Full-bleed primary workspace plane (white in light, calm #1c1c1c in dark).
pub fn canvas() -> Hsla {
    pick(neutral::N0, neutral::N850)
}

/// Card / raised surface sitting on the canvas (uses `shadow::frame()` for separation).
pub fn surface() -> Hsla {
    pick(neutral::N0, 0x232323)
}

/// Subtle inset surface (code wells, empty states, muted chips, search bars).
pub fn surface_subtle() -> Hsla {
    pick(neutral::N100, neutral::N800)
}

/// Hover wash for list rows & ghost items.
pub fn surface_hover() -> Hsla {
    if is_dark() {
        rgba_u8(255, 255, 255, 0.055)
    } else {
        rgba_u8(0, 0, 0, 0.045)
    }
}

/// Selected row wash (sidebar navigation, active items).
pub fn surface_selected() -> Hsla {
    if is_dark() {
        rgba_u8(255, 255, 255, 0.095)
    } else {
        rgba_u8(0, 0, 0, 0.075)
    }
}

/// Hairline separator / structural border.
pub fn border() -> Hsla {
    if is_dark() {
        rgba_u8(255, 255, 255, 0.09)
    } else {
        rgba_u8(0, 0, 0, 0.085)
    }
}

/// Stronger control border (inputs, selects, dashed dropzones).
pub fn border_strong() -> Hsla {
    if is_dark() {
        rgba_u8(255, 255, 255, 0.16)
    } else {
        rgba_u8(0, 0, 0, 0.15)
    }
}

/// Subtle row divider inside cards.
pub fn row_divider() -> Hsla {
    if is_dark() {
        rgba_u8(255, 255, 255, 0.07)
    } else {
        rgba_u8(0, 0, 0, 0.06)
    }
}

/// Primary text ink.
pub fn text() -> Hsla {
    pick(neutral::N950, neutral::N50)
}

/// Slightly softened body text (specs, secondary content).
pub fn text_secondary() -> Hsla {
    pick(neutral::N700, neutral::N300)
}

/// Muted captions, metadata, paths, icons.
pub fn muted() -> Hsla {
    pick(neutral::N500, neutral::N400)
}

/// Sidebar row ink (calm 85% in light, full crisp foreground in dark over glass).
pub fn sidebar_text() -> Hsla {
    if is_dark() {
        hex(neutral::N50)
    } else {
        rgba_u8(23, 23, 23, 0.85)
    }
}

/// Restrained neutral primary CTA (black-ish in light, crisp off-white in dark).
pub fn accent() -> Hsla {
    pick(neutral::N900, neutral::N200)
}

pub fn accent_hover() -> Hsla {
    pick(0x2e2e2e, neutral::N300)
}

pub fn accent_active() -> Hsla {
    pick(neutral::N950, neutral::N400)
}

pub fn accent_fg() -> Hsla {
    pick(neutral::N50, neutral::N900)
}

/// Neutral focus/selection ring.
pub fn ring() -> Hsla {
    pick(neutral::N400, neutral::N500)
}

/// Soft highlight wash for drag-over / active callout.
pub fn accent_soft() -> Hsla {
    if is_dark() {
        rgba_u8(255, 255, 255, 0.08)
    } else {
        rgba_u8(0, 0, 0, 0.05)
    }
}

// ---- Semantic Status Colors (Tailwind / Quiet calibrated for both Light & Dark) ----

pub fn green() -> Hsla {
    pick(0x16a34a, 0x22c55e)
}
pub fn green_soft() -> Hsla {
    if is_dark() {
        color_alpha(0x052e16, 0.72)
    } else {
        hex(0xdcfce7)
    }
}
pub fn green_text() -> Hsla {
    pick(0x166534, 0x4ade80)
}
pub fn green_banner_text() -> Hsla {
    pick(0x14532d, 0x86efac)
}

pub fn amber() -> Hsla {
    pick(0xd97706, 0xf59e0b)
}
pub fn amber_soft() -> Hsla {
    if is_dark() {
        color_alpha(0x451a03, 0.72)
    } else {
        hex(0xfef3c7)
    }
}
pub fn amber_text() -> Hsla {
    pick(0x92400e, 0xfbbf24)
}

pub fn red() -> Hsla {
    pick(0xdc2626, 0xef4444)
}
pub fn red_soft() -> Hsla {
    if is_dark() {
        color_alpha(0x450a0a, 0.72)
    } else {
        hex(0xfee2e2)
    }
}
pub fn red_text() -> Hsla {
    pick(0x991b1b, 0xf87171)
}
pub fn red_banner_text() -> Hsla {
    pick(0x7f1d1d, 0xfca5a5)
}

pub fn cyan() -> Hsla {
    pick(0x0284c7, 0x38bdf8)
}
pub fn cyan_soft() -> Hsla {
    if is_dark() {
        color_alpha(0x082f49, 0.72)
    } else {
        hex(0xe0f2fe)
    }
}
pub fn cyan_text() -> Hsla {
    pick(0x075985, 0x7dd3fc)
}

pub fn purple_soft() -> Hsla {
    if is_dark() {
        color_alpha(0x2e1065, 0.65)
    } else {
        hex(0xf3e8ff)
    }
}
pub fn purple_text() -> Hsla {
    pick(0x6b21a8, 0xc084fc)
}

pub fn info_log() -> Hsla {
    pick(neutral::N700, neutral::N300)
}

// ---- Quiet Elevation Shadow Ladder (affectUI 0.5pt ring + soft drop) ----

pub mod shadow {
    use super::*;

    fn s(color: Hsla, x: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
        BoxShadow {
            color,
            offset: point(px(x), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
            inset: false,
        }
    }

    fn ring(color: Hsla, w: f32) -> BoxShadow {
        s(color, 0., 0., 0., w)
    }

    /// Level 1: Resting card frame (affectUI 0.5pt ring + subtle 1–2pt drop).
    /// Must be applied to an element with an opaque background (`theme::surface()`).
    pub fn frame() -> Vec<BoxShadow> {
        if is_dark() {
            vec![
                ring(rgba_u8(255, 255, 255, 0.10), 0.5),
                s(rgba_u8(0, 0, 0, 0.36), 0., 1., 3., 0.),
            ]
        } else {
            vec![
                ring(rgba_u8(0, 0, 0, 0.085), 0.5),
                s(rgba_u8(0, 0, 0, 0.06), 0., 1., 2., 0.),
            ]
        }
    }

    /// Level 1 subtle resting lift (selected segmented tab, app icon, opaque chips).
    pub fn rest() -> Vec<BoxShadow> {
        if is_dark() {
            vec![
                ring(rgba_u8(255, 255, 255, 0.10), 0.5),
                s(rgba_u8(0, 0, 0, 0.28), 0., 1., 2., 0.),
            ]
        } else {
            vec![
                s(rgba_u8(0, 0, 0, 0.08), 0., 1., 2., 0.),
                s(rgba_u8(0, 0, 0, 0.05), 0., 1., 1., -1.),
            ]
        }
    }

    /// Level 3: Floating popover / overlay panel.
    pub fn popover() -> Vec<BoxShadow> {
        if is_dark() {
            vec![
                ring(rgba_u8(255, 255, 255, 0.14), 0.5),
                s(rgba_u8(0, 0, 0, 0.55), 0., 12., 32., -8.),
            ]
        } else {
            vec![
                ring(rgba_u8(0, 0, 0, 0.08), 0.5),
                s(rgba_u8(0, 0, 0, 0.14), 0., 8., 24., -6.),
                s(rgba_u8(0, 0, 0, 0.06), 0., 2., 6., -2.),
            ]
        }
    }
}

// ---- Composable Quiet-style Building Blocks ----

/// A calm Quiet/affectUI card: opaque surface, 14pt radius, 0.5pt shadow ring, no heavy 1px border.
pub fn card() -> Div {
    v_flex()
        .w_full()
        .bg(surface())
        .rounded(px(RADIUS_CARD))
        .shadow(shadow::frame())
}

/// Hairline horizontal separator (1pt `border()`).
pub fn separator() -> Div {
    div().w_full().h(px(1.)).flex_shrink_0().bg(row_divider())
}

/// Compact 6pt semantic status dot for clean row scanning.
pub fn status_dot(color: Hsla) -> Div {
    div()
        .w(px(7.))
        .h(px(7.))
        .flex_shrink_0()
        .rounded_full()
        .bg(color)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    Neutral,
    Purple,
    Green,
    Amber,
    Red,
    Cyan,
}

/// Borderless, 20pt Quiet-style badge/pill (soft tinted fill + high-contrast ink).
pub fn pill(label: impl Into<SharedString>, tone: PillTone) -> Div {
    let (bg, fg): (Hsla, Hsla) = match tone {
        PillTone::Neutral => (surface_subtle(), muted()),
        PillTone::Purple => (purple_soft(), purple_text()),
        PillTone::Green => (green_soft(), green_text()),
        PillTone::Amber => (amber_soft(), amber_text()),
        PillTone::Red => (red_soft(), red_text()),
        PillTone::Cyan => (cyan_soft(), cyan_text()),
    };

    h_flex()
        .flex_shrink_0()
        .h(px(20.))
        .px(px(8.))
        .items_center()
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into())
}

/// Vega-style segmented track container (`muted` track, 3pt inset, rounded-lg).
pub fn segmented_track() -> Div {
    h_flex()
        .items_center()
        .p(px(3.))
        .gap(px(2.))
        .rounded(px(RADIUS_MD))
        .bg(surface_subtle())
}

/// One segment inside `segmented_track()`.
pub fn segment_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let mut el = h_flex()
        .id(id)
        .h(px(26.))
        .px(px(10.))
        .items_center()
        .justify_center()
        .gap(px(5.))
        .rounded(px(RADIUS_SM - 1.))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer();
    if active {
        el = el
            .bg(if is_dark() {
                hex(0x323232)
            } else {
                hex(neutral::N0)
            })
            .text_color(text())
            .shadow(shadow::rest());
    } else {
        el = el
            .text_color(muted())
            .hover(|s| s.text_color(text()).bg(surface_hover()));
    }
    el.child(label.into())
}

pub fn native_window_appearance(pref: AppAppearance) -> Option<WindowAppearance> {
    match pref {
        AppAppearance::Light => Some(WindowAppearance::Light),
        AppAppearance::Dark => Some(WindowAppearance::Dark),
        AppAppearance::System => None,
    }
}

/// Apply the resolved Light or Dark restrained-neutral palette onto `gpui-component` + `gpui-base`.
///
/// Syncs the native window appearance override (`NSApplication.appearance` on macOS) before
/// resolving `AppAppearance::System`, so switching back from a forced Light/Dark override
/// reads the live OS appearance rather than the previously forced window appearance.
pub fn apply_appearance(
    pref: AppAppearance,
    window_appearance: Option<WindowAppearance>,
    cx: &mut App,
) {
    cx.set_window_appearance(native_window_appearance(pref));
    let effective_window_appearance = window_appearance.unwrap_or_else(|| cx.window_appearance());
    let dark = resolve_is_dark(pref, effective_window_appearance);
    IS_DARK.store(dark, Ordering::Relaxed);

    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    // Load gpui-component's base Light or Dark theme first, then project our Neutral tokens onto it.
    Theme::change(mode, None, cx);

    Theme::update(cx, |theme| {
        theme.mode = mode;
        theme.radius = px(RADIUS_SM);
        theme.radius_lg = px(RADIUS_LG);

        let c = &mut theme.colors;
        c.background = canvas();
        c.foreground = text();
        c.muted = surface_subtle();
        c.muted_foreground = muted();
        c.border = border();
        c.input = border_strong();
        c.ring = ring();

        c.title_bar = canvas();
        c.title_bar_border = border();

        c.popover = if dark {
            hex(neutral::N800)
        } else {
            hex(neutral::N0)
        };
        c.popover_foreground = text();

        c.list = c.popover;
        c.list_even = c.popover;
        c.list_hover = surface_hover();
        c.list_active = surface_selected();
        c.list_active_border = border_strong();

        c.primary = accent();
        c.primary_hover = accent_hover();
        c.primary_active = accent_active();
        c.primary_foreground = accent_fg();

        c.button_primary = accent();
        c.button_primary_hover = accent_hover();
        c.button_primary_active = accent_active();
        c.button_primary_foreground = accent_fg();

        c.secondary = surface_subtle();
        c.secondary_hover = if dark { hex(0x303030) } else { hex(0xebebeb) };
        c.secondary_active = if dark {
            hex(0x3a3a3a)
        } else {
            hex(neutral::N200)
        };
        c.secondary_foreground = text();

        // Outline/default buttons follow Quiet/Vega: crisp field fill on 1px input hairline.
        c.button = if dark {
            rgba_u8(255, 255, 255, 0.05)
        } else {
            hex(neutral::N0)
        };
        c.button_hover = if dark {
            rgba_u8(255, 255, 255, 0.09)
        } else {
            hex(neutral::N100)
        };
        c.button_active = if dark {
            rgba_u8(255, 255, 255, 0.13)
        } else {
            hex(neutral::N200)
        };
        c.button_foreground = text();

        c.accent = surface_selected();
        c.accent_foreground = text();

        c.switch = pick(neutral::N300, neutral::N600);
        c.switch_thumb = pick(neutral::N0, neutral::N950);

        c.success = green();
        c.warning = amber();
        c.danger = red();
        c.info = cyan();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn resolve_is_dark_respects_system_light_and_dark() {
        assert!(!resolve_is_dark(
            AppAppearance::Light,
            WindowAppearance::Dark
        ));
        assert!(!resolve_is_dark(
            AppAppearance::Light,
            WindowAppearance::VibrantDark
        ));
        assert!(resolve_is_dark(
            AppAppearance::Dark,
            WindowAppearance::Light
        ));
        assert!(resolve_is_dark(
            AppAppearance::Dark,
            WindowAppearance::VibrantLight
        ));
        assert!(!resolve_is_dark(
            AppAppearance::System,
            WindowAppearance::Light
        ));
        assert!(!resolve_is_dark(
            AppAppearance::System,
            WindowAppearance::VibrantLight
        ));
        assert!(resolve_is_dark(
            AppAppearance::System,
            WindowAppearance::Dark
        ));
        assert!(resolve_is_dark(
            AppAppearance::System,
            WindowAppearance::VibrantDark
        ));
    }

    #[::core::prelude::v1::test]
    fn appearance_cycle_visits_all_modes() {
        let a = AppAppearance::System;
        let b = a.next();
        let c = b.next();
        let d = c.next();
        assert_eq!(
            (a, b, c, d),
            (
                AppAppearance::System,
                AppAppearance::Light,
                AppAppearance::Dark,
                AppAppearance::System
            )
        );
    }

    #[::core::prelude::v1::test]
    fn native_window_appearance_maps_overrides_and_system_reset() {
        assert_eq!(
            native_window_appearance(AppAppearance::Light),
            Some(WindowAppearance::Light)
        );
        assert_eq!(
            native_window_appearance(AppAppearance::Dark),
            Some(WindowAppearance::Dark)
        );
        assert_eq!(native_window_appearance(AppAppearance::System), None);
    }
}
