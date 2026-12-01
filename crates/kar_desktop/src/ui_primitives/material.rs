//! Window glass for navigation chrome, with a denser finish for text over the conversation.
use super::{R_CARD, StudioPalette};
use gpui::{prelude::*, *};
use std::sync::OnceLock;

fn reduce_transparency() -> bool {
    static REDUCED: OnceLock<bool> = OnceLock::new();
    *REDUCED.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            objc2_app_kit::NSWorkspace::sharedWorkspace()
                .accessibilityDisplayShouldReduceTransparency()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    })
}

pub(crate) fn native_glass() -> bool {
    cfg!(target_os = "macos") && !reduce_transparency()
}

// GPUI Kit lays down its theme background at the root, beneath the workbench. Only
// that layer needs to clear for the window manager to composite the blurred desktop.
pub(crate) fn init_window_glass(cx: &mut App) {
    if native_glass() {
        gpui_kit::base::Root::register_plugin::<GlassBackdrop>(cx, |_, _| GlassBackdrop);
    }
}

struct GlassBackdrop;

impl gpui_kit::base::RootPlugin for GlassBackdrop {
    fn style(&self, root: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
        root.style().background = Some(transparent_black().into());
    }
}

impl Render for GlassBackdrop {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(crate) fn window_tint(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return s.stage;
    }
    if s.dark {
        // Grok Build liquid glass dark wash (42% black over macOS native vibrancy blur).
        black().opacity(0.42)
    } else {
        // Grok Build liquid glass light wash (18% luminous white frost).
        white().opacity(0.18)
    }
}

/// Translucent glass ground for the left sidebar (`36%` dark / `42%` light).
pub(crate) fn sidebar_surface(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return if s.dark {
            s.surface
        } else {
            s.tray.blend(s.ink.opacity(0.025))
        };
    }
    if s.dark {
        s.surface.opacity(0.36)
    } else {
        white().opacity(0.42)
    }
}

/// Leave some tonal room below white glass so cards keep a visible edge.
pub(crate) fn surface_ground(s: &StudioPalette) -> Hsla {
    if s.dark {
        if native_glass() {
            s.surface.opacity(0.68)
        } else {
            s.surface
        }
    } else if native_glass() {
        s.tray.blend(s.ink.opacity(0.045)).opacity(0.76)
    } else {
        s.tray.blend(s.ink.opacity(0.055))
    }
}

/// A shared frosted glass ground for navigation and right-dock panels.
pub(crate) fn panel_surface(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return if s.dark {
            s.surface
        } else {
            s.tray.blend(s.ink.opacity(0.025))
        };
    }
    if s.dark {
        s.surface.opacity(0.68)
    } else {
        s.tray.blend(s.ink.opacity(0.02)).opacity(0.80)
    }
}

/// Main reading stage with Grok Build liquid glass translucency in Dark mode (`72%`)
/// and luminous crisp frosted ground in Light mode (`92%`) so CoreText subpixel glyphs
/// remain razor-sharp across both themes.
pub(crate) fn reading_surface(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return s.surface;
    }
    if s.dark {
        s.surface.opacity(0.74)
    } else {
        s.surface.opacity(0.92)
    }
}

pub(crate) fn frosted_card(s: &StudioPalette) -> Div {
    frost(s, R_CARD, 0.055, if s.dark { 0.68 } else { 1.0 })
}

pub(crate) fn frosted_composer(s: &StudioPalette) -> Div {
    frost(s, 12., 0.075, if s.dark { 0.78 } else { 1.0 })
}

pub(crate) fn frosted_panel(s: &StudioPalette) -> Div {
    // Menus and popovers hover over transcripts — keep dense liquid glass legibility.
    frost(s, 10., 0.095, if s.dark { 0.92 } else { 1.0 })
        .shadow(s.popover_shadow())
}

fn frost(s: &StudioPalette, radius: f32, lift: f32, density: f32) -> Div {
    let tint = if s.dark {
        s.card.blend(white().opacity(lift))
    } else {
        s.card.blend(s.tray.opacity(0.08))
    };
    let opacity = if native_glass() { density } else { 1. };
    div()
        .rounded(px(radius))
        .bg(tint.opacity(opacity))
        .border_1()
        .border_color(if s.dark {
            white().opacity(0.095)
        } else {
            black().opacity(0.09)
        })
        .when(s.dark, |card| {
            card.shadow(vec![BoxShadow {
                color: black().opacity(0.24),
                offset: point(px(0.), px(2.)),
                blur_radius: px(10.),
                spread_radius: px(-3.),
                inset: false,
            }])
        })
        .when(!s.dark, |card| {
            card.shadow(vec![BoxShadow {
                color: s.ink.opacity(0.05),
                offset: point(px(0.), px(1.)),
                blur_radius: px(4.),
                spread_radius: px(-1.),
                inset: false,
            }])
        })
}
