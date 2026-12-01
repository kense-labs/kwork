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
        // Grok Build (`fvl.dark`): 42% dark wash over native macOS `Sidebar` vibrancy.
        black().opacity(0.42)
    } else {
        // Grok Build (`fvl.light`): 16% luminous white wash over native macOS `Sidebar` vibrancy.
        white().opacity(0.16)
    }
}

/// Translucent glass ground for the left sidebar (`36%` dark `#101010` / `42%` light `#f5f5f5`,
/// matching Grok Build `--glass-sidebar-surface-background` over `NSVisualEffectMaterial::Sidebar`).
pub(crate) fn sidebar_surface(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return s.stage;
    }
    if s.dark {
        s.stage.opacity(0.36)
    } else {
        s.stage.opacity(0.42)
    }
}

/// Dense surface for secondary floating containers over live transcripts.
#[allow(dead_code)]
pub(crate) fn surface_ground(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return if s.dark {
            s.surface
        } else {
            s.stage.blend(s.ink.opacity(0.03))
        };
    }
    if s.dark {
        s.surface.opacity(0.97)
    } else {
        s.stage
    }
}

/// Shared frosted glass ground for the Right Dock and side inspectors — matches Grok Build's
/// `--glass-editor-surface-background` (`72%` dark `#141414` / `84%` light `#fcfcfc`) so the
/// center stage and right dock share the same crisp airy glass plane.
pub(crate) fn panel_surface(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return s.surface;
    }
    if s.dark {
        s.surface.opacity(0.72)
    } else {
        s.surface.opacity(0.84)
    }
}

/// Main reading stage matching Grok Build's `--glass-chat-surface-background`
/// (`72%` dark `#141414` / `84%` light `#fcfcfc`) over native `NSVisualEffectMaterial::Sidebar`.
pub(crate) fn reading_surface(s: &StudioPalette) -> Hsla {
    if !native_glass() {
        return s.surface;
    }
    if s.dark {
        s.surface.opacity(0.72)
    } else {
        s.surface.opacity(0.84)
    }
}

pub(crate) fn frosted_card(s: &StudioPalette) -> Div {
    frost(s, R_CARD, 0.04, if s.dark { 0.80 } else { 1.0 })
}

pub(crate) fn frosted_composer(s: &StudioPalette) -> Div {
    frost(s, 12., 0.055, if s.dark { 0.88 } else { 1.0 })
}

pub(crate) fn frosted_panel(s: &StudioPalette) -> Div {
    // Menus and floating modals hover over transcripts — keep dense legibility with zero text ghosting.
    frost(s, 10., 0.07, if s.dark { 0.97 } else { 1.0 })
        .shadow(s.popover_shadow())
}

fn frost(s: &StudioPalette, radius: f32, lift: f32, density: f32) -> Div {
    let tint = if s.dark {
        s.card.blend(white().opacity(lift))
    } else {
        s.card
    };
    let opacity = if native_glass() { density } else { 1. };
    div()
        .rounded(px(radius))
        .bg(tint.opacity(opacity))
        .border_1()
        .border_color(if s.dark {
            white().opacity(0.085)
        } else {
            black().opacity(0.085)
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
                color: s.ink.opacity(0.045),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(-1.),
                inset: false,
            }])
        })
}

#[cfg(test)]
mod tests {
    use super::{
        StudioPalette, native_glass, panel_surface, reading_surface, sidebar_surface, window_tint,
    };
    use gpui::TestAppContext;
    use kui::ThemeMode;

    #[gpui::test]
    fn grok_build_glass_surfaces_preserve_panel_reading_parity_and_contrast_hierarchy(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            crate::init_runtime_ui(cx);
            for (mode, dark) in [(ThemeMode::Light, false), (ThemeMode::Dark, true)] {
                crate::apply_unified_theme(mode, cx);
                let s = StudioPalette::get(cx);
                assert_eq!(s.dark, dark);

                let tint = window_tint(&s);
                let sb = sidebar_surface(&s);
                let panel = panel_surface(&s);
                let read = reading_surface(&s);

                // Right Dock (`panel_surface`) and Center Reading Stage (`reading_surface`)
                // share the exact same Grok Build chrome glass finish (`0.84` light / `0.72` dark).
                assert_eq!(
                    panel, read,
                    "panel_surface must match reading_surface (dark={dark})"
                );

                // Sidebar glass must be more translucent than reading stage when native glass is on.
                if native_glass() {
                    assert!(
                        sb.a < read.a,
                        "sidebar alpha {} should be < reading alpha {}",
                        sb.a,
                        read.a
                    );
                    assert!(tint.a > 0.10 && tint.a < 0.60);
                } else {
                    assert_eq!(sb.a, 1.0);
                    assert_eq!(read.a, 1.0);
                }

                // Elevated card must step away from stage surface in the proper tonal direction.
                if dark {
                    assert!(s.card.l > s.surface.l && s.surface.l > s.stage.l);
                    assert!(s.ink.l > 0.90);
                } else {
                    assert!(s.card.l >= s.surface.l && s.surface.l > s.stage.l);
                    assert!(s.ink.l < 0.15);
                }
            }
        });
    }
}
