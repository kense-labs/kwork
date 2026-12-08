//! How Kar Desktop feels under the hand: buttons, menus, disclosures and the toast.
//!
//! [`Tactile`] is the one pressable surface in the app. It carries the physics of KUI's
//! `pro_btn` to any content: the pointer's wash blends in on a snappy spring, a press insets
//! the painted face while the hit box stays put so neighbours never shift, and a lit state
//! (selected row, open menu trigger) glides in rather than snapping. Surfaces are told apart
//! by fill, never by an outline.

use std::{
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};
use gpui_kit::component::tooltip::Tooltip;
use kui::{
    components::copy_button::CopyButton,
    components::pro_chrome::{pro_ease, pro_eid, pro_fold, pro_mix_color, pro_presence},
    primitives::{
        family::{PhaseClock, Slide, disabled_motion},
        glyph::{self, Glyph, morph_mark},
        pro_icons::{ProIcon, pro_icon},
    },
};

use crate::ui_primitives::{
    CTRL_H, CTRL_SM_H, CTRL_XS_H, FS_CONTROL, FS_META, FS_UI, ICON, ICON_SM, ICON_XS, LH_CONTROL,
    LH_META, R_CTRL, R_PILL, R_SM, ROW_H, StudioPalette,
};

/// Show the full label on hover only when GPUI actually ellipsized its single line.
pub(crate) fn overflow_label(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> InteractiveText {
    let label = label.into();
    let text = StyledText::new(label.clone());
    let layout = text.layout().clone();
    InteractiveText::new(id, text).tooltip(move |_, window, cx| {
        (layout.text() != label.as_ref()).then(|| Tooltip::new(label.clone()).build(window, cx))
    })
}

pub(crate) fn copy_with_hint(
    id: String,
    label: impl Into<SharedString>,
    button: Entity<CopyButton>,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(SharedString::from(id))
        .flex_none()
        .child(button)
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

pub(crate) fn copy_text_button(
    key: String,
    label: impl Into<SharedString>,
    text: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let label = label.into();
    let state_key = SharedString::from(format!("{key}-{label}"));
    let button = window.use_keyed_state(state_key, cx, |_, _| {
        CopyButton::new(key.clone(), text.clone(), label.clone()).toolbar()
    });
    button.update(cx, |b, _| b.set_text(text));
    copy_with_hint(format!("{key}-tip"), label, button)
}

pub(crate) mod selection;

type ClickFn = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
/// Called when a menu should close because of a press somewhere else.
pub type DismissFn = Rc<dyn Fn(&mut Window, &mut App)>;

struct TactileAnim {
    hover: Slide,
    press: Slide,
    lit: Slide,
    focus: Option<FocusHandle>,
}

/// A pressable surface with spring hover, tactile press and an optional lit state.
///
/// Lay it out with the usual style methods and give it children like a `div`; those apply to
/// the hit box. The fill and corner radius are painted beneath the children.
#[derive(IntoElement)]
pub struct Tactile {
    id: ElementId,
    style: StyleRefinement,
    children: Vec<AnyElement>,
    hover_glyph: Option<Box<dyn FnOnce(f32) -> AnyElement>>,
    rest: Hsla,
    hover: Hsla,
    lit_fill: Hsla,
    outline: Option<(Hsla, Hsla)>,
    elevated: bool,
    lit: bool,
    radius: f32,
    face_inset: f32,
    disabled: bool,
    inert: bool,
    ink: Option<(Hsla, Hsla)>,
    on_click: Option<ClickFn>,
    tip: Option<SharedString>,
    tip_above: bool,
    aria: Option<SharedString>,
    role: Role,
    selection: Option<bool>,
    expanded: Option<bool>,
    focus: Option<FocusHandle>,
    tab_stop: bool,
}

impl Tactile {
    /// Nothing at rest, a quiet wash under the pointer. Toolbar buttons, rows, menu items.
    pub fn ghost(id: impl Into<ElementId>, s: &StudioPalette) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            children: Vec::new(),
            hover_glyph: None,
            rest: transparent_black(),
            hover: s.hover,
            lit_fill: s.active,
            outline: None,
            elevated: false,
            lit: false,
            radius: R_CTRL,
            face_inset: 0.,
            disabled: false,
            inert: false,
            ink: None,
            on_click: None,
            tip: None,
            tip_above: false,
            aria: None,
            role: Role::Button,
            selection: None,
            expanded: None,
            focus: None,
            tab_stop: true,
        }
    }

    /// Inline disclosures use the label and chevron for pointer feedback.
    pub fn inline(id: impl Into<ElementId>, s: &StudioPalette) -> Self {
        Self {
            hover: transparent_black(),
            ..Self::ghost(id, s)
        }
    }

    /// A quiet fill. Secondary actions and chips: present with subtle hover elevation.
    pub fn soft(id: impl Into<ElementId>, s: &StudioPalette) -> Self {
        Self {
            rest: s.soft,
            hover: pro_mix_color(s.soft, s.ink, 0.075),
            lit_fill: pro_mix_color(s.soft, s.ink, 0.11),
            elevated: true,
            ..Self::ghost(id, s)
        }
    }

    /// Solid primary action with tactile hover lift & press shadow collapse.
    pub fn primary(id: impl Into<ElementId>, s: &StudioPalette) -> Self {
        Self {
            rest: s.primary,
            hover: pro_mix_color(s.primary, s.on_primary, 0.14),
            lit_fill: s.primary,
            elevated: true,
            ink: Some((s.on_primary, s.on_primary)),
            ..Self::ghost(id, s)
        }
    }

    /// Crisp 1px outlined surface whose border insets cleanly with the face on press.
    pub fn outlined(mut self, rest_border: Hsla, hover_border: Hsla) -> Self {
        self.outline = Some((rest_border, hover_border));
        self.elevated = true;
        self
    }

    /// Enable or disable subtle hover/press micro-shadow elevation.
    pub fn elevated(mut self, enabled: bool) -> Self {
        self.elevated = enabled;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    /// Inset just the painted face of a button, keeping its full hit and focus area.
    pub fn face_inset(mut self, inset: f32) -> Self {
        self.face_inset = inset;
        self
    }

    /// Override the resting and hovered fills (automatically ensures perceptible hover contrast).
    pub fn fills(mut self, rest: Hsla, hover: Hsla) -> Self {
        self.rest = rest;
        self.hover = if (rest.h - hover.h).abs() < 0.001
            && (rest.s - hover.s).abs() < 0.001
            && (rest.l - hover.l).abs() < 0.001
            && (rest.a - hover.a).abs() < 0.001
        {
            let target = if rest.l > 0.55 { black() } else { white() };
            pro_mix_color(rest, target, 0.12)
        } else {
            hover
        };
        self
    }

    /// Selected, or the trigger of an open menu.
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }

    /// Fill used while lit. Transparent leaves the highlight to a shared sliding indicator.
    pub fn lit_fill(mut self, fill: Hsla) -> Self {
        self.lit_fill = fill;
        self
    }

    /// Text colour at rest and under the pointer, for children that inherit it.
    pub fn ink(mut self, rest: Hsla, hover: Hsla) -> Self {
        self.ink = Some((rest, hover));
        self
    }

    /// Dimmed and not pressable.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shown at full strength but not pressable: a fact on display rather than a choice.
    pub fn inert(mut self) -> Self {
        self.disabled = true;
        self.inert = true;
        self
    }

    /// Hover hint. Icon-only buttons always have one.
    pub fn tip(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if self.aria.is_none() {
            self.aria = Some(text.clone());
        }
        self.tip = Some(text);
        self
    }

    /// Render the hover hint above the control so native child `NSView` surfaces
    /// (such as `WKWebView`) directly below a toolbar never clip the tooltip.
    pub fn tip_above(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if self.aria.is_none() {
            self.aria = Some(text.clone());
        }
        self.tip = Some(text);
        self.tip_above = true;
        self
    }

    pub fn aria(mut self, label: impl Into<SharedString>) -> Self {
        self.aria = Some(label.into());
        self
    }

    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// Animate the glyph using the same hover spring as the button. Touch and keyboard show its action.
    pub fn hover_glyph(mut self, render: impl FnOnce(f32) -> AnyElement + 'static) -> Self {
        self.hover_glyph = Some(Box::new(render));
        self
    }

    pub fn on_press<V: 'static>(
        mut self,
        cx: &Context<V>,
        f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(cx.listener(
            move |view, _: &ClickEvent, window, cx| f(view, window, cx),
        )));
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for Tactile {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Tactile {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Tactile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let lit_target = f32::from(self.lit);
        let anim = window.use_keyed_state(pro_eid(&self.id, "tactile"), cx, |_, _| TactileAnim {
            hover: Slide::snappy(0.),
            press: Slide::snappy(0.),
            lit: Slide::snappy(lit_target),
            focus: None,
        });
        let (hov, down, lit, button_focus) = anim.update(cx, |a, cx| {
            a.lit.set(lit_target, cx);
            if self.disabled {
                a.hover.reset(0.);
                a.press.reset(0.);
            }
            let focus = (!self.disabled && self.selection.is_none()).then(|| {
                let handle = a
                    .focus
                    .get_or_insert_with(|| cx.focus_handle().tab_stop(self.tab_stop));
                if handle.tab_stop != self.tab_stop {
                    *handle = handle.clone().tab_stop(self.tab_stop);
                }
                handle.clone()
            });
            (
                a.hover.get(window, cx).clamp(0., 1.),
                a.press.get(window, cx).clamp(0., 1.),
                a.lit.get(window, cx).clamp(0., 1.),
                focus,
            )
        });

        let disabled = self.disabled;
        let dimmed = disabled && !self.inert;
        let base = pro_mix_color(self.rest, self.lit_fill, lit);
        let face = if disabled {
            base
        } else {
            pro_mix_color(base, self.hover, hov * (1. - 0.55 * lit))
        };
        let radius = self.radius;
        let face_inset = self.face_inset;
        let reduce_motion = disabled_motion(cx);
        let down = if reduce_motion || disabled { 0. } else { down };
        let palette = StudioPalette::get(cx);
        let focus_ring = palette.pro.focus;
        let dark_mode = palette.dark;
        let outline_pair = self.outline;
        let elevated = self.elevated && !disabled;
        let button_focus = self.focus.or(button_focus);
        let show_button_ring = window.last_input_was_keyboard()
            && button_focus
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window));

        // The face is painted, not laid out: pressing insets it without moving the hit box,
        // while hover lifts a crisp micro-shadow that collapses cleanly on click.
        let paint_face = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let face_bounds = bounds.inset(px(face_inset));
                let bw = f32::from(face_bounds.size.width);
                let bh = f32::from(face_bounds.size.height);
                if bw <= 1. || bh <= 1. {
                    return;
                }
                let ix = (bw * 0.020 * down).clamp(0., 2.0);
                let iy = (bh * 0.038 * down).clamp(0., 1.2);
                let rect = Bounds::new(
                    point(face_bounds.origin.x + px(ix), face_bounds.origin.y + px(iy)),
                    size(px((bw - 2. * ix).max(1.)), px((bh - 2. * iy).max(1.))),
                );
                let r = px(radius)
                    .min(rect.size.width / 2.)
                    .min(rect.size.height / 2.);
                if elevated && down < 0.92 {
                    let base_a = if dark_mode { 0.16 } else { 0.035 };
                    let lift_a = if dark_mode { 0.14 } else { 0.045 };
                    let sh_alpha = (base_a + lift_a * hov) * (1.0 - down);
                    if sh_alpha > 0.004 {
                        let sh_rect = Bounds::new(
                            point(rect.origin.x, rect.origin.y + px(1.0 + 0.5 * hov)),
                            rect.size,
                        );
                        window.paint_quad(
                            fill(sh_rect, hsla(0., 0., 0., sh_alpha)).corner_radii(r),
                        );
                    }
                }
                if face.a > 0.001 {
                    window.paint_quad(fill(rect, face).corner_radii(r));
                }
                if let Some((b_rest, b_hov)) = outline_pair {
                    let b_col = if disabled {
                        b_rest
                    } else {
                        pro_mix_color(b_rest, b_hov, hov.max(lit))
                    };
                    if b_col.a > 0.001 {
                        window.paint_quad(
                            outline(rect, b_col, BorderStyle::default()).corner_radii(r),
                        );
                    }
                }
                if show_button_ring {
                    window.paint_quad(
                        outline(bounds, focus_ring, BorderStyle::default()).corner_radii(r + px(face_inset)),
                    );
                }
            },
        )
        .absolute()
        .inset_0();

        // Defaults first, so the caller's layout choices win.
        let mut root = div()
            .id(self.id)
            .text_size(palette.font_size(FS_CONTROL))
            .line_height(palette.line_height(LH_CONTROL))
            .relative()
            .flex()
            .items_center()
            .rounded(px(radius));
        root.style().refine(&self.style);

        let set_hover = {
            let anim = anim.clone();
            move |inside: &bool, window: &mut Window, cx: &mut App| {
                anim.update(cx, |a, cx| {
                    a.hover.set(f32::from(*inside), cx);
                    if !*inside {
                        a.press.set(0., cx);
                    }
                    cx.notify();
                });
                window.refresh();
            }
        };
        let set_press = |to: f32| {
            let anim = anim.clone();
            move |window: &mut Window, cx: &mut App| {
                anim.update(cx, |a, cx| {
                    a.press.set(to, cx);
                    cx.notify();
                });
                window.refresh();
            }
        };
        let press_down = set_press(1.);
        let press_up = set_press(0.);
        let press_up_out = set_press(0.);
        let key_down = set_press(1.);
        let key_up = set_press(0.);
        let on_click = self.on_click;
        let selection_control = self.selection.is_some();

        let tip_above = self.tip_above;
        let show_above_tip = tip_above && !disabled && hov > 0.88 && down < 0.08;
        let tip_text = self.tip;

        root.role(self.role)
            .when_some(button_focus, |d, focus| d.track_focus(&focus))
            .when_some(self.selection, |d, selected| {
                if self.role == Role::RadioButton {
                    d.aria_toggled(selected.into())
                } else {
                    d.aria_selected(selected)
                }
            })
            .when_some(self.aria, |d, label| d.aria_label(label))
            .when_some(self.expanded, |d, open| d.aria_expanded(open))
            .when_some(self.ink, |d, (rest, hovered)| {
                d.text_color(if disabled {
                    rest
                } else {
                    pro_mix_color(rest, hovered, hov.max(lit))
                })
            })
            .when(dimmed, |d| d.opacity(0.5))
            .when(!disabled, |d| {
                d.tab_index(0)
                    .tab_stop(self.tab_stop)
                    .cursor_pointer()
                    .when(selection_control, |d| {
                        d.border_1()
                            .border_color(transparent_black())
                            .focus_visible(move |st| st.border_color(focus_ring))
                    })
                    .on_hover(set_hover)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        gpui_kit::component::GlobalState::suppress_text_selection(cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        press_down(window, cx)
                    })
                    .on_mouse_up(MouseButton::Left, move |_, window, cx| press_up(window, cx))
                    .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                        press_up_out(window, cx)
                    })
                    .on_key_down(move |ev, window, cx| {
                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                            key_down(window, cx);
                        }
                    })
                    .on_key_up(move |ev, window, cx| {
                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                            key_up(window, cx);
                        }
                    })
                    .when_some(on_click, |d, f| {
                        d.on_click(move |ev, window, cx| {
                            cx.stop_propagation();
                            f(ev, window, cx);
                        })
                    })
            })
            .when(!tip_above, |d| {
                d.when_some(tip_text.clone(), |d, text| {
                    d.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
                })
            })
            .when(show_above_tip, |d| {
                d.when_some(tip_text, |d, text| {
                    let pill = div()
                        .px(px(8.))
                        .py(px(3.5))
                        .rounded(px(R_SM))
                        .bg(palette.card)
                        .border_1()
                        .border_color(palette.line_strong)
                        .text_size(palette.font_size(FS_META))
                        .line_height(px(16.))
                        .text_color(palette.ink)
                        .whitespace_nowrap()
                        .child(text);
                    d.child(
                        div().absolute().size_0().top_0().left_0().child(
                            deferred(
                                anchored()
                                    .anchor(Anchor::BottomLeft)
                                    .offset(point(px(0.), px(-6.)))
                                    .snap_to_window_with_margin(Edges::all(px(8.)))
                                    .child(pill),
                            )
                            .with_priority(130),
                        ),
                    )
                })
            })
            .child(paint_face)
            .children(self.children)
            .when_some(self.hover_glyph, |d, glyph| {
                let reveal = if show_button_ring || window.last_input_was_touch() { 1. } else { hov };
                d.child(glyph(reveal))
            })
    }
}

// ── Buttons (Strict 3-Tier Scale: 32px Standard / 28px Compact / 24px Micro) ─

/// Standard `32×32` square icon-only button (`CTRL_H`, `R_CTRL`). Always carries a hover hint.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: ProIcon,
    tip: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    Tactile::ghost(id, s)
        .size(px(CTRL_H))
        .flex_none()
        .justify_center()
        .tip(tip)
        .child(pro_icon(icon, ICON, s.text))
}

/// Compact `28×28` square icon-only button (`CTRL_SM_H`, `R_SM`) for dense subbars and sidebars.
pub fn icon_button_sm(
    id: impl Into<ElementId>,
    icon: ProIcon,
    tip: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    Tactile::ghost(id, s)
        .size(px(CTRL_SM_H))
        .radius(R_SM)
        .flex_none()
        .justify_center()
        .tip(tip)
        .child(pro_icon(icon, ICON, s.text))
}

/// Micro `24×24` square icon-only button (`CTRL_XS_H`, `R_SM`) for inline row hover actions.
pub fn icon_button_xs(
    id: impl Into<ElementId>,
    icon: ProIcon,
    tip: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    Tactile::ghost(id, s)
        .size(px(CTRL_XS_H))
        .radius(R_SM)
        .flex_none()
        .justify_center()
        .tip(tip)
        .child(pro_icon(icon, ICON_SM, s.muted))
}

/// Compact `24×24` close action shared by tabs, chips and search fields.
pub fn close_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    Tactile::ghost(id, s)
        .size(px(CTRL_XS_H))
        .flex_none()
        .radius(R_SM)
        .justify_center()
        .tip(label)
        .child(pro_icon(ProIcon::Close, ICON_SM, s.muted))
}

/// Standard `32px` labelled button with no fill at rest, for quiet secondary actions.
pub fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::ghost(id, s)
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_H))
        .px(px(10.))
        .gap(px(6.))
        .text_size(s.font_size(FS_CONTROL))
        .line_height(s.line_height(LH_CONTROL))
        .ink(s.text, s.ink)
        .child(label)
}

/// Compact `28px` ghost text button (`CTRL_SM_H`, `R_SM`, `FS_META`).
pub fn text_button_sm(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::ghost(id, s)
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_SM_H))
        .px(px(8.))
        .radius(R_SM)
        .gap(px(5.))
        .text_size(s.font_size(FS_META))
        .line_height(s.line_height(LH_META))
        .ink(s.text, s.ink)
        .child(label)
}

/// Standard `32px` labelled button on a quiet fill with subtle hover lift.
pub fn soft_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::soft(id, s)
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_H))
        .px(px(12.))
        .gap(px(6.))
        .text_size(s.font_size(FS_CONTROL))
        .line_height(s.line_height(LH_CONTROL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.ink)
        .child(label)
}

/// Compact `28px` labelled soft button (`CTRL_SM_H`, `R_SM`, `FS_META`).
pub fn soft_button_sm(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::soft(id, s)
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_SM_H))
        .px(px(10.))
        .radius(R_SM)
        .gap(px(5.))
        .text_size(s.font_size(FS_META))
        .line_height(s.line_height(LH_META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.ink)
        .child(label)
}

/// Standard `32px` outlined button (`s.card` fill + `1px` inset border).
pub fn outline_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::ghost(id, s)
        .fills(s.card, pro_mix_color(s.card, s.ink, 0.05))
        .outlined(s.line, s.line_strong)
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_H))
        .px(px(12.))
        .gap(px(6.))
        .text_size(s.font_size(FS_CONTROL))
        .line_height(s.line_height(LH_CONTROL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.ink)
        .child(label)
}

/// Standard `32px` primary action button.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::primary(id, s)
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_H))
        .px(px(12.))
        .gap(px(6.))
        .text_size(s.font_size(FS_CONTROL))
        .line_height(s.line_height(LH_CONTROL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.on_primary)
        .child(label)
}

/// Compact `28px` primary action button (`CTRL_SM_H`, `R_SM`, `FS_META`).
pub fn primary_button_sm(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::primary(id, s)
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_SM_H))
        .px(px(10.))
        .radius(R_SM)
        .gap(px(5.))
        .text_size(s.font_size(FS_META))
        .line_height(s.line_height(LH_META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.on_primary)
        .child(label)
}

/// Standard `32px` destructive / danger action button.
pub fn danger_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::soft(id, s)
        .fills(
            s.pro.red_soft,
            pro_mix_color(s.pro.red_soft, s.pro.red_ink, 0.14),
        )
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_H))
        .px(px(12.))
        .gap(px(6.))
        .text_size(s.font_size(FS_CONTROL))
        .line_height(s.line_height(LH_CONTROL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.pro.red_ink)
        .child(label)
}

/// Compact `28px` destructive / danger button (`CTRL_SM_H`, `R_SM`, `FS_META`).
pub fn danger_button_sm(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::soft(id, s)
        .fills(
            s.pro.red_soft,
            pro_mix_color(s.pro.red_soft, s.pro.red_ink, 0.14),
        )
        .aria(label.clone())
        .flex_none()
        .h(px(CTRL_SM_H))
        .px(px(10.))
        .radius(R_SM)
        .gap(px(5.))
        .text_size(s.font_size(FS_META))
        .line_height(s.line_height(LH_META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.pro.red_ink)
        .child(label)
}

// ── Menus ───────────────────────────────────────────────────────────────────

/// Which corner of its trigger a menu hangs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPlacement {
    /// Below the trigger, left edges aligned.
    BelowStart,
    /// Below the trigger, right edges aligned.
    BelowEnd,
    /// Above the trigger, left edges aligned.
    AboveStart,
    /// Above the trigger, right edges aligned.
    AboveEnd,
}

/// A trigger and the menu that hangs from it.
pub fn menu_host(trigger: impl IntoElement, menu: AnyElement) -> Div {
    div().relative().flex_none().child(trigger).child(menu)
}

pub(crate) struct MenuSize {
    pub width: f32,
    pub max_height: f32,
}

impl From<f32> for MenuSize {
    fn from(width: f32) -> Self {
        Self {
            width,
            max_height: 360.,
        }
    }
}

/// A floating menu. Drawn at the given `deferred` priority (110 on workbench, 125 above open
/// modals) with an occluding full-window dismiss shield while open so outside clicks cleanly
/// dismiss the menu without clicking through to underlying controls, and bounded in height so
/// long lists scroll smoothly inside narrow windows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_popup_with_priority(
    id: impl Into<ElementId>,
    open: bool,
    placement: MenuPlacement,
    dimensions: impl Into<MenuSize>,
    rows: Vec<AnyElement>,
    on_dismiss: DismissFn,
    priority: usize,
    s: &StudioPalette,
) -> AnyElement {
    let MenuSize { width, max_height } = dimensions.into();
    let id = id.into();
    let surface_id = pro_eid(&id, "surface");
    let s = *s;
    pro_presence(id, open, 0.16, 0.12, move |amount| {
        let above = matches!(
            placement,
            MenuPlacement::AboveStart | MenuPlacement::AboveEnd
        );
        let end = matches!(placement, MenuPlacement::BelowEnd | MenuPlacement::AboveEnd);
        let corner = match (above, end) {
            (false, false) => Anchor::TopLeft,
            (false, true) => Anchor::TopRight,
            (true, false) => Anchor::BottomLeft,
            (true, true) => Anchor::BottomRight,
        };
        // 6px clear of the trigger, travelling the last 4px as it appears.
        let travel = 4. * (1. - amount);
        let gap = if above { -(6. - travel) } else { 6. - travel };

        let dismiss = on_dismiss.clone();
        let surface = crate::ui_primitives::frosted_panel(&s)
            .id(surface_id)
            .role(Role::Menu)
            .w(px(width))
            .opacity(amount)
            .when(open, |d| {
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(move |_, window, cx| dismiss(window, cx))
            })
            .child(
                div()
                    .id("menu-rows")
                    .max_h(px((max_height - 2.).max(0.)))
                    .overflow_y_scroll()
                    .p(px(4.))
                    .flex()
                    .flex_col()
                    .children(rows),
            );

        div()
            .absolute()
            .size_0()
            .map(|d| if above { d.top_0() } else { d.top(relative(1.)) })
            .map(|d| if end { d.right_0() } else { d.left_0() })
            .when(open, |d| {
                d.child(
                    deferred(div().absolute().size_0().child(kantor_ui::overlay::shield()))
                        .with_priority(priority),
                )
            })
            .child(
                deferred(
                    anchored()
                        .anchor(corner)
                        .offset(point(px(0.), px(gap)))
                        .snap_to_window_with_margin(Edges::all(px(10.)))
                        .child(surface),
                )
                .with_priority(priority),
            )
            .into_any_element()
    })
}

/// Cursor-anchored context menu with an optional side-by-side submenu (`(top_offset_y, width, rows)`).
/// Both panels live inside a single `on_mouse_down_out` container so hovering or clicking inside
/// the submenu never prematurely dismisses the parent menu.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_popup_with_submenu_at_point(
    id: impl Into<ElementId>,
    open: bool,
    cursor_pos: Point<Pixels>,
    dimensions: impl Into<MenuSize>,
    rows: Vec<AnyElement>,
    submenu: Option<(f32, f32, Vec<AnyElement>)>,
    on_dismiss: DismissFn,
    s: &StudioPalette,
) -> AnyElement {
    let MenuSize { width, max_height } = dimensions.into();
    let id = id.into();
    let surface_id = pro_eid(&id, "surface");
    let sub_surface_id = pro_eid(&id, "submenu");
    let s = *s;
    pro_presence(id, open, 0.14, 0.10, move |amount| {
        let travel = 3. * (1. - amount);
        let dismiss = on_dismiss.clone();
        let primary = crate::ui_primitives::frosted_panel(&s)
            .id(surface_id)
            .role(Role::Menu)
            .w(px(width))
            .opacity(amount)
            .when(open, |d| {
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .child(
                div()
                    .id("menu-rows")
                    .max_h(px((max_height - 2.).max(0.)))
                    .overflow_y_scroll()
                    .p(px(4.))
                    .flex()
                    .flex_col()
                    .children(rows),
            );

        let container = div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(4.))
            .when(open, |d| {
                d.on_mouse_down_out(move |_, window, cx| dismiss(window, cx))
            })
            .child(primary)
            .when_some(submenu, |row, (sub_top, sub_w, sub_rows)| {
                let sub_panel = crate::ui_primitives::frosted_panel(&s)
                    .id(sub_surface_id)
                    .role(Role::Menu)
                    .mt(px(sub_top))
                    .w(px(sub_w))
                    .opacity(amount)
                    .when(open, |d| {
                        d.occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(
                        div()
                            .id("submenu-rows")
                            .max_h(px((max_height - 2.).max(0.)))
                            .overflow_y_scroll()
                            .p(px(4.))
                            .flex()
                            .flex_col()
                            .children(sub_rows),
                    );
                row.child(sub_panel)
            });

        div()
            .absolute()
            .size_0()
            .when(open, |d| {
                d.child(
                    deferred(div().absolute().size_0().child(kantor_ui::overlay::shield()))
                        .with_priority(110),
                )
            })
            .child(
                deferred(
                    anchored()
                        .position(point(cursor_pos.x + px(2.), cursor_pos.y + px(2. + travel)))
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(Edges::all(px(10.)))
                        .child(container),
                )
                .with_priority(110),
            )
            .into_any_element()
    })
}

/// One row of a menu.
pub fn menu_item(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::ghost(id, s)
        .role(Role::MenuItem)
        .aria(label.clone())
        .w_full()
        .flex_none()
        .h(px(CTRL_H))
        .px(px(8.))
        .gap(px(8.))
        .text_size(s.font_size(FS_CONTROL))
        .line_height(s.line_height(LH_CONTROL))
        .text_color(s.ink)
        .when_some(lead, |row, el| {
            row.child(
                div()
                    .w(px(ICON))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(el),
            )
        })
        .child(div().flex_1().min_w_0().truncate().child(label))
}

/// A menu row led by one of KUI's line icons.
pub fn menu_icon_item(
    id: impl Into<ElementId>,
    icon: ProIcon,
    label: impl Into<SharedString>,
    s: &StudioPalette,
) -> Tactile {
    menu_item(id, Some(pro_icon(icon, ICON, s.muted)), label, s)
}

/// Keyboard shortcut or other quiet note at the end of a menu row.
pub fn menu_hint(text: impl Into<SharedString>, s: &StudioPalette) -> Div {
    div()
        .flex_none()
        .text_size(s.font_size(FS_META))
        .text_color(s.faint)
        .child(text.into())
}

/// The check at the end of the chosen row.
pub fn menu_check(s: &StudioPalette) -> AnyElement {
    pro_icon(ProIcon::Check, ICON_SM, s.ink)
}

/// Quiet heading inside a menu.
pub fn menu_caption(text: impl Into<SharedString>, s: &StudioPalette) -> Div {
    div()
        .flex_none()
        .px(px(8.))
        .pt(px(8.))
        .pb(px(4.))
        .text_size(s.font_size(FS_META))
        .text_color(s.muted)
        .child(text.into())
}

pub fn menu_divider(s: &StudioPalette) -> Div {
    div().flex_none().my(px(4.)).mx(px(4.)).h(px(1.)).bg(s.line)
}

// ── Disclosure ──────────────────────────────────────────────────────────────

/// One quiet line that opens to show what happened behind it: the commands an agent ran,
/// what it was thinking, the lines a change touched. The label sits flush with the text
/// around it; the wash under the pointer extends 8px beyond.
pub fn disclosure_line(
    id: impl Into<ElementId>,
    lead: AnyElement,
    label: impl Into<SharedString>,
    open: bool,
    s: &StudioPalette,
) -> Tactile {
    let label = label.into();
    Tactile::ghost(id, s)
        .aria(label.clone())
        .expanded(open)
        .ml(px(-8.))
        .max_w_full()
        .h(px(CTRL_H))
        .px(px(8.))
        .gap(px(8.))
        .text_size(s.font_size(FS_UI))
        .ink(s.muted, s.text)
        .child(lead)
        .child(div().min_w_0().truncate().child(label))
        .child(pro_icon(
            if open {
                ProIcon::ChevronDown
            } else {
                ProIcon::ChevronRight
            },
            ICON_XS,
            s.faint,
        ))
}

/// The body under a [`disclosure_line`]: indented behind a hairline, folding open and shut.
pub fn disclosure_body(
    id: impl Into<ElementId>,
    open: bool,
    estimate: f32,
    body: AnyElement,
    s: &StudioPalette,
) -> AnyElement {
    let rule = s.line;
    pro_fold(id, open, estimate, 0., move || {
        div()
            .w_full()
            .pt(px(4.))
            .pb(px(4.))
            .child(
                div()
                    .ml(px(6.))
                    .pl(px(14.))
                    .border_l_1()
                    .border_color(rule)
                    .child(body),
            )
            .into_any_element()
    })
}

// ── Motion ──────────────────────────────────────────────────────────────────

/// A turning open ring for work in progress. Still when motion is reduced.
pub fn spinner(side: f32, color: Hsla, window: &Window, cx: &App) -> AnyElement {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let turn = if disabled_motion(cx) || !window.is_visible() {
        0.
    } else {
        window.request_animation_frame();
        EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32() * 1.15
    };
    glyph::spinner(turn, side, color).into_any_element()
}

struct IsolatedSpinner {
    side: f32,
    color: Hsla,
}

impl IsolatedSpinner {
    fn new(side: f32, color: Hsla, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                let active = cx
                    .update(|window, cx| window.is_visible() && !disabled_motion(cx))
                    .unwrap_or(false);
                let delay = if active {
                    Duration::from_millis(28)
                } else {
                    Duration::from_millis(400)
                };
                cx.background_executor().timer(delay).await;
                let Ok(()) = weak.update_in(cx, |_, window, cx| {
                    if window.is_visible() && !disabled_motion(cx) {
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        })
        .detach();
        Self { side, color }
    }
}

impl Render for IsolatedSpinner {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        let turn = if disabled_motion(cx) {
            0.
        } else {
            EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32() * 1.15
        };
        glyph::spinner(turn, self.side, self.color)
    }
}

struct IsolatedSpinnerElement {
    id: ElementId,
    side: f32,
    color: Hsla,
}

impl IntoElement for IsolatedSpinnerElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for IsolatedSpinnerElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(self.side).into();
        style.size.height = px(self.side).into();
        style.flex_shrink = 0.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let side = self.side;
        let color = self.color;
        let mut child = if let Some(gid) = global_id {
            // Use `with_element_state` directly WITHOUT `observe_keyed_state` so `IsolatedSpinner`'s
            // 28ms `cx.notify()` invalidates ONLY its own `side × side` cached view and NEVER triggers
            // `KarWorkbench::render`!
            let ent = window.with_element_state(
                gid,
                |state: Option<Entity<IsolatedSpinner>>, window| {
                    let s = state
                        .unwrap_or_else(|| cx.new(|cx| IsolatedSpinner::new(side, color, window, cx)));
                    (s.clone(), s)
                },
            );
            let needs_sync = {
                let cur = ent.read(cx);
                (cur.side - side).abs() > 0.01 || cur.color != color
            };
            if needs_sync {
                ent.update(cx, |sp, _| {
                    sp.side = side;
                    sp.color = color;
                });
            }
            ent.cached(StyleRefinement::default().size(px(side)).flex_none())
                .into_any_element()
        } else {
            glyph::spinner(0., side, color).into_any_element()
        };
        let avail = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(bounds.size.height),
        );
        child.prepaint_as_root(bounds.origin, avail, window, cx);
        Some(child)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = prepaint.as_mut() {
            child.paint(window, cx);
        }
    }
}

/// Zero-parent-redraw cached spinner (`Entity<IsolatedSpinner>`): ticks ONLY its own `side × side`
/// subtree so `KarWorkbench::render` never re-runs while websites load!
pub fn isolated_spinner(
    id: impl Into<ElementId>,
    side: f32,
    color: Hsla,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    IsolatedSpinnerElement {
        id: id.into(),
        side,
        color,
    }
    .into_any_element()
}

struct MorphGlyphAnim {
    on: bool,
    slide: Slide,
    clock: PhaseClock,
}

/// Smoothly stroke-interpolating KUI vector icon (`Play↔Pause`, `Copy↔Check`, `Plus↔Check`, `Down↔Up`, `Bell↔BellOff`).
#[allow(clippy::too_many_arguments)]
pub fn morph_glyph(
    id: impl Into<ElementId>,
    pair: [Glyph; 2],
    on: bool,
    side: f32,
    ink: Hsla,
    surface: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = id.into();
    let init = f32::from(on);
    let st = window.use_keyed_state(pro_eid(&id, "morph-glyph"), cx, |_, _| MorphGlyphAnim {
        on,
        slide: Slide::snappy(init),
        clock: PhaseClock::default(),
    });
    let (t, age) = st.update(cx, |a, cx| {
        if a.on != on {
            a.on = on;
            a.slide.set(f32::from(on), cx);
            a.clock.restart(cx);
        }
        (a.slide.get(window, cx).clamp(0., 1.), a.clock.time(0.65, window, cx))
    });
    morph_mark(pair, t, age, side, ink, ink, surface).into_any_element()
}

/// Breathing live indicator dot with subtle expanding halo ring when active.
pub fn pulse_beacon(color: Hsla, side: f32, active: bool, window: &Window, cx: &App) -> AnyElement {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let wave = if active && !disabled_motion(cx) && window.is_visible() {
        window.request_animation_frame();
        let secs = EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32();
        0.5 + 0.5 * (secs * 3.2).sin()
    } else {
        0.0
    };
    render_pulse_beacon_face(color, side, active, wave)
}

fn render_pulse_beacon_face(color: Hsla, side: f32, active: bool, wave: f32) -> AnyElement {
    let outer = side + 6.0;
    let halo_r = side + 5.0 * wave;
    div()
        .relative()
        .size(px(outer))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(active && wave > 0.01, |d| {
            d.child(
                div()
                    .absolute()
                    .size(px(halo_r))
                    .rounded_full()
                    .bg(color.opacity(0.26 * (1.0 - wave * 0.7))),
            )
        })
        .child(div().size(px(side)).rounded_full().bg(color))
        .into_any_element()
}

struct IsolatedPulseBeacon {
    color: Hsla,
    side: f32,
    active: bool,
}

impl IsolatedPulseBeacon {
    fn new(
        color: Hsla,
        side: f32,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                let tick = weak
                    .update_in(cx, |this, window, cx| {
                        let running = this.active && window.is_visible() && !disabled_motion(cx);
                        if running {
                            cx.notify();
                        }
                        running
                    })
                    .ok();
                let Some(running) = tick else {
                    break;
                };
                let delay = if running {
                    Duration::from_millis(33)
                } else {
                    Duration::from_millis(400)
                };
                cx.background_executor().timer(delay).await;
            }
        })
        .detach();
        Self { color, side, active }
    }
}

impl Render for IsolatedPulseBeacon {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        let wave = if self.active && !disabled_motion(cx) && window.is_visible() {
            let secs = EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32();
            0.5 + 0.5 * (secs * 3.2).sin()
        } else {
            0.0
        };
        render_pulse_beacon_face(self.color, self.side, self.active, wave)
    }
}

struct IsolatedPulseBeaconElement {
    id: ElementId,
    color: Hsla,
    side: f32,
    active: bool,
}

impl IntoElement for IsolatedPulseBeaconElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for IsolatedPulseBeaconElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let outer = self.side + 6.0;
        let mut style = Style::default();
        style.size.width = px(outer).into();
        style.size.height = px(outer).into();
        style.flex_shrink = 0.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let color = self.color;
        let side = self.side;
        let active = self.active;
        let outer = side + 6.0;
        let mut child = if let Some(gid) = global_id {
            let ent = window.with_element_state(
                gid,
                |state: Option<Entity<IsolatedPulseBeacon>>, window| {
                    let s = state.unwrap_or_else(|| {
                        cx.new(|cx| IsolatedPulseBeacon::new(color, side, active, window, cx))
                    });
                    (s.clone(), s)
                },
            );
            let needs_sync = {
                let cur = ent.read(cx);
                cur.color != color || (cur.side - side).abs() > 0.01 || cur.active != active
            };
            if needs_sync {
                ent.update(cx, |b, cx| {
                    b.color = color;
                    b.side = side;
                    b.active = active;
                    cx.notify();
                });
            }
            ent.cached(StyleRefinement::default().size(px(outer)).flex_none())
                .into_any_element()
        } else {
            render_pulse_beacon_face(color, side, active, 0.0)
        };
        let avail = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(bounds.size.height),
        );
        child.prepaint_as_root(bounds.origin, avail, window, cx);
        Some(child)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = prepaint.as_mut() {
            child.paint(window, cx);
        }
    }
}

/// Zero-parent-redraw cached breathing beacon (`Entity<IsolatedPulseBeacon>`): ticks ONLY its own
/// `(side + 6)²` view so `KarWorkbench::render` never re-runs while live/paired.
pub fn isolated_pulse_beacon(
    id: impl Into<ElementId>,
    color: Hsla,
    side: f32,
    active: bool,
) -> AnyElement {
    IsolatedPulseBeaconElement {
        id: id.into(),
        color,
        side,
        active,
    }
    .into_any_element()
}

struct IsolatedCountdownRing {
    started: Instant,
    total_secs: f32,
    side: f32,
    stroke: f32,
    color: Hsla,
    track: Hsla,
}

impl IsolatedCountdownRing {
    #[allow(clippy::too_many_arguments)]
    fn new(
        started: Instant,
        total_secs: f32,
        side: f32,
        stroke: f32,
        color: Hsla,
        track: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let Ok(keep) = weak.update_in(cx, |this, window, cx| {
                    let active = this.started.elapsed().as_secs_f32() < this.total_secs;
                    if active && window.is_visible() {
                        cx.notify();
                    }
                    active
                }) else {
                    break;
                };
                if !keep {
                    break;
                }
            }
        })
        .detach();
        Self {
            started,
            total_secs,
            side,
            stroke,
            color,
            track,
        }
    }
}

impl Render for IsolatedCountdownRing {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pct = (1.0 - self.started.elapsed().as_secs_f32() / self.total_secs.max(0.01))
            .clamp(0.0, 1.0);
        let stroke = self.stroke;
        let color = self.color;
        let track = self.track;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let center = bounds.center();
                let r = (f32::from(bounds.size.width)
                    .min(f32::from(bounds.size.height))
                    - stroke)
                    * 0.5;
                if r <= 1. {
                    return;
                }
                let steps = 28usize;
                let mut bg = PathBuilder::stroke(px(stroke));
                for i in 0..=steps {
                    let a = (i as f32 / steps as f32) * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let pt = center + point(px(r * a.cos()), px(r * a.sin()));
                    if i == 0 {
                        bg.move_to(pt);
                    } else {
                        bg.line_to(pt);
                    }
                }
                if let Ok(path) = bg.build() {
                    window.paint_path(path, track);
                }
                if pct > 0.005 {
                    let arc_steps = ((steps as f32 * pct).ceil() as usize).max(2);
                    let mut fg = PathBuilder::stroke(px(stroke));
                    for i in 0..=arc_steps {
                        let frac = (i as f32 / arc_steps as f32) * pct;
                        let a = frac * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                        let pt = center + point(px(r * a.cos()), px(r * a.sin()));
                        if i == 0 {
                            fg.move_to(pt);
                        } else {
                            fg.line_to(pt);
                        }
                    }
                    if let Ok(path) = fg.build() {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .size(px(self.side))
        .flex_none()
    }
}

struct IsolatedCountdownRingElement {
    id: ElementId,
    started: Instant,
    total_secs: f32,
    side: f32,
    stroke: f32,
    color: Hsla,
    track: Hsla,
}

impl IntoElement for IsolatedCountdownRingElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for IsolatedCountdownRingElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(self.side).into();
        style.size.height = px(self.side).into();
        style.flex_shrink = 0.0;
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (started, total_secs, side, stroke, color, track) = (
            self.started,
            self.total_secs,
            self.side,
            self.stroke,
            self.color,
            self.track,
        );
        let mut child = if let Some(gid) = global_id {
            let ent = window.with_element_state(
                gid,
                |state: Option<Entity<IsolatedCountdownRing>>, window| {
                    let s = match state {
                        Some(existing) if existing.read(cx).started == started => existing,
                        _ => cx.new(|cx| {
                            IsolatedCountdownRing::new(
                                started, total_secs, side, stroke, color, track, window, cx,
                            )
                        }),
                    };
                    (s.clone(), s)
                },
            );
            ent.cached(StyleRefinement::default().size(px(side)).flex_none())
                .into_any_element()
        } else {
            div().size(px(side)).flex_none().into_any_element()
        };
        let avail = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(bounds.size.height),
        );
        child.prepaint_as_root(bounds.origin, avail, window, cx);
        Some(child)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = prepaint.as_mut() {
            child.paint(window, cx);
        }
    }
}

/// Zero-parent-redraw linear countdown ring (exact remaining ratio, no 0.36s spring lag).
#[allow(clippy::too_many_arguments)]
pub fn isolated_countdown_ring(
    id: impl Into<ElementId>,
    started: Instant,
    total_secs: f32,
    side: f32,
    stroke: f32,
    color: Hsla,
    track: Hsla,
) -> AnyElement {
    IsolatedCountdownRingElement {
        id: id.into(),
        started,
        total_secs,
        side,
        stroke,
        color,
        track,
    }
    .into_any_element()
}

struct IsolatedAgentAvatar {
    seed: SharedString,
    color: Hsla,
    side: f32,
    working: bool,
}

impl IsolatedAgentAvatar {
    fn new(
        seed: SharedString,
        color: Hsla,
        side: f32,
        working: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                let tick = weak
                    .update_in(cx, |this, window, cx| {
                        let running = this.working && window.is_visible() && !disabled_motion(cx);
                        if running {
                            cx.notify();
                        }
                        running
                    })
                    .ok();
                let Some(running) = tick else {
                    break;
                };
                let delay = if running {
                    Duration::from_millis(33)
                } else {
                    Duration::from_millis(400)
                };
                cx.background_executor().timer(delay).await;
            }
        })
        .detach();
        Self {
            seed,
            color,
            side,
            working,
        }
    }
}

impl Render for IsolatedAgentAvatar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        let elapsed_ms = if self.working && window.is_visible() && !disabled_motion(cx) {
            EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32() * 1000.0
        } else {
            0.0
        };
        kui::components::pro_chrome::pro_agent_avatar(
            &self.seed,
            self.color,
            self.side,
            self.working && window.is_visible() && !disabled_motion(cx),
            elapsed_ms,
            cx,
        )
    }
}

struct IsolatedAgentAvatarElement {
    id: ElementId,
    seed: SharedString,
    color: Hsla,
    side: f32,
    working: bool,
}

impl IntoElement for IsolatedAgentAvatarElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for IsolatedAgentAvatarElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(self.side).into();
        style.size.height = px(self.side).into();
        style.flex_shrink = 0.0;
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (seed, color, side, working) = (self.seed.clone(), self.color, self.side, self.working);
        let mut child = if let Some(gid) = global_id {
            let ent = window.with_element_state(
                gid,
                |state: Option<Entity<IsolatedAgentAvatar>>, window| {
                    let s = state.unwrap_or_else(|| {
                        cx.new(|cx| {
                            IsolatedAgentAvatar::new(seed.clone(), color, side, working, window, cx)
                        })
                    });
                    (s.clone(), s)
                },
            );
            let needs_sync = {
                let cur = ent.read(cx);
                cur.seed != seed
                    || cur.color != color
                    || (cur.side - side).abs() > 0.01
                    || cur.working != working
            };
            if needs_sync {
                ent.update(cx, |a, cx| {
                    a.seed = seed;
                    a.color = color;
                    a.side = side;
                    a.working = working;
                    cx.notify();
                });
            }
            ent.cached(StyleRefinement::default().size(px(side)).flex_none())
                .into_any_element()
        } else {
            kui::components::pro_chrome::pro_agent_avatar(&seed, color, side, false, 0., cx)
        };
        let avail = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(bounds.size.height),
        );
        child.prepaint_as_root(bounds.origin, avail, window, cx);
        Some(child)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = prepaint.as_mut() {
            child.paint(window, cx);
        }
    }
}

/// Zero-parent-redraw cached agent avatar (`Entity<IsolatedAgentAvatar>`).
pub fn isolated_agent_avatar(
    id: impl Into<ElementId>,
    seed: impl Into<SharedString>,
    color: Hsla,
    side: f32,
    working: bool,
) -> AnyElement {
    IsolatedAgentAvatarElement {
        id: id.into(),
        seed: seed.into(),
        color,
        side,
        working,
    }
    .into_any_element()
}

struct IsolatedSecondTicker {
    format_label: Rc<dyn Fn() -> SharedString>,
    color: Hsla,
    font_size: f32,
    mono: bool,
    active: bool,
}

impl IsolatedSecondTicker {
    fn new(
        format_label: Rc<dyn Fn() -> SharedString>,
        color: Hsla,
        font_size: f32,
        mono: bool,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;
                let Ok(()) = weak.update_in(cx, |this, window, cx| {
                    if this.active && window.is_visible() {
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        })
        .detach();
        Self {
            format_label,
            color,
            font_size,
            mono,
            active,
        }
    }
}

impl Render for IsolatedSecondTicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut el = div()
            .whitespace_nowrap()
            .text_size(px(self.font_size))
            .text_color(self.color)
            .font_features(crate::ui_primitives::tnum_features());
        if self.mono {
            el = el.font_family(crate::ui_primitives::mono_font(cx));
        }
        el.child((self.format_label)())
    }
}

struct IsolatedSecondTickerElement {
    id: ElementId,
    format_label: Rc<dyn Fn() -> SharedString>,
    color: Hsla,
    font_size: f32,
    mono: bool,
    active: bool,
}

impl IntoElement for IsolatedSecondTickerElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for IsolatedSecondTickerElement {
    type RequestLayoutState = Option<AnyElement>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let format_label = self.format_label.clone();
        let color = self.color;
        let font_size = self.font_size;
        let mono = self.mono;
        let active = self.active;
        let mut child = if let Some(gid) = global_id {
            // `with_element_state` directly (no `observe_keyed_state`) so 1 Hz `cx.notify()`
            // invalidates ONLY this tiny ticker entity and never triggers `KarWorkbench::render`.
            let ent = window.with_element_state(
                gid,
                |state: Option<Entity<IsolatedSecondTicker>>, window| {
                    let s = state.unwrap_or_else(|| {
                        cx.new(|cx| {
                            IsolatedSecondTicker::new(
                                format_label.clone(),
                                color,
                                font_size,
                                mono,
                                active,
                                window,
                                cx,
                            )
                        })
                    });
                    (s.clone(), s)
                },
            );
            ent.update(cx, |t, _| {
                t.format_label = format_label;
                t.color = color;
                t.font_size = font_size;
                t.mono = mono;
                t.active = active;
            });
            ent.into_any_element()
        } else {
            div().child((format_label)()).into_any_element()
        };
        let layout_id = child.request_layout(window, cx);
        (layout_id, Some(child))
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(child) = child.as_mut() {
            child.prepaint(window, cx);
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = child.as_mut() {
            child.paint(window, cx);
        }
    }
}

/// Zero-parent-redraw 1 Hz countdown/elapsed text view (`Entity<IsolatedSecondTicker>`).
#[allow(clippy::too_many_arguments)]
pub fn isolated_second_text(
    id: impl Into<ElementId>,
    format_label: Rc<dyn Fn() -> SharedString>,
    color: Hsla,
    font_size: f32,
    mono: bool,
    active: bool,
) -> AnyElement {
    IsolatedSecondTickerElement {
        id: id.into(),
        format_label,
        color,
        font_size,
        mono,
        active,
    }
    .into_any_element()
}

// ── Toast ───────────────────────────────────────────────────────────────────

/// A brief confirmation that needs no reply.
#[derive(Clone, Debug)]
pub struct ToastState {
    pub text: SharedString,
    /// Something did not go as asked, as opposed to a plain confirmation.
    pub warning: bool,
    pub shown_at: Instant,
}

const TOAST_LIFE: Duration = Duration::from_millis(2800);
const TOAST_LIFE_WARNING: Duration = Duration::from_millis(5200);

impl ToastState {
    pub fn new(text: impl Into<SharedString>, warning: bool) -> Self {
        Self {
            text: text.into(),
            warning,
            shown_at: Instant::now(),
        }
    }

    pub(crate) fn life(&self) -> Duration {
        if self.warning {
            TOAST_LIFE_WARNING
        } else {
            TOAST_LIFE
        }
    }

    pub fn expired(&self) -> bool {
        self.shown_at.elapsed() >= self.life()
    }
}

/// Top-level toast capsule (`deferred` priority 5 so it stays visible even above open modals).
pub fn render_toast(
    toast: Option<&ToastState>,
    s: &StudioPalette,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let Some(toast) = toast.filter(|t| !t.expired()) else {
        return div().into_any_element();
    };
    let age = toast.shown_at.elapsed().as_secs_f32();
    let life = toast.life().as_secs_f32();
    let presence = if disabled_motion(cx) {
        1.
    } else if age < 0.2 {
        window.request_animation_frame();
        pro_ease(age / 0.2)
    } else if age > life - 0.26 {
        window.request_animation_frame();
        1. - pro_ease((age - (life - 0.26)) / 0.26)
    } else {
        1.
    };

    let (icon, tint) = if toast.warning {
        (ProIcon::AlertTriangle, s.pro.amber)
    } else {
        (ProIcon::Check, s.pro.green)
    };
    let capsule = div()
        .relative()
        .top(px(-6. * (1. - presence)))
        .opacity(presence)
        .max_w(px(440.))
        .min_h(px(ROW_H))
        .pl(px(11.))
        .pr(px(15.))
        .py(px(6.))
        .rounded(px(R_PILL))
        .bg(if s.dark { rgb(0x27272a) } else { rgb(0x18181b) })
        .border_1()
        .border_color(hsla(0., 0., 1., if s.dark { 0.14 } else { 0.10 }))
        .shadow(s.popover_shadow())
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(s.font_size(FS_UI))
        .line_height(s.line_height(18.))
        .text_color(rgb(0xfafafa))
        .child(pro_icon(icon, ICON_SM, tint))
        .child(div().min_w_0().child(toast.text.clone()));

    deferred(
        div()
            .absolute()
            .top(px(14.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .px(px(16.))
            .child(capsule),
    )
    .with_priority(140)
    .into_any_element()
}
