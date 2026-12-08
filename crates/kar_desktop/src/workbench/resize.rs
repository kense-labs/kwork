//! Pointer and keyboard interaction for the two horizontal workspace dividers.
use super::*;
use crate::ui_primitives::{DIVIDER_HIT_WIDTH, FOLDED_GRIP_HIT_WIDTH, HEADER_H};

pub(super) const SIDEBAR_MIN: f32 = 192.;
const SIDEBAR_MAX: f32 = 480.;
/// Dragging the sidebar divider below this width snaps into the compact Icon Rail.
pub(super) const SIDEBAR_RAIL_SNAP_MAX: f32 = 140.;
/// Dragging right from the compact Icon Rail past this width expands back to full sidebar.
pub(super) const SIDEBAR_EXPAND_FROM_RAIL_MIN: f32 = 124.;

/// Pure decision function mapping a sidebar divider drag endpoint to the resulting `SidebarMode`.
/// Desktop sidebars never collapse completely to `Hidden` (`0pt`); dragging left always settles
/// in the Grok-style compact icon `Rail`.
pub(super) fn classify_sidebar_drag_target(
    started_in_rail: bool,
    raw_width: f32,
) -> SidebarMode {
    if started_in_rail {
        if raw_width >= SIDEBAR_EXPAND_FROM_RAIL_MIN {
            SidebarMode::Expanded
        } else {
            SidebarMode::Rail
        }
    } else if raw_width < SIDEBAR_RAIL_SNAP_MAX {
        SidebarMode::Rail
    } else {
        SidebarMode::Expanded
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Divider {
    Sidebar,
    Document,
}

/// A single rounded stroke. The shallow bend points into the window and opens up on hover.
fn folded_grip(divider: Divider, strength: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let inward = if divider == Divider::Sidebar { 1. } else { -1. };
            let bend = px(inward * (1. + 5. * strength));
            let half_height = px(8.5 - 1.5 * strength);
            let end_x = center.x - bend * 0.5;
            let top = point(end_x, center.y - half_height);
            let tip = point(end_x + bend, center.y);
            let bottom = point(end_x, center.y + half_height);
            let radius = px(1.25);
            let mut stroke = PathBuilder::stroke(radius * 2.);
            stroke.move_to(top);
            stroke.line_to(tip);
            stroke.line_to(bottom);
            if let Ok(path) = stroke.build() {
                window.paint_path(path, color);
                for end in [top, bottom] {
                    let cap = Bounds::centered_at(end, size(radius * 2., radius * 2.));
                    window.paint_quad(fill(cap, color).corner_radii(radius));
                }
            }
        },
    )
    .w(px(14.))
    .h(px(24.))
}

#[derive(Clone, Copy)]
pub(super) struct Span {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub extent: f32,
}

#[derive(Clone, Copy)]
pub(super) struct PaneDrag {
    divider: Divider,
    start_x: f32,
    raw: f32,
    moved: bool,
    span: Span,
    original_sidebar: f32,
    original_sidebar_mode: SidebarMode,
    original_ratio: f32,
    original_mode: WorkspaceLayoutMode,
    document_width: Option<f32>,
}

pub(super) fn sidebar_max(width: f32, split: bool) -> f32 {
    (width - if split { 640. } else { CHAT_MIN_W }).clamp(SIDEBAR_MIN, SIDEBAR_MAX)
}

pub(super) fn initial_sizes(config: &WorkbenchConfig) -> (f32, f32) {
    let read = |key| {
        crate::client_store::desktop_preference(&config.chat_dir, key)
            .and_then(|raw| raw.trim().parse::<f32>().ok())
            .filter(|n| n.is_finite())
    };
    (
        read("sidebar-width")
            .unwrap_or(SIDEBAR_W)
            .clamp(SIDEBAR_MIN, SIDEBAR_MAX),
        read("split-ratio")
            .unwrap_or(SPLIT_DEFAULT)
            .clamp(SPLIT_MIN, SPLIT_MAX),
    )
}

pub(super) fn chat_span(usable: f32, ratio: f32) -> Span {
    // Keep some travel for both dividers on smaller desktop layouts.
    let min = CHAT_MIN_W.min(usable * 0.44).max(usable * SPLIT_MIN);
    let max = (usable - DOC_MIN_W.min(usable * 0.44)).min(usable * SPLIT_MAX);
    Span {
        value: (usable * ratio).clamp(min, max),
        min,
        max,
        extent: usable,
    }
}

impl KarWorkbench {
    fn store_pane_sizes(&self) {
        for (name, value) in [
            ("sidebar-width", self.sidebar_width.round().to_string()),
            ("split-ratio", self.split_ratio.to_string()),
        ] {
            let _ =
                crate::client_store::write_desktop_preference(&self.config.chat_dir, name, &value);
        }
    }

    fn toggle_divider(&mut self, divider: Divider, cx: &mut Context<Self>) {
        match divider {
            Divider::Sidebar => self.toggle_sidebar(cx),
            Divider::Document => self.toggle_document_pane(cx),
        }
    }

    fn size_divider(
        &mut self,
        divider: Divider,
        span: Span,
        value: f32,
        document_width: Option<f32>,
        settle: bool,
        cx: &mut Context<Self>,
    ) {
        let animate = |motion: &mut Slide, target| {
            if settle {
                motion.duration(target, SHELL_SETTLE, cx);
            } else {
                motion.reset(target);
            }
        };
        match divider {
            Divider::Sidebar => {
                // Live magnetic snap preview when dragging below the snap threshold into Mini Rail / Hidden.
                let rail_snap_threshold = if self
                    .pane_drag
                    .is_some_and(|d| d.original_sidebar_mode == SidebarMode::Rail)
                {
                    SIDEBAR_EXPAND_FROM_RAIL_MIN
                } else {
                    SIDEBAR_RAIL_SNAP_MAX
                };
                if !settle && value < rail_snap_threshold {
                    let preview_w = SIDEBAR_RAIL_W;
                    self.sidebar_mode = SidebarMode::Rail;
                    self.sidebar_open = true;
                    self.sidebar_anim.reset(preview_w);
                    if let Some(document) = document_width {
                        let usable = (span.extent - preview_w - SHEET_GUTTER).max(1.);
                        let chat = chat_span(usable, (usable - document) / usable);
                        self.split_ratio = chat.value / usable;
                        self.layout_mode = WorkspaceLayoutMode::Split;
                        animate(&mut self.split_anim, self.split_ratio);
                        animate(&mut self.dock_reveal, 1.);
                    }
                } else {
                    let clamped = value.clamp(span.min, span.max);
                    self.sidebar_mode = SidebarMode::Expanded;
                    self.sidebar_open = true;
                    self.sidebar_last_visible_mode = SidebarMode::Expanded;
                    self.sidebar_width = clamped;
                    animate(&mut self.sidebar_anim, clamped);
                    if let Some(document) = document_width {
                        let usable = (span.extent - clamped - SHEET_GUTTER).max(1.);
                        let chat = chat_span(usable, (usable - document) / usable);
                        self.split_ratio = chat.value / usable;
                        self.layout_mode = WorkspaceLayoutMode::Split;
                        animate(&mut self.split_anim, self.split_ratio);
                        animate(&mut self.dock_reveal, 1.);
                    }
                }
            }
            Divider::Document => {
                let value = value.clamp(span.min, span.max);
                self.split_ratio = value / span.extent;
                self.layout_mode = WorkspaceLayoutMode::Split;
                animate(&mut self.split_anim, self.split_ratio);
                animate(&mut self.dock_reveal, 1.);
            }
        }
        cx.notify();
    }

    fn move_divider(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(mut drag) = self.pane_drag else {
            return;
        };
        drag.raw = drag.span.value + f32::from(x) - drag.start_x;
        drag.moved |= (drag.raw - drag.span.value).abs() > 2.;
        self.pane_drag = Some(drag);
        if !drag.moved {
            return;
        }
        self.size_divider(
            drag.divider,
            drag.span,
            drag.raw,
            drag.document_width,
            false,
            cx,
        );
    }

    pub(super) fn capture_divider_drag(&self, cx: &mut Context<Self>) -> AnyElement {
        let moved = cx.listener(|wb, e: &MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                wb.move_divider(e.position.x, cx);
            } else {
                wb.finish_divider(true, cx);
            }
        });
        let up = cx.listener(|wb, e: &MouseUpEvent, _, cx| {
            wb.move_divider(e.position.x, cx);
            wb.finish_divider(false, cx);
        });
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase.capture() {
                        moved(e, w, cx);
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase.capture() && e.button == MouseButton::Left {
                        up(e, w, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.))
        .into_any_element()
    }

    pub(super) fn finish_divider(&mut self, cancel: bool, cx: &mut Context<Self>) {
        let Some(drag) = self.pane_drag.take() else {
            return;
        };
        if !drag.moved {
            if !cancel
                && drag.divider == Divider::Sidebar
                && drag.original_sidebar_mode == SidebarMode::Hidden
            {
                self.toggle_divider(Divider::Sidebar, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if cancel {
            self.sidebar_width = drag.original_sidebar;
            self.split_ratio = drag.original_ratio;
            self.layout_mode = drag.original_mode;
            self.set_sidebar_mode(drag.original_sidebar_mode, cx);
            let open = self.layout_mode != WorkspaceLayoutMode::ChatFocus;
            self.split_anim.duration(
                if open {
                    self.split_target(self.layout_mode)
                } else {
                    self.split_ratio
                },
                SHELL_SETTLE,
                cx,
            );
            self.dock_reveal
                .duration(if open { 1. } else { 0. }, SHELL_SETTLE, cx);
            cx.notify();
            return;
        }
        match drag.divider {
            Divider::Sidebar => {
                let target_mode = classify_sidebar_drag_target(
                    drag.original_sidebar_mode == SidebarMode::Rail,
                    drag.raw,
                );
                match target_mode {
                    SidebarMode::Rail | SidebarMode::Hidden => {
                        self.sidebar_width = drag.original_sidebar;
                        self.prefs.sidebar_mode = Some(target_mode);
                        self.prefs.sidebar_open = Some(target_mode.is_visible());
                        self.save_prefs();
                        self.set_sidebar_mode(target_mode, cx);
                    }
                    SidebarMode::Expanded => {
                        let clamped = drag.raw.clamp(drag.span.min, drag.span.max);
                        self.sidebar_width = clamped;
                        self.sidebar_mode = SidebarMode::Expanded;
                        self.sidebar_open = true;
                        self.sidebar_last_visible_mode = SidebarMode::Expanded;
                        self.sidebar_anim.duration(clamped, SHELL_SETTLE, cx);
                        self.prefs.sidebar_mode = Some(SidebarMode::Expanded);
                        self.prefs.sidebar_open = Some(true);
                        self.save_prefs();
                        self.store_pane_sizes();
                    }
                }
            }
            Divider::Document => {
                let collapse = drag.raw
                    > drag.span.max + ((drag.span.extent - drag.span.max) * 0.5).max(40.);
                if collapse {
                    self.split_ratio = drag.original_ratio;
                    self.layout_mode = drag.original_mode;
                    let open = self.layout_mode != WorkspaceLayoutMode::ChatFocus;
                    self.split_anim.duration(
                        if open {
                            self.split_target(self.layout_mode)
                        } else {
                            self.split_ratio
                        },
                        SHELL_SETTLE,
                        cx,
                    );
                    self.dock_reveal
                        .duration(if open { 1. } else { 0. }, SHELL_SETTLE, cx);
                    self.toggle_divider(Divider::Document, cx);
                } else {
                    self.store_pane_sizes();
                }
            }
        }
        cx.notify();
    }

    pub(super) fn workspace_divider(
        &self,
        divider: Divider,
        boundary: f32,
        span: Span,
        collapsed: bool,
        document_width: Option<f32>,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let (id, resize_label, expand_label, focus) = match divider {
            Divider::Sidebar => (
                "sidebar-width-drag",
                loc.pick("调整侧栏宽度", "Resize sidebar"),
                loc.pick("展开侧栏", "Expand sidebar"),
                self.sidebar_divider_focus.clone(),
            ),
            Divider::Document => (
                "kar-split-divider",
                loc.pick("调整文档面板宽度", "Resize document pane"),
                loc.pick("展开右侧面板", "Expand right panel"),
                self.doc_divider_focus.clone(),
            ),
        };
        let keyboard_focus = focus.is_focused(window) && window.last_input_was_keyboard();
        let active = keyboard_focus || self.pane_drag.is_some_and(|d| d.divider == divider);
        let width = f32::from(window.viewport_size().width);
        let collapsed_sidebar_edge =
            collapsed && divider == Divider::Sidebar && width >= COMPACT_WORKSPACE_WIDTH;
        let hint = if collapsed_sidebar_edge {
            loc.pick("拖动或点击左边缘展开侧边栏", "Drag or click left edge to expand sidebar")
        } else if collapsed {
            expand_label
        } else {
            loc.pick("拖动或用左右键调整，Shift 加速，Enter 折叠，双击复位",
                "Drag or use arrow keys to resize. Shift moves faster. Enter collapses the pane. Double-click to reset.")
        };
        let hit = if collapsed_sidebar_edge {
            14.
        } else if collapsed {
            FOLDED_GRIP_HIT_WIDTH
        } else {
            DIVIDER_HIT_WIDTH
        };
        let left = if collapsed_sidebar_edge {
            0.
        } else {
            (boundary - hit / 2.).clamp(0., (width - hit).max(0.))
        };
        let highlight = if s.dark { white() } else { s.ink };
        let motion = window.use_keyed_state((id, 0usize), cx, |_, _| Slide::new(0.));
        let strength = if active {
            1.
        } else {
            motion.update(cx, |slide, cx| slide.get(window, cx))
        };
        // Give the grip a little elastic travel while the panes keep their readable minimums.
        let recoil = window.use_keyed_state((id, 1usize), cx, |_, _| Slide::new(0.));
        let resistance = recoil.update(cx, |slide, cx| {
            if let Some(drag) = self.pane_drag.filter(|drag| drag.divider == divider) {
                let lo = if divider == Divider::Sidebar
                    && drag.original_sidebar_mode == SidebarMode::Rail
                {
                    SIDEBAR_RAIL_W
                } else {
                    drag.span.min
                };
                let x = drag.raw - drag.raw.clamp(lo, drag.span.max);
                slide.reset(x.signum() * (3. * (1. - (-x.abs() / 20.).exp())));
            } else {
                slide.duration(0., 0.20, cx);
            }
            slide.get(window, cx)
        });
        let key_focus = focus.clone();
        let mut control = div()
            .id(id)
            .map(|control| {
                if collapsed {
                    control
                        .role(Role::Button)
                        .aria_label(expand_label)
                        .aria_expanded(false)
                } else {
                    let pane = if divider == Divider::Sidebar {
                        span.value
                    } else {
                        span.extent - span.value
                    };
                    control
                        .role(Role::Splitter)
                        .aria_label(resize_label)
                        .aria_min_numeric_value(0.)
                        .aria_max_numeric_value(100.)
                        .aria_numeric_value(f64::from(pane / span.extent * 100.))
                }
            })
            .track_focus(&focus)
            .tab_stop(true)
            .absolute()
            .left(px(left))
            .w(px(hit))
            .map(|d| {
                if collapsed && !collapsed_sidebar_edge {
                    d.cursor_pointer()
                } else {
                    d.cursor_col_resize()
                }
            })
            .flex()
            .items_center()
            .justify_center()
            .when(
                collapsed || !self.has_visible_native_browser_webview(),
                |d| {
                    d.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(hint).build(window, cx)
                    })
                },
            )
            .on_hover(cx.listener(move |_, hover: &bool, _, cx| {
                motion.update(cx, |m, cx| {
                    let target = if *hover { 1. } else { 0. };
                    if kui::primitives::family::disabled_motion(cx) {
                        m.reset(target);
                    } else {
                        m.duration(target, 0.16, cx);
                    }
                });
                cx.notify();
            }))
            .when(collapsed && !collapsed_sidebar_edge, |d| {
                d.on_mouse_down(MouseButton::Left, |_, _, cx| {
                    gpui_kit::component::GlobalState::suppress_text_selection(cx);
                })
                .on_click(cx.listener(move |wb, _, win, cx| {
                    wb.toggle_divider(divider, cx);
                    if f32::from(win.viewport_size().width) < COMPACT_WORKSPACE_WIDTH {
                        wb.focus_handle.focus(win, cx);
                    } else {
                        focus.focus(win, cx);
                    }
                    cx.stop_propagation();
                }))
            })
            .when(!collapsed || collapsed_sidebar_edge, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |wb, ev: &MouseDownEvent, win, cx| {
                        gpui_kit::component::GlobalState::suppress_text_selection(cx);
                        wb.blur_active_browser_webview();
                        key_focus.focus(win, cx);
                        win.prevent_default();
                        cx.stop_propagation();
                        if ev.click_count >= 2 && !collapsed {
                            if divider == Divider::Sidebar && wb.sidebar_mode == SidebarMode::Rail {
                                wb.prefs.sidebar_mode = Some(SidebarMode::Expanded);
                                wb.prefs.sidebar_open = Some(true);
                                wb.save_prefs();
                                wb.set_sidebar_mode(SidebarMode::Expanded, cx);
                            } else {
                                let default = if divider == Divider::Sidebar {
                                    SIDEBAR_W
                                } else {
                                    span.extent * SPLIT_DEFAULT
                                };
                                wb.size_divider(divider, span, default, document_width, true, cx);
                                wb.store_pane_sizes();
                            }
                        } else {
                            wb.pane_drag = Some(PaneDrag {
                                divider,
                                start_x: f32::from(ev.position.x),
                                raw: span.value,
                                moved: false,
                                span,
                                original_sidebar: wb.sidebar_width,
                                original_sidebar_mode: wb.sidebar_mode,
                                original_ratio: wb.split_ratio,
                                original_mode: wb.layout_mode,
                                document_width,
                            });
                            cx.notify();
                        }
                    }),
                )
            })
            .on_key_down(cx.listener(move |wb, ev: &KeyDownEvent, win, cx| {
                let step = if ev.keystroke.modifiers.shift {
                    64.
                } else {
                    16.
                };
                let value = match ev.keystroke.key.as_str() {
                    "tab" => {
                        if ev.keystroke.modifiers.shift {
                            win.focus_prev(cx);
                        } else {
                            win.focus_next(cx);
                        }
                        None
                    }
                    "escape" if wb.pane_drag.is_some() => {
                        wb.finish_divider(true, cx);
                        None
                    }
                    "space" if !collapsed => return,
                    "enter" | "space" => {
                        wb.toggle_divider(divider, cx);
                        if collapsed && f32::from(win.viewport_size().width) < COMPACT_WORKSPACE_WIDTH {
                            wb.focus_handle.focus(win, cx);
                        }
                        None
                    }
                    "left" | "right" | "home" | "end" if !collapsed => {
                        if wb.pane_drag.is_some() {
                            wb.finish_divider(true, cx);
                        }
                        if divider == Divider::Sidebar && wb.sidebar_mode == SidebarMode::Rail {
                            match ev.keystroke.key.as_str() {
                                "right" => Some(span.min),
                                "end" => Some(span.max),
                                _ => None, // Left / Home while already collapsed to Rail stays in Rail
                            }
                        } else {
                            let current = match divider {
                                Divider::Sidebar => wb.sidebar_width.clamp(span.min, span.max),
                                Divider::Document => (span.extent * wb.split_target(wb.layout_mode))
                                    .clamp(span.min, span.max),
                            };
                            Some(match ev.keystroke.key.as_str() {
                                "left" => current - step,
                                "right" => current + step,
                                "home" => span.min,
                                _ => span.max,
                            })
                        }
                    }
                    _ => return,
                };
                if let Some(width) = value {
                    wb.size_divider(divider, span, width, document_width, true, cx);
                    wb.store_pane_sizes();
                }
                win.prevent_default();
                cx.stop_propagation();
            }));
        if collapsed_sidebar_edge {
            let grip_ink = s
                .surface
                .blend(s.muted.opacity(0.86))
                .blend(highlight.opacity(strength));
            control = control
                .top(px(HEADER_H))
                .bottom_0()
                .justify_start()
                .child(folded_grip(divider, strength, grip_ink));
        } else if collapsed {
            let grip_ink = s
                .surface
                .blend(s.muted.opacity(0.86))
                .blend(highlight.opacity(strength));
            control = control
                .when(width < COMPACT_WORKSPACE_WIDTH, |control| match divider {
                    Divider::Sidebar => control.justify_start(),
                    Divider::Document => control.justify_end(),
                })
                .top(px((f32::from(window.viewport_size().height) - 48.) * 0.5))
                .h(px(48.))
                .child(folded_grip(divider, strength, grip_ink));
        } else {
            control = control.top_0().bottom_0().child(
                div()
                    .relative()
                    .left(px(resistance))
                    .w(px(3.))
                    .h(px(19. + strength * 13.))
                    .rounded_full()
                    .bg(s
                        .muted
                        .blend(highlight.opacity(strength))
                        .opacity(strength.clamp(0., 1.))),
            );
        }
        control.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SHEET_GUTTER, SidebarMode, chat_span, classify_sidebar_drag_target, sidebar_max,
    };

    #[test]
    fn narrow_split_keeps_both_panes_visible_and_the_divider_movable() {
        let usable = 716. - sidebar_max(716., true) - SHEET_GUTTER;
        let initial = chat_span(usable, 0.50);
        let resized = chat_span(usable, (initial.value + 16.) / usable);
        assert!((resized.value - initial.value - 16.).abs() < 0.01);
        let at_left_limit = chat_span(usable, 0.);
        let at_right_limit = chat_span(usable, 1.);
        assert!(at_left_limit.value > 0. && at_left_limit.value < initial.value);
        assert!(at_right_limit.value < usable && at_right_limit.value > resized.value);
    }

    #[test]
    fn sidebar_drag_snaps_between_expanded_and_rail_detents_without_hiding() {
        // Dragging from Expanded: >=140 stays Expanded, anything below snaps to Rail (never Hidden)
        assert_eq!(classify_sidebar_drag_target(false, 220.), SidebarMode::Expanded);
        assert_eq!(classify_sidebar_drag_target(false, 139.), SidebarMode::Rail);
        assert_eq!(classify_sidebar_drag_target(false, 72.), SidebarMode::Rail);
        assert_eq!(classify_sidebar_drag_target(false, 0.), SidebarMode::Rail);
        // Dragging from Rail: >=124 expands, anything below stays Rail (never Hidden)
        assert_eq!(classify_sidebar_drag_target(true, 130.), SidebarMode::Expanded);
        assert_eq!(classify_sidebar_drag_target(true, 96.), SidebarMode::Rail);
        assert_eq!(classify_sidebar_drag_target(true, 20.), SidebarMode::Rail);
    }
}
