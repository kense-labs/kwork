//! The document sheet: scrollable tabs, unified selection & status strip, native Kantor editor,
//! and responsive co-editing inspector.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::ui_motion::selection::{Group, SelectionStrip};
use gpui::{prelude::*, *};
use gpui_kit::component::tooltip::Tooltip;
use kui::{
    components::pro_chrome::{
        pro_fold, pro_mix_color, pro_presence, pro_spring_f32, pro_view_transition_fill,
    },
    primitives::pro_icons::{ProIcon, pro_icon, pro_symbol},
};

use crate::{
    coedit::{CoEditProposal, CoEditStatus, ScenarioKey, UserResolutionChoice},
    kar_bridge::KarCommand,
    types::OfficeKind,
    ui_motion::{
        MenuPlacement, Tactile, close_button, icon_button_sm, menu_divider, menu_hint, menu_host,
        menu_icon_item, primary_button, primary_button_sm, soft_button, soft_button_sm,
        text_button_sm,
    },
    ui_primitives::{
        CTRL_H, CTRL_SM_H, DotTone, FS_CONTROL, FS_META, FS_TAG, FS_UI, ICON_SM, ICON_XS,
        LH_META, R_CARD, R_CTRL, R_PILL, R_SM, ROW_H, StudioPalette, TITLEBAR_BUTTON_GAP,
        TITLEBAR_EDGE_INSET, clean_display_doc_name, mono_font,
        render_file_diff_icon, render_folder_icon, render_office_chip,
        render_sample_tag, tnum_features,
    },
    workbench::{
        DockTabDrag, DockTabKey, KarWorkbench, Menu, RightPaneSurface, WorkspaceLayoutMode,
    },
};

fn dock_tab_stable_id(key: &DockTabKey) -> usize {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    h.finish() as usize
}

impl KarWorkbench {
    pub(crate) fn render_office_pane(
        &mut self,
        pane_w: f32,
        doc_left_x: f32,
        single_dock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = StudioPalette::get(cx);

        if single_dock {
            self.set_thread_details_space(false);
        }
        let is_office_surface = self.right_surface == RightPaneSurface::Office;
        let active_tab = self
            .active_office_tab
            .and_then(|i| self.office_tabs.get(i))
            .cloned();
        let active_is_demo =
            is_office_surface && active_tab.as_ref().is_some_and(|t| t.is_demo);
        let active_dirty =
            is_office_surface && active_tab.as_ref().is_some_and(|t| t.is_dirty(cx));
        let wide_canvas = self.layout_mode == WorkspaceLayoutMode::CanvasWide;

        // ── Unified Draggable Safari-Grade Right-Dock Strip (`浏览器` · `变更` · `文件` · `终端` + Docs/Code) ──
        let loc = self.ui_locale;
        self.sync_dock_tab_order();
        let has_more = is_office_surface && active_tab.is_some() && !active_is_demo;
        let supports_full_stage = self.right_surface_supports_full_stage();
        let dock_full = supports_full_stage && self.browser.full_stage;
        let left_pad = (self.workspace_titlebar_leading_edge(window) - doc_left_x).max(10.);
        let right_pad = TITLEBAR_EDGE_INSET + CTRL_SM_H + TITLEBAR_BUTTON_GAP;

        let compact_full_btn = pane_w < 440.;
        let mut right_ctrl_w = 34.0; // `+` button & gap
        if single_dock && !dock_full {
            right_ctrl_w += 34.0; // thread_details_toggle
        }
        if supports_full_stage && (!single_dock || dock_full) {
            right_ctrl_w += if compact_full_btn { 34.0 } else { 94.0 };
        } else if !supports_full_stage && !single_dock && !dock_full {
            right_ctrl_w += 34.0;
        }
        if active_dirty && !active_is_demo {
            right_ctrl_w += 58.0;
        }
        if active_is_demo {
            right_ctrl_w += 84.0;
        }
        if has_more {
            right_ctrl_w += 34.0;
        }

        let ordered_keys = self.dock_tab_order.clone();
        let tab_count = ordered_keys.len();
        let avail_w = (pane_w - left_pad - right_pad - right_ctrl_w - 8.0).max(40.0);
        let last_avail_w =
            window.use_keyed_state("office-dock-last-avail-w", cx, |_, _| avail_w);
        let resizing_strip = (*last_avail_w.read(cx) - avail_w).abs() > 0.5;
        if resizing_strip {
            last_avail_w.update(cx, |v, _| *v = avail_w);
        }

        let active_key = match &self.right_surface {
            RightPaneSurface::Browser => Some(DockTabKey::Browser),
            RightPaneSurface::GitWorkbench => Some(DockTabKey::GitWorkbench),
            RightPaneSurface::Files => Some(DockTabKey::Files),
            RightPaneSurface::Terminal => Some(DockTabKey::Terminal),
            RightPaneSurface::Office => active_tab.as_ref().map(|t| DockTabKey::Office(t.id)),
            RightPaneSurface::CodeFile(p) => Some(DockTabKey::CodeFile(p.clone())),
        };
        let active_slot_idx = active_key
            .as_ref()
            .and_then(|ak| ordered_keys.iter().position(|k| k == ak))
            .unwrap_or(0)
            .min(tab_count.saturating_sub(1));

        let layout = crate::ui_browser::SafariTabLayout::compute(
            avail_w, tab_count, 160.0, 96.0, 168.0, 176.0,
        );
        let drag_stride = layout.inactive_w.max(38.0);
        let animated_track_w = pro_spring_f32(
            "office-dock-track-w",
            layout.total_w.max(1.0),
            if resizing_strip { 0.0 } else { 0.18 },
            window,
            cx,
        );
        let track_visual_w = if tab_count == 0 {
            0.0
        } else {
            animated_track_w.max(layout.total_w)
        };
        let scroll_viewport_w = track_visual_w.min(avail_w);

        let active_drag = self
            .dock_tab_drag
            .as_ref()
            .filter(|d| d.active)
            .cloned();
        let hovered_key = self.hovered_dock_tab.clone();

        let active_pill_bg = if s.dark {
            pro_mix_color(s.sidebar_selected, s.ink, 0.03)
        } else {
            s.sidebar_selected
        };
        let active_pill_border = if s.dark {
            s.line_strong.opacity(0.62)
        } else {
            s.line_soft
        };
        let hover_pill_bg = if s.dark {
            s.ink.opacity(0.06)
        } else {
            s.card.opacity(0.65)
        };

        let mut render_order: Vec<usize> = (0..tab_count).collect();
        render_order.sort_by_key(|&idx| {
            let k = &ordered_keys[idx];
            if active_drag.as_ref().is_some_and(|d| &d.key == k) {
                2u8
            } else if active_key.as_ref() == Some(k) {
                1u8
            } else {
                0u8
            }
        });

        let mut track = div()
            .id("office-dock-tabs-track")
            .relative()
            .w(px(track_visual_w))
            .h(px(CTRL_SM_H))
            .flex_none();

        for idx in render_order {
            let key = ordered_keys[idx].clone();
            let key_hash = dock_tab_stable_id(&key);
            let selected = active_key.as_ref() == Some(&key);
            let is_dragged = active_drag.as_ref().is_some_and(|d| d.key == key);
            let is_hovered = hovered_key.as_ref() == Some(&key) && active_drag.is_none();
            let is_compact_tile = layout.compact_inactive && !selected && !is_dragged;

            let max_drag_x = ((tab_count.saturating_sub(1)) as f32) * drag_stride;
            let drag_visual_x = active_drag.as_ref().and_then(|d| {
                (d.key == key).then(|| {
                    (d.origin_slot_x + (d.current_mouse_x - d.press_mouse_x)).clamp(0.0, max_drag_x)
                })
            });
            let target_x = match drag_visual_x {
                Some(dx) => dx,
                None => layout.slot_x(idx, active_slot_idx),
            };
            let target_w = layout.slot_w(idx, active_slot_idx);
            let slot_secs = if is_dragged || resizing_strip {
                0.0
            } else {
                0.19
            };
            let spring_x = pro_spring_f32(
                ("dock-tab-slot-x", key_hash),
                target_x,
                slot_secs,
                window,
                cx,
            );
            let spring_w = pro_spring_f32(
                ("dock-tab-slot-w", key_hash),
                target_w,
                slot_secs,
                window,
                cx,
            );
            let slot_x = match drag_visual_x {
                Some(dx) => dx,
                None => spring_x,
            };
            let slot_w = if is_dragged { target_w } else { spring_w };
            let pill_w = (slot_w - 3.0).max(34.0).round();

            let next_key = ordered_keys.get(idx + 1);
            let show_right_sep = next_key.is_some_and(|nk| {
                !selected
                    && active_key.as_ref() != Some(nk)
                    && !is_dragged
                    && active_drag.as_ref().is_none_or(|d| &d.key != nk)
                    && hovered_key.as_ref() != Some(&key)
                    && hovered_key.as_ref() != Some(nk)
            });

            let (
                elem_id,
                close_id,
                title_text,
                lead_icon,
                dirty_dot,
                demo_badge,
                office_ctx,
            ): (
                SharedString,
                SharedString,
                String,
                Option<AnyElement>,
                bool,
                bool,
                Option<(usize, u64, bool, Option<std::path::PathBuf>)>,
            ) = match &key {
                DockTabKey::Browser => (
                    "dock-browser".into(),
                    "dock-browser-close".into(),
                    loc.pick("浏览器", "Browser").to_owned(),
                    is_compact_tile.then(|| {
                        pro_symbol(
                            "0 0 24 24",
                            r#"<circle cx="12" cy="12" r="8.5" stroke="currentColor" stroke-width="1.7"/><path d="M14.9 9.1l-1.7 4.1-4.1 1.7 1.7-4.1 4.1-1.7Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>"#,
                            14.,
                            s.muted,
                        )
                        .into_any_element()
                    }),
                    false,
                    false,
                    None,
                ),
                DockTabKey::GitWorkbench => (
                    "dock-git".into(),
                    "dock-git-close".into(),
                    loc.pick("变更", "Diff").to_owned(),
                    Some(render_file_diff_icon(13., s.text).into_any_element()),
                    false,
                    false,
                    None,
                ),
                DockTabKey::Files => (
                    "dock-files".into(),
                    "dock-files-close".into(),
                    loc.pick("文件", "Files").to_owned(),
                    Some(pro_icon(ProIcon::Folder, 13., s.text).into_any_element()),
                    false,
                    false,
                    None,
                ),
                DockTabKey::Terminal => (
                    "dock-terminal".into(),
                    "dock-terminal-close".into(),
                    loc.pick("终端", "Terminal").to_owned(),
                    Some(pro_icon(ProIcon::Terminal, 13., s.text).into_any_element()),
                    false,
                    false,
                    None,
                ),
                DockTabKey::Office(tab_id) => {
                    let Some((o_idx, o_tab)) = self
                        .office_tabs
                        .iter()
                        .enumerate()
                        .find(|(_, t)| t.id == *tab_id)
                    else {
                        continue;
                    };
                    let name = clean_display_doc_name(&o_tab.doc_name(cx));
                    (
                        SharedString::from(format!("office-tab-{tab_id}")),
                        SharedString::from(format!("office-tab-close-{tab_id}")),
                        name,
                        Some(render_office_chip(o_tab.kind, &s).into_any_element()),
                        o_tab.is_dirty(cx),
                        o_tab.is_demo && selected,
                        Some((o_idx, *tab_id, o_tab.is_demo, o_tab.path(cx))),
                    )
                }
                DockTabKey::CodeFile(rel_path) => {
                    let label = rel_path
                        .file_name()
                        .unwrap_or(rel_path.as_os_str())
                        .to_string_lossy()
                        .into_owned();
                    let k_str = format!("code-tab-{}", rel_path.display());
                    (
                        SharedString::from(k_str.clone()),
                        SharedString::from(format!("{k_str}-close")),
                        label,
                        Some(pro_icon(ProIcon::Code, 13., s.pro.purple).into_any_element()),
                        self.source_is_dirty(rel_path),
                        false,
                        None,
                    )
                }
            };

            let close_label = format!("{} {title_text}", loc.pick("关闭", "Close"));
            let tip_title = SharedString::from(title_text.clone());
            let close_key = key.clone();
            let mini_close = is_compact_tile && pill_w < 56.0;
            let close_btn = close_button(close_id, close_label, &s)
                .size(px(if mini_close { 14. } else { 18. }))
                .on_press(cx, move |wb, win, cx| match &close_key {
                    DockTabKey::Browser => wb.close_surface(&RightPaneSurface::Browser, cx),
                    DockTabKey::GitWorkbench => {
                        wb.close_surface(&RightPaneSurface::GitWorkbench, cx)
                    }
                    DockTabKey::Files => wb.close_surface(&RightPaneSurface::Files, cx),
                    DockTabKey::Terminal => wb.close_surface(&RightPaneSurface::Terminal, cx),
                    DockTabKey::Office(tid) => wb.close_office_tab(*tid, win, cx),
                    DockTabKey::CodeFile(p) => wb.close_workspace_code_tab(p, win, cx),
                });

            let pill_shadow = if is_dragged {
                vec![BoxShadow {
                    color: gpui::black().opacity(if s.dark { 0.45 } else { 0.16 }),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(14.),
                    spread_radius: px(0.),
                    inset: false,
                }]
            } else if selected {
                vec![BoxShadow {
                    color: gpui::black().opacity(if s.dark { 0.24 } else { 0.06 }),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(4.),
                    spread_radius: px(0.),
                    inset: false,
                }]
            } else {
                Vec::new()
            };

            let hover_k = key.clone();
            let press_k = key.clone();
            let mid_k = key.clone();
            let ctx_menu_info = office_ctx.map(|(o_idx, tid, is_demo, path)| {
                (Menu::OfficeTabActions(tid), o_idx, tid, is_demo, path)
            });
            let ctx_open = ctx_menu_info
                .as_ref()
                .is_some_and(|(m, ..)| self.open_menu == Some(*m));
            let grp_name = SharedString::from(format!("dock-tab-grp-{key_hash}"));

            let mut tab_pill = div()
                .id(elem_id)
                .role(Role::Tab)
                .w(px(pill_w))
                .h(px(CTRL_SM_H))
                .map(|d| {
                    if is_compact_tile {
                        d.px(px(4.)).justify_center()
                    } else {
                        d.pl(px(9.)).pr(px(25.))
                    }
                })
                .rounded(px(R_SM))
                .bg(if selected || is_dragged {
                    active_pill_bg
                } else if is_hovered {
                    hover_pill_bg
                } else {
                    gpui::transparent_black()
                })
                .when(selected || is_dragged, |d| {
                    d.border_1()
                        .border_color(active_pill_border)
                        .shadow(pill_shadow)
                })
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .when(is_compact_tile, |d| {
                    d.tooltip(move |window, cx| Tooltip::new(tip_title.clone()).build(window, cx))
                })
                .on_hover(cx.listener(move |wb, hovered: &bool, _, cx| {
                    if *hovered {
                        if wb.hovered_dock_tab.as_ref() != Some(&hover_k) {
                            wb.hovered_dock_tab = Some(hover_k.clone());
                            cx.notify();
                        }
                    } else if wb.hovered_dock_tab.as_ref() == Some(&hover_k) {
                        wb.hovered_dock_tab = None;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |wb, ev: &MouseDownEvent, win, cx| {
                        gpui_kit::component::GlobalState::suppress_text_selection(cx);
                        wb.close_menu(cx);
                        match &press_k {
                            DockTabKey::Browser => {
                                wb.open_surface(&RightPaneSurface::Browser, cx);
                            }
                            DockTabKey::GitWorkbench => {
                                wb.open_surface(&RightPaneSurface::GitWorkbench, cx);
                            }
                            DockTabKey::Files => {
                                wb.open_surface(&RightPaneSurface::Files, cx);
                            }
                            DockTabKey::Terminal => {
                                wb.open_surface(&RightPaneSurface::Terminal, cx);
                            }
                            DockTabKey::Office(tid) => {
                                if let Some(o_idx) =
                                    wb.office_tabs.iter().position(|t| t.id == *tid)
                                {
                                    let is_demo = wb.office_tabs[o_idx].is_demo;
                                    let already_sel = wb.right_surface == RightPaneSurface::Office
                                        && wb.active_office_tab == Some(o_idx);
                                    if already_sel && !is_demo && ev.click_count >= 2 {
                                        wb.open_rename_office_tab_dialog(*tid, win, cx);
                                    } else {
                                        wb.activate_office_tab(o_idx, win, cx);
                                    }
                                }
                            }
                            DockTabKey::CodeFile(p) => {
                                wb.right_surface = RightPaneSurface::CodeFile(p.clone());
                                wb.focus_source_editor(p, win, cx);
                                cx.notify();
                            }
                        }
                        if ev.click_count < 2
                            && let Some(cur_pos) =
                                wb.dock_tab_order.iter().position(|k| k == &press_k)
                        {
                            wb.blur_active_browser_webview();
                            let max_x = ((wb.dock_tab_order.len().saturating_sub(1)) as f32)
                                * drag_stride;
                            wb.dock_tab_drag = Some(DockTabDrag {
                                key: press_k.clone(),
                                press_mouse_x: f32::from(ev.position.x),
                                current_mouse_x: f32::from(ev.position.x),
                                origin_slot_x: (cur_pos as f32) * drag_stride,
                                tab_stride: drag_stride,
                                max_x,
                                active: false,
                            });
                        }
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |wb, _, win, cx| {
                        wb.close_menu(cx);
                        match &mid_k {
                            DockTabKey::Browser => wb.close_surface(&RightPaneSurface::Browser, cx),
                            DockTabKey::GitWorkbench => {
                                wb.close_surface(&RightPaneSurface::GitWorkbench, cx)
                            }
                            DockTabKey::Files => wb.close_surface(&RightPaneSurface::Files, cx),
                            DockTabKey::Terminal => {
                                wb.close_surface(&RightPaneSurface::Terminal, cx)
                            }
                            DockTabKey::Office(tid) => wb.close_office_tab(*tid, win, cx),
                            DockTabKey::CodeFile(p) => wb.close_workspace_code_tab(p, win, cx),
                        }
                        cx.stop_propagation();
                    }),
                )
                .when_some(lead_icon, |d, ic| {
                    d.child(div().flex_none().flex().items_center().child(ic))
                })
                .when(!is_compact_tile, |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_left()
                            .text_size(s.font_size(FS_CONTROL))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if selected || is_hovered { s.ink } else { s.muted })
                            .child(title_text),
                    )
                })
                .when(dirty_dot && !is_compact_tile, |d| {
                    d.child(div().flex_none().size(px(6.)).rounded_full().bg(s.pro.amber))
                })
                .when(demo_badge && !is_compact_tile, |d| d.child(render_sample_tag(&s)));

            if let Some((ctx_menu, ..)) = &ctx_menu_info {
                let cm = *ctx_menu;
                tab_pill = tab_pill.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |wb, ev: &MouseDownEvent, win, cx| {
                        wb.open_context_menu_at(cm, ev.position, win, cx);
                        cx.stop_propagation();
                    }),
                );
            }

            let tab_with_menu: AnyElement =
                if let Some((ctx_menu, o_idx, tid, is_demo, disk_path)) = ctx_menu_info
                    && ctx_open
                {
                    menu_host(
                        tab_pill,
                        self.render_office_tab_context_menu(
                            ctx_menu,
                            o_idx,
                            tid,
                            is_demo,
                            disk_path,
                            MenuPlacement::BelowStart,
                            &s,
                            cx,
                        ),
                    )
                    .into_any_element()
                } else {
                    tab_pill.into_any_element()
                };

            track = track.child(
                div()
                    .absolute()
                    .left(px(slot_x + 1.5))
                    .top(px(if is_dragged { -0.5 } else { 0.0 }))
                    .w(px(pill_w))
                    .h(px(CTRL_SM_H))
                    .flex()
                    .items_center()
                    .group(grp_name.clone())
                    .child(tab_with_menu)
                    .child(
                        div()
                            .absolute()
                            .right(px(if mini_close { 1. } else { 4. }))
                            .top(px(if mini_close { 1. } else { 3. }))
                            .when(mini_close, |badge| {
                                badge.rounded_full().bg(s.card.opacity(0.94))
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .when(!selected, |st_div| {
                                st_div
                                    .opacity(0.)
                                    .group_hover(grp_name, |st| st.opacity(1.))
                            })
                            .child(close_btn),
                    )
                    .when(show_right_sep, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-2.0))
                                .top(px(6.))
                                .w(px(1.))
                                .h(px(14.))
                                .rounded_full()
                                .bg(s.line_soft),
                        )
                    }),
            );
        }

        let tabs_scroll = div()
            .id("office-tabs-scroll")
            .role(Role::TabList)
            .aria_label(loc.pick("工作区标签页", "Workspace tabs"))
            .w(px(scroll_viewport_w))
            .h(px(CTRL_SM_H))
            .flex_none()
            .overflow_x_scroll()
            .flex()
            .items_center()
            .child(track);

        let add_doc_inline = if self.menu_uses_browser_floating_popup(Menu::DocAdd) {
            div().into_any_element()
        } else {
            self.render_menu(
                Menu::DocAdd,
                MenuPlacement::BelowStart,
                196.,
                self.surface_choices(&s, cx),
                &s,
                cx,
            )
        };
        let add_doc_menu = menu_host(
            div()
                .relative()
                .child(crate::ui_browser::capture_anchor_bounds(
                    self.browser.doc_add_btn_bounds.clone(),
                ))
                .child(
                    icon_button_sm(
                        "office-add-tab",
                        ProIcon::Plus,
                        loc.pick("打开面板", "Open a surface"),
                        &s,
                    )
                    .lit(self.open_menu == Some(Menu::DocAdd))
                    .on_press(cx, |this, win, cx| {
                        this.toggle_menu_in_window(Menu::DocAdd, win, cx);
                    }),
                ),
            add_doc_inline,
        );

        let more_doc_menu = menu_host(
            icon_button_sm("office-more", ProIcon::MoreHorizontal, "文档操作", &s)
                .lit(self.open_menu == Some(Menu::DocMore))
                .on_press(cx, |this, _, cx| this.toggle_menu(Menu::DocMore, cx)),
            self.render_office_more_menu(&s, cx),
        );
        let header_content = if single_dock && !dock_full && self.thread_details_open {
            // Leave the document's Save and More actions in their usual slots.
            let mut controls_w = pane_w - left_pad - right_pad - CTRL_SM_H - 8.;
            if has_more {
                controls_w -= CTRL_SM_H + TITLEBAR_BUTTON_GAP;
            }
            if active_dirty || active_is_demo {
                controls_w -= 80.;
            }
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                    if window.default_prevented() {
                        return;
                    }
                    gpui_kit::component::GlobalState::suppress_text_selection(cx);
                    if ev.click_count >= 2 {
                        window.titlebar_double_click();
                    } else {
                        window.start_window_move();
                    }
                })
                .child(self.details_titlebar_controls(controls_w, &s, cx))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(tabs_scroll)
                .child(add_doc_menu)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(8.))
                        .h_full()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                            if window.default_prevented() {
                                return;
                            }
                            gpui_kit::component::GlobalState::suppress_text_selection(cx);
                            if ev.click_count >= 2 {
                                window.titlebar_double_click();
                            } else {
                                window.start_window_move();
                            }
                        }),
                )
                .into_any_element()
        };
        let header_h = 2. * crate::ui_primitives::titlebar_center_y(window);
        let header = div()
            .id("office-header-bar")
            .h(px(header_h))
            .overflow_hidden()
            .flex_none()
            .flex()
            .items_center()
            .relative()
            .justify_between()
            .when(left_pad > 0., |d| {
                d.child(
                    div()
                        .flex_none()
                        .w(px(left_pad))
                        .h_full()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                            if window.default_prevented() {
                                return;
                            }
                            gpui_kit::component::GlobalState::suppress_text_selection(cx);
                            if ev.click_count >= 2 {
                                window.titlebar_double_click();
                            } else {
                                window.start_window_move();
                            }
                        }),
                )
            })
            .child(header_content)
            .child(
                div()
                    .flex_none()
                    .pr(px(right_pad))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(active_is_demo, |d| {
                        d.child(
                            soft_button_sm(
                                "office-coedit-toggle",
                                if self.coedit_panel_open {
                                    "收起演练"
                                } else {
                                    "协同演练"
                                },
                                &s,
                            )
                            .child(pro_icon(ProIcon::GitBranch, ICON_XS, s.muted))
                            .on_press(cx, |this, _, cx| {
                                this.coedit_panel_open = !this.coedit_panel_open;
                                cx.notify();
                            }),
                        )
                    })
                    .child({
                        let save_open = active_dirty && !active_is_demo;
                        let save_btn = primary_button_sm("office-save", "保存", &s)
                            .disabled(!save_open)
                            .tip("保存修改  ⌘S")
                            .on_press(cx, |this, window, cx| {
                                this.save_active_document(window, cx)
                            });
                        pro_presence(
                            "office-save-presence",
                            save_open,
                            0.18,
                            0.14,
                            move |amt| {
                                div()
                                    .opacity(amt)
                                    .mr(px(2.))
                                    .child(save_btn)
                                    .into_any_element()
                            },
                        )
                    })
                    .when(single_dock && !dock_full, |d| {
                        d.child(self.thread_details_toggle(&s, cx))
                    })
                    .when(
                        supports_full_stage && (!single_dock || dock_full),
                        |d| {
                            const SVG_FULLSTAGE_EXPAND: &str = r#"<path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>"#;
                            const SVG_FULLSTAGE_SPLIT: &str = r#"<path d="M4 14h6v6M20 10h-6V4M14 10l7-7M3 21l7-7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>"#;
                            let fg = if dock_full { s.pro.accent_info } else { s.text };
                            let ic = if dock_full { s.pro.accent_info } else { s.muted };
                            let (enter_label, enter_tip) = match self.right_surface {
                                RightPaneSurface::Browser => (
                                    loc.pick("全宽浏览", "Full width"),
                                    loc.pick(
                                        "收起对话并展开全宽浏览",
                                        "Expand to full-width browsing",
                                    ),
                                ),
                                RightPaneSurface::Office => (
                                    loc.pick("全宽文稿", "Full width"),
                                    loc.pick(
                                        "收起对话并展开全宽文稿",
                                        "Expand to full-width document view",
                                    ),
                                ),
                                RightPaneSurface::CodeFile(_) => (
                                    loc.pick("全宽编辑", "Full width"),
                                    loc.pick(
                                        "收起对话并展开全宽编辑",
                                        "Expand to full-width editor",
                                    ),
                                ),
                                RightPaneSurface::GitWorkbench => (
                                    loc.pick("全宽变更", "Full width"),
                                    loc.pick(
                                        "收起对话并展开全宽变更对比",
                                        "Expand to full-width Git diff view",
                                    ),
                                ),
                                RightPaneSurface::Files => (
                                    loc.pick("全宽文件", "Full width"),
                                    loc.pick(
                                        "收起对话并展开全宽文件浏览",
                                        "Expand to full-width file explorer",
                                    ),
                                ),
                                RightPaneSurface::Terminal => (
                                    loc.pick("全宽终端", "Full width"),
                                    loc.pick(
                                        "收起对话并展开全宽终端",
                                        "Expand to full-width terminal",
                                    ),
                                ),
                            };
                            d.child(
                                Tactile::ghost(
                                    if dock_full {
                                        "browser-restore-split-header"
                                    } else {
                                        "browser-full-stage-header"
                                    },
                                    &s,
                                )
                                .h(px(CTRL_SM_H))
                                .px(px(if compact_full_btn { 6. } else { 8.5 }))
                                .justify_center()
                                .radius(R_CTRL)
                                .gap(px(5.))
                                .lit(dock_full)
                                .tip(if dock_full {
                                    loc.pick(
                                        "恢复左侧边栏与对话并排分栏",
                                        "Restore sidebar & split view",
                                    )
                                } else {
                                    enter_tip
                                })
                                .child(pro_symbol(
                                    "0 0 24 24",
                                    if dock_full {
                                        SVG_FULLSTAGE_SPLIT
                                    } else {
                                        SVG_FULLSTAGE_EXPAND
                                    },
                                    12.5,
                                    ic,
                                ))
                                .when(!compact_full_btn, |b| {
                                    b.child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .text_size(s.font_size(FS_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(if dock_full {
                                                loc.pick("恢复分栏", "Split view")
                                            } else {
                                                enter_label
                                            }),
                                    )
                                })
                                .on_press(cx, |this, _, cx| {
                                    this.toggle_browser_full_stage(cx);
                                }),
                            )
                        },
                    )
                    .when(
                        !supports_full_stage && !single_dock && !dock_full,
                        |d| {
                            d.child(
                                icon_button_sm(
                                    "office-wide-toggle",
                                    ProIcon::Expand,
                                    if wide_canvas {
                                        loc.pick("恢复均衡分栏", "Balanced split")
                                    } else {
                                        loc.pick("加宽右侧画布", "Widen right stage")
                                    },
                                    &s,
                                )
                                .lit(wide_canvas)
                                .on_press(cx, |this, _, cx| this.toggle_wide_document(cx)),
                            )
                        },
                    )
                    .when(has_more, |d| {
                        d.child(more_doc_menu)
                    }),
            );

        let body = match self.right_surface.clone() {
            RightPaneSurface::Browser => {
                self.render_browser_dock_body(pane_w, single_dock, &s, window, cx)
            }
            RightPaneSurface::GitWorkbench => pro_view_transition_fill(
                "dock-surface-vtx",
                "surface-git",
                self.render_git_workbench_body(pane_w, &s, window, cx),
            ),
            RightPaneSurface::Files => pro_view_transition_fill(
                "dock-surface-vtx",
                "surface-files",
                self.render_files_dock_body(&s, cx),
            ),
            RightPaneSurface::Terminal => pro_view_transition_fill(
                "dock-surface-vtx",
                "surface-terminal",
                self.render_terminal_dock_body(&s, window, cx),
            ),
            RightPaneSurface::CodeFile(rel) => {
                let code_key = SharedString::from(format!("surface-code-{}", rel.display()));
                pro_view_transition_fill(
                    "dock-surface-vtx",
                    code_key,
                    self.render_workspace_code_tab_body(&rel, pane_w, &s, window, cx),
                )
            }
            RightPaneSurface::Office => match active_tab {
                None => pro_view_transition_fill(
                    "dock-surface-vtx",
                    "surface-office-launcher",
                    self.render_office_launcher(pane_w, &s, cx),
                ),
                Some(tab) => {
                    let selection = tab.capture_selection(cx);
                    let already_pinned = self.pinned_target.as_ref().is_some_and(|p| {
                        p.locator == selection.locator && tab.matches_target(p, cx)
                    });
                    let place = selection.locator.target_label();
                    let excerpt = selection.excerpt.replace('\n', " ").trim().to_owned();
                    let raw_status = tab.status(cx);
                    // Suppress redundant initial file-open status ("已打开 xxx.docx" / "Opened xxx")
                    // since the tab bar immediately above already displays the document name.
                    let meaningful_status = {
                        let st = raw_status.trim();
                        if st.is_empty()
                            || st == "就绪"
                            || st == "Ready"
                            || st.starts_with("已打开 ")
                            || st.starts_with("Opened ")
                        {
                            None
                        } else {
                            Some(st.to_owned())
                        }
                    };
                    let telemetry = tab.live_telemetry(cx);
                    let tab_kind = tab.kind;
                    let (ai_label, ai_prompt) = match tab_kind {
                        OfficeKind::Word | OfficeKind::Markdown => (
                            loc.pick("AI 润色", "AI Polish"),
                            loc.pick(
                                "请结合当前引用的文档段落进行专业润色，保持原意更凝练流畅：",
                                "Polish the attached document selection for clarity and tone:",
                            ),
                        ),
                        OfficeKind::Excel => (
                            loc.pick("AI 分析", "AI Analyze"),
                            loc.pick(
                                "请核对并分析当前引用的电子表格数据与公式，指出关键结论或异常项：",
                                "Analyze the attached spreadsheet cells/formulas and summarize key insights:",
                            ),
                        ),
                        OfficeKind::Ppt => (
                            loc.pick("AI 优化", "AI Refine"),
                            loc.pick(
                                "请针对当前引用的幻灯片页面给出结构精简与视觉排版优化建议：",
                                "Suggest concise copy and layout improvements for this slide:",
                            ),
                        ),
                        OfficeKind::Pdf => (
                            loc.pick("AI 提炼", "AI Summarize"),
                            loc.pick(
                                "请提炼当前引用的 PDF 页面核心要点与关键结论：",
                                "Summarize the key points on this PDF page:",
                            ),
                        ),
                    };

                    let ai_btn = (pane_w >= 470.).then(|| {
                        Tactile::ghost("office-ai-assist", &s)
                            .flex_none()
                            .h(px(CTRL_SM_H))
                            .px(px(8.))
                            .radius(R_SM)
                            .gap(px(4.))
                            .text_size(s.font_size(FS_META))
                            .ink(s.text, s.ink)
                            .tip(loc.pick(
                                "自动附带当前文档选区并在对话中起草智能体指令",
                                "Attach selection and draft an AI prompt in chat",
                            ))
                            .child(pro_icon(ProIcon::Bolt, ICON_XS, s.pro.accent_info))
                            .child(ai_label)
                            .on_press(cx, move |this, window, cx| {
                                this.bind_active_selection_to_chat(window, cx);
                                this.fill_starter_prompt(ai_prompt, window, cx);
                                this.composer_editor
                                    .update(cx, |ed, cx| ed.focus(window, cx));
                            })
                    });

                    let quote_btn = if already_pinned {
                        Tactile::soft("office-quote", &s)
                            .fills(s.pro.green_soft, s.pro.green_soft)
                            .flex_none()
                            .h(px(CTRL_SM_H))
                            .px(px(9.))
                            .radius(R_SM)
                            .gap(px(5.))
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.pro.green_ink)
                            .tip(loc.pick(
                                "已引用到对话草稿，点击可同步最新选区",
                                "Selection attached to chat; click to update",
                            ))
                            .child(pro_icon(ProIcon::Check, ICON_XS, s.pro.green_ink))
                            .child(loc.pick("已引用", "Pinned"))
                            .on_press(cx, |this, window, cx| {
                                this.bind_active_selection_to_chat(window, cx)
                            })
                    } else {
                        Tactile::soft("office-quote", &s)
                            .flex_none()
                            .h(px(CTRL_SM_H))
                            .pl(px(8.))
                            .pr(px(10.))
                            .radius(R_SM)
                            .gap(px(5.))
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .tip(loc.pick(
                                "将选中的段落、单元格、幻灯片对象或 PDF 页附带到对话",
                                "Attach selected paragraph, cells, slide object, or PDF page to chat",
                            ))
                            .child(pro_icon(ProIcon::Pin, ICON_XS, s.muted))
                            .child(loc.pick("引用到对话", "Add to chat"))
                            .on_press(cx, |this, window, cx| {
                                this.bind_active_selection_to_chat(window, cx)
                            })
                    };

                    let doc_key = clean_display_doc_name(&tab.doc_name(cx));
                    let live_rev = self.fence_ledger.current_revision(&doc_key);
                    let live_conflicts: Vec<_> = self
                        .fence_ledger
                        .conflicts
                        .iter()
                        .filter(|c| c.doc_key == doc_key)
                        .cloned()
                        .collect();

                    let secondary_meta = if let Some(st) = meaningful_status {
                        st
                    } else if let Some(ref tele) = telemetry {
                        if !excerpt.is_empty() && tab_kind != OfficeKind::Pdf {
                            format!("{tele}  ·  {excerpt}")
                        } else {
                            tele.clone()
                        }
                    } else if !excerpt.is_empty() {
                        excerpt
                    } else {
                        loc.pick("选中内容后可一键引用到对话", "Select content to attach to chat")
                            .to_owned()
                    };

                    let strip = div()
                        .h(px(ROW_H))
                        .pl(px(10.))
                        .pr(px(8.))
                        .border_b_1()
                        .border_color(s.line_soft)
                        .bg(s.stage.opacity(0.45))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(active_is_demo || !live_conflicts.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .rounded(px(R_PILL))
                                    .bg(s.soft)
                                    .font_family(mono_font(cx))
                                    .font_features(tnum_features())
                                    .text_size(px(FS_TAG))
                                    .text_color(s.muted)
                                    .child(format!("rev #{live_rev}")),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .max_w(px((pane_w * 0.36).clamp(96., 220.)))
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(R_SM))
                                .bg(s.soft)
                                .truncate()
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child(place),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(secondary_meta),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .when_some(ai_btn, |r, b| r.child(b))
                                .child(quote_btn),
                        );

                    let has_fence = !live_conflicts.is_empty();
                    let retained_conflicts = window.use_keyed_state(
                        "kar-fence-conflict-last",
                        cx,
                        |_, _| Vec::new(),
                    );
                    if has_fence {
                        let next = live_conflicts.clone();
                        retained_conflicts.update(cx, |slot, _| *slot = next);
                    }
                    let fence_items = if has_fence {
                        live_conflicts
                    } else {
                        retained_conflicts.read(cx).clone()
                    };
                    let fence_banner = (!fence_items.is_empty())
                        .then(|| self.render_live_fence_conflicts(&fence_items, &s, cx));
                    let inspector = active_is_demo.then(|| self.render_coedit_inspector(&s, cx));
                    let inspector_open = self.coedit_panel_open && active_is_demo;
                    let tab_vtx_key = SharedString::from(format!("office-doc-{}", tab.id));

                    pro_view_transition_fill(
                        "dock-surface-vtx",
                        "surface-office-doc",
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(strip)
                            .child(pro_fold(
                                "kar-fence-conflict-fold",
                                has_fence,
                                76.,
                                0.,
                                move || fence_banner.unwrap_or_else(|| div().into_any_element()),
                            ))
                            .child(pro_fold(
                                "kar-coedit-fold",
                                inspector_open,
                                236.,
                                0.,
                                move || inspector.unwrap_or_else(|| div().into_any_element()),
                            ))
                            .child(
                                div().flex_1().min_h_0().overflow_hidden().child(
                                    pro_view_transition_fill(
                                        "office-active-tab-vtx",
                                        tab_vtx_key,
                                        div().size_full().child(tab.any_view()),
                                    ),
                                ),
                            ),
                    )
                }
            },
        };

        div()
            .id("kar-office-drop-zone")
            .size_full()
            .bg(crate::ui_primitives::material::panel_surface(&s))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.handle_dropped_paths_in_office(paths.paths(), window, cx);
            }))
            .child(header)
            .child(div().flex_none().h(px(1.)).bg(s.line))
            .child(div().flex_1().min_h_0().overflow_hidden().child(body))
            .into_any_element()
    }

    fn render_files_dock_body(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        let loc = self.ui_locale;
        let ws = self.effective_workspace_dir();
        let ws_name = ws
            .file_name()
            .and_then(|n| n.to_str())
            .map_or("Kwork", crate::studio_hub::project_display_name)
            .to_owned();
        let show_hidden = self.tree_show_hidden;
        let ws_refresh = ws.clone();
        let ws_toggle = ws;

        let subbar = div()
            .h(px(36.))
            .px(px(12.))
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.stage.opacity(0.45))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(render_folder_icon(ICON_SM, s.muted))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font(cx))
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(ws_name),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        soft_button_sm(
                            "files-dock-hidden-toggle",
                            if show_hidden {
                                loc.pick("隐藏点文件", "Hide dotfiles")
                            } else {
                                loc.pick("显示隐藏文件", "Show dotfiles")
                            },
                            s,
                        )
                        .lit(show_hidden)
                        .on_press(cx, move |this, _, cx| {
                            this.tree_show_hidden = !this.tree_show_hidden;
                            this.prefs.tree_show_hidden = this.tree_show_hidden;
                            this.save_prefs();
                            this.bridge.send(KarCommand::RefreshWorkspaceTree {
                                workspace: ws_toggle.clone(),
                                show_hidden: this.tree_show_hidden,
                            });
                            cx.notify();
                        }),
                    )
                    .child(
                        icon_button_sm(
                            "files-dock-refresh",
                            ProIcon::Refresh,
                            loc.pick("刷新文件树", "Refresh files"),
                            s,
                        )
                        .on_press(cx, move |this, _, _| {
                            this.bridge.send(KarCommand::RefreshWorkspaceTree {
                                workspace: ws_refresh.clone(),
                                show_hidden,
                            });
                        }),
                    ),
            );

        let tree_body = if self.workspace_tree_view.is_some() && self.workspace_tree.is_empty() {
            crate::ui_primitives::pane_empty(
                render_folder_icon(20., s.muted),
                loc.pick("没有可显示的文件", "No files to show"),
                if show_hidden {
                    loc.pick(
                        "添加文件后，点击刷新即可查看。",
                        "Add a file and refresh the list.",
                    )
                } else {
                    loc.pick(
                        "可以显示隐藏文件，或添加文件后刷新。",
                        "Show dotfiles or add a file and refresh.",
                    )
                },
                s,
            )
            .into_any_element()
        } else if let Some(tree_entity) = self.workspace_tree_view.clone() {
            div()
                .id("kar-files-dock-scroll")
                .size_full()
                .overflow_y_scroll()
                .px(px(6.))
                .py(px(4.))
                .child(tree_entity)
                .into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(FS_META))
                .text_color(s.muted)
                .child(loc.pick("正在读取文件…", "Reading workspace files…"))
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(subbar)
            .child(div().flex_1().min_h_0().overflow_hidden().child(tree_body))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_office_tab_context_menu(
        &self,
        menu: Menu,
        tab_idx: usize,
        tab_id: u64,
        is_demo: bool,
        disk_path: Option<std::path::PathBuf>,
        placement: MenuPlacement,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let mut rows: Vec<AnyElement> = Vec::new();
        if !is_demo {
            rows.push(
                menu_icon_item(
                    SharedString::from(format!("doc-ctx-rename-{tab_id}")),
                    ProIcon::Note,
                    loc.pick("重命名文稿…", "Rename document…"),
                    s,
                )
                .on_press(cx, move |this, win, cx| {
                    this.open_rename_office_tab_dialog(tab_id, win, cx);
                })
                .into_any_element(),
            );
            rows.push(
                menu_icon_item(
                    SharedString::from(format!("doc-ctx-save-{tab_id}")),
                    ProIcon::Check,
                    loc.pick("保存", "Save"),
                    s,
                )
                .child(menu_hint("⌘S", s))
                .on_press(cx, move |this, win, cx| {
                    this.open_menu = None;
                    this.activate_office_tab(tab_idx, win, cx);
                    this.save_active_document(win, cx);
                })
                .into_any_element(),
            );
            rows.push(
                menu_icon_item(
                    SharedString::from(format!("doc-ctx-save-as-{tab_id}")),
                    ProIcon::Folder,
                    loc.pick("另存为…", "Save as…"),
                    s,
                )
                .on_press(cx, move |this, win, cx| {
                    this.open_menu = None;
                    this.activate_office_tab(tab_idx, win, cx);
                    this.prompt_save_as_active_document(win, cx);
                })
                .into_any_element(),
            );
        }
        if let Some(p) = disk_path {
            rows.push(
                menu_icon_item(
                    SharedString::from(format!("doc-ctx-reveal-{tab_id}")),
                    ProIcon::FolderOpen,
                    loc.pick("在访达中显示", "Reveal in Finder"),
                    s,
                )
                .on_press(cx, move |this, _, cx| {
                    this.open_menu = None;
                    cx.reveal_path(&p);
                    cx.notify();
                })
                .into_any_element(),
            );
        }
        if !rows.is_empty() {
            rows.push(menu_divider(s).into_any_element());
        }
        rows.push(
            menu_icon_item(
                SharedString::from(format!("doc-ctx-close-{tab_id}")),
                ProIcon::Close,
                loc.pick("关闭文稿", "Close document"),
                s,
            )
            .on_press(cx, move |this, win, cx| {
                this.open_menu = None;
                this.close_office_tab(tab_id, win, cx);
            })
            .into_any_element(),
        );
        self.render_menu_at_cursor(menu, placement, 204., rows, s, cx)
    }

    fn render_office_more_menu(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        let active_id = self
            .active_office_tab
            .and_then(|i| self.office_tabs.get(i))
            .map(|t| t.id);
        let rows: Vec<AnyElement> = vec![
            menu_icon_item("doc-more-rename", ProIcon::Note, "重命名文稿…", s)
                .on_press(cx, move |this, window, cx| {
                    if let Some(id) = active_id {
                        this.open_rename_office_tab_dialog(id, window, cx);
                    }
                })
                .into_any_element(),
            menu_icon_item("doc-more-save", ProIcon::Check, "保存", s)
                .child(menu_hint("⌘S", s))
                .on_press(cx, |this, window, cx| {
                    this.open_menu = None;
                    this.save_active_document(window, cx);
                })
                .into_any_element(),
            menu_icon_item("doc-more-save-as", ProIcon::Folder, "另存为…", s)
                .on_press(cx, |this, window, cx| {
                    this.prompt_save_as_active_document(window, cx);
                })
                .into_any_element(),
            menu_icon_item("doc-more-copy", ProIcon::Copy, "快速保存副本", s)
                .on_press(cx, |this, window, cx| {
                    this.save_copy_of_active_document(window, cx)
                })
                .into_any_element(),
            menu_icon_item("doc-more-quick-edit", ProIcon::Sliders, "按位置精确修改…", s)
                .on_press(cx, |this, window, cx| this.open_quick_edit_modal(window, cx))
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("doc-more-close", ProIcon::Close, "关闭当前文档", s)
                .on_press(cx, move |this, window, cx| {
                    this.open_menu = None;
                    if let Some(id) = active_id {
                        this.close_office_tab(id, window, cx);
                    }
                })
                .into_any_element(),
        ];
        self.render_menu(Menu::DocMore, MenuPlacement::BelowEnd, 212., rows, s, cx)
    }

    fn surface_choices(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let loc = self.ui_locale;
        let mut rows: Vec<AnyElement> = [
            (
                RightPaneSurface::Browser,
                ProIcon::Globe,
                loc.pick("浏览器", "Browser"),
            ),
            (
                RightPaneSurface::Terminal,
                ProIcon::Terminal,
                loc.pick("终端", "Terminal"),
            ),
            (
                RightPaneSurface::Files,
                ProIcon::Folder,
                loc.pick("文件", "Files"),
            ),
            (
                RightPaneSurface::GitWorkbench,
                ProIcon::GitBranch,
                loc.pick("变更", "Diff"),
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (surface, icon, name))| {
            menu_icon_item(("choose-surface", i), icon, name, s)
                .on_press(cx, move |this, _, cx| this.open_surface(&surface, cx))
                .into_any_element()
        })
        .collect();
        rows.push(
            menu_icon_item(
                "surface-doc-library",
                ProIcon::PageDoc,
                loc.pick("文档", "Documents"),
                s,
            )
            .on_press(cx, |this, _, cx| {
                this.close_all_overlays(cx);
                this.open_office_gallery_stage(cx);
            })
            .into_any_element(),
        );
        rows.push(
            menu_icon_item(
                "surface-open-document",
                ProIcon::Folder,
                loc.pick("打开文件…", "Open file…"),
                s,
            )
            .on_press(cx, |this, win, cx| {
                this.close_all_overlays(cx);
                this.pick_documents(win, cx);
            })
            .into_any_element(),
        );
        rows.push(menu_divider(s).into_any_element());
        rows.push(
            menu_icon_item(
                "surface-chat-commands",
                ProIcon::Bolt,
                loc.pick("对话指令…", "Chat commands…"),
                s,
            )
            .disabled(
                !self.access_mode.is_writable()
                    && !matches!(self.access_mode, crate::types::ChatAccessMode::NoneSelected),
            )
            .on_press(cx, |this, win, cx| this.open_slash_picker(win, cx))
            .into_any_element(),
        );
        rows
    }

    fn render_office_launcher(
        &self,
        pane_w: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;

        #[derive(Clone, Copy)]
        enum DockLauncherAction {
            Files,
            Changes,
            PullRequests,
            Terminal,
            Browser,
            Library,
        }

        let tiles: [(DockLauncherAction, Option<ProIcon>, &str); 6] = [
            (
                DockLauncherAction::Files,
                Some(ProIcon::PageDoc),
                loc.pick("文件", "File"),
            ),
            (
                DockLauncherAction::Changes,
                None,
                loc.pick("变更", "Changes"),
            ),
            (
                DockLauncherAction::PullRequests,
                Some(ProIcon::GitBranch),
                "Pull Requests",
            ),
            (
                DockLauncherAction::Terminal,
                Some(ProIcon::Terminal),
                loc.pick("终端", "Terminal"),
            ),
            (
                DockLauncherAction::Browser,
                Some(ProIcon::Globe),
                loc.pick("浏览器", "Browser"),
            ),
            (
                DockLauncherAction::Library,
                Some(ProIcon::Grid),
                loc.pick("文档库", "Library"),
            ),
        ];

        let tile_bg = if s.dark {
            s.card.opacity(0.76)
        } else {
            white().opacity(0.90)
        };
        let tile_hover = if s.dark {
            s.card.blend(white().opacity(0.06)).opacity(0.94)
        } else {
            white()
        };
        let tile_border = if s.dark {
            white().opacity(0.09)
        } else {
            black().opacity(0.09)
        };
        let tile_border_hover = if s.dark {
            white().opacity(0.20)
        } else {
            black().opacity(0.18)
        };
        let tile_shadow = if s.dark {
            vec![BoxShadow {
                color: black().opacity(0.20),
                offset: point(px(0.), px(1.)),
                blur_radius: px(4.),
                spread_radius: px(-1.),
                inset: false,
            }]
        } else {
            vec![BoxShadow {
                color: black().opacity(0.045),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(-1.),
                inset: false,
            }]
        };

        let make_tile = |i: usize,
                         action: DockLauncherAction,
                         icon: Option<ProIcon>,
                         label: &'static str,
                         cx: &mut Context<Self>| {
            let glyph: AnyElement = match icon {
                Some(ic) => pro_icon(ic, 16., s.muted).into_any_element(),
                None => pro_symbol(
                    "0 0 24 24",
                    "<path d=\"M12 4v10M7 9h10M7 19h10\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\"/>",
                    16.,
                    s.muted,
                )
                .into_any_element(),
            };
            Tactile::ghost(("dock-grid-tile", i), s)
                .fills(tile_bg, tile_hover)
                .outlined(tile_border, tile_border_hover)
                .shadow(tile_shadow.clone())
                .flex_1()
                .min_w(px(96.))
                .h(px(84.))
                .px(px(10.))
                .py(px(12.))
                .radius(10.)
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(9.))
                .child(glyph)
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ink)
                        .child(label),
                )
                .on_press(cx, move |this, _win, cx| match action {
                    DockLauncherAction::Files => this.open_surface(&RightPaneSurface::Files, cx),
                    DockLauncherAction::Changes => {
                        this.open_surface(&RightPaneSurface::GitWorkbench, cx)
                    }
                    DockLauncherAction::PullRequests => {
                        this.git_sub_mode = crate::workbench::GitSubMode::PullRequests;
                        this.open_surface(&RightPaneSurface::GitWorkbench, cx);
                    }
                    DockLauncherAction::Terminal => {
                        this.open_surface(&RightPaneSurface::Terminal, cx)
                    }
                    DockLauncherAction::Browser => {
                        this.open_surface(&RightPaneSurface::Browser, cx)
                    }
                    DockLauncherAction::Library => {
                        this.open_office_gallery_stage(cx);
                    }
                })
        };

        // Balanced 3×2 glass tile grid (falls back to 2×3 when pane is narrow).
        let cols = if pane_w < 340. { 2 } else { 3 };
        let docs_single_row = pane_w >= 436.;
        let grid_max_w = if docs_single_row {
            408.
        } else if cols == 3 {
            366.
        } else {
            248.
        };
        let mut grid = div()
            .w_full()
            .max_w(px(grid_max_w))
            .flex()
            .flex_col()
            .gap(px(10.));
        for (row_idx, chunk) in tiles.chunks(cols).enumerate() {
            let mut row = div().w_full().flex().items_center().gap(px(10.));
            for (offset, (action, icon, label)) in chunk.iter().copied().enumerate() {
                row = row.child(make_tile(row_idx * cols + offset, action, icon, label, cx));
            }
            grid = grid.child(row);
        }

        // Unified document creation buttons: DOCX, XLSX, PPTX, and MD share the exact same card language.
        let doc_kinds: [(OfficeKind, &'static str); 4] = [
            (OfficeKind::Word, "DOCX"),
            (OfficeKind::Excel, "XLSX"),
            (OfficeKind::Ppt, "PPTX"),
            (OfficeKind::Markdown, "MD"),
        ];
        let make_doc_btn = |i: usize,
                            kind: OfficeKind,
                            tag: &'static str,
                            cx: &mut Context<Self>| {
            Tactile::ghost(("dock-quick-doc", i), s)
                .fills(tile_bg, tile_hover)
                .outlined(tile_border, tile_border_hover)
                .shadow(tile_shadow.clone())
                .flex_1()
                .min_w(px(88.))
                .h(px(36.))
                .px(px(10.))
                .radius(9.)
                .justify_center()
                .gap(px(6.))
                .text_size(s.font_size(FS_META))
                .font_weight(FontWeight::MEDIUM)
                .ink(s.ink, s.ink)
                .child(render_office_chip(kind, s))
                .child(format!("+ {tag}"))
                .on_press(cx, move |this, win, cx| {
                    this.open_blank_office_tab(kind, win, cx);
                })
        };
        let doc_cols = if docs_single_row { 4 } else { 2 };
        let mut doc_create_grid = div().w_full().flex().flex_col().gap(px(8.));
        for (row_idx, chunk) in doc_kinds.chunks(doc_cols).enumerate() {
            let mut row = div().w_full().flex().items_center().gap(px(8.));
            for (offset, (kind, tag)) in chunk.iter().copied().enumerate() {
                row = row.child(make_doc_btn(row_idx * doc_cols + offset, kind, tag, cx));
            }
            doc_create_grid = doc_create_grid.child(row);
        }

        let open_local_row = Tactile::ghost("dock-quick-open-file", s)
            .fills(tile_bg, tile_hover)
            .outlined(tile_border, tile_border_hover)
            .shadow(tile_shadow)
            .w_full()
            .h(px(36.))
            .px(px(12.))
            .radius(9.)
            .justify_center()
            .gap(px(7.))
            .text_size(s.font_size(FS_META))
            .font_weight(FontWeight::MEDIUM)
            .ink(s.ink, s.ink)
            .child(pro_icon(ProIcon::Folder, ICON_SM, s.muted))
            .child(loc.pick("打开本地文件…", "Open local file…"))
            .on_press(cx, |this, win, cx| this.pick_documents(win, cx));

        let quick_docs = div()
            .w_full()
            .max_w(px(grid_max_w))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(doc_create_grid)
            .child(open_local_row);

        div()
            .id("office-dock-launcher-scroll")
            .size_full()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(24.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(grid)
            .child(quick_docs)
            .into_any_element()
    }

    /// Co-editing sample drawer: responsive `flex_wrap` tiles so narrow split panes never crush text.
    pub(crate) fn render_coedit_inspector(
        &mut self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sc = self.active_coedit_scenario;
        if let Some(live) = self.read_live_coedit_state(sc, cx) {
            let _ = self.coedit_engine.sync_live_state(&live);
        }
        let Some(prop): Option<CoEditProposal> = self
            .coedit_engine
            .proposals()
            .iter()
            .find(|pr| pr.scenario == sc)
            .cloned()
        else {
            return div().into_any_element();
        };
        let op_id = prop.operation_id;

        let moves: Vec<(&'static str, &'static str, &'static str, bool)> = match sc {
            ScenarioKey::WordSameParagraph => vec![
                ("sim-word-date", "改日期 → 12-01", "word_human_date", false),
                (
                    "sim-word-mid",
                    "解决中途再改一次",
                    "word_mid_conflict_edit",
                    false,
                ),
            ],
            ScenarioKey::ExcelSameCellConflict => vec![
                ("sim-excel-b3", "改 B3 → 135,000", "excel_human_b3", false),
                (
                    "sim-excel-mid",
                    "解决中途再改一次",
                    "excel_mid_conflict_edit",
                    false,
                ),
            ],
            ScenarioKey::PptMoveAndText => vec![
                ("sim-ppt-move", "移位文本框", "ppt_human_move", false),
                (
                    "sim-ppt-mid",
                    "解决中途再移一次",
                    "ppt_mid_conflict_move",
                    false,
                ),
                ("sim-ppt-del", "删除文本框", "ppt_human_delete", true),
            ],
        };

        let mut sim_row = div().flex().flex_wrap().items_center().gap(px(6.)).child(
            div()
                .mr(px(2.))
                .text_size(px(FS_META))
                .text_color(s.muted)
                .child("模拟人工操作"),
        );
        for (id, label, step, danger) in moves {
            let btn = if danger {
                Tactile::soft(id, s)
                    .fills(s.pro.red_soft, s.pro.red.opacity(0.16))
                    .h(px(CTRL_SM_H))
                    .px(px(10.))
                    .text_size(px(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.pro.red_ink)
                    .child(label)
            } else {
                Tactile::soft(id, s)
                    .fills(s.card, s.hover)
                    .h(px(CTRL_SM_H))
                    .px(px(10.))
                    .text_size(px(FS_META))
                    .text_color(s.ink)
                    .child(label)
            };
            sim_row = sim_row.child(btn.on_press(cx, move |this, window, cx| {
                this.trigger_coedit_human_step(step, window, cx);
            }));
        }

        let is_deleted = prop.status == CoEditStatus::TargetDeletedConflict;
        let merged = prop.merged_preview.clone().filter(|_| !is_deleted);
        let (third_title, third_tone) = if is_deleted {
            ("智能体提议", DotTone::Danger)
        } else if merged.is_some() {
            ("合并预览", DotTone::Success)
        } else {
            ("智能体提议", DotTone::Warning)
        };
        let third_value = merged.unwrap_or_else(|| prop.proposed_value.clone());

        let versions = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_stretch()
            .gap(px(8.))
            .child(render_version_tile(
                "基准内容",
                &prop.base_value,
                DotTone::Neutral,
                false,
                s,
            ))
            .child(render_version_tile(
                "当前画布",
                &prop.current_value,
                if is_deleted {
                    DotTone::Danger
                } else {
                    DotTone::Info
                },
                false,
                s,
            ))
            .child(render_version_tile(
                third_title,
                &third_value,
                third_tone,
                true,
                s,
            ));

        let summary = self
            .coedit_feedback
            .clone()
            .or_else(|| prop.conflict_reason.clone())
            .unwrap_or_else(|| "两处修改互不冲突，可同时保留。".into());

        let decision = match prop.status {
            CoEditStatus::StaleNeedsReconfirm {
                latest_revision, ..
            } => status_strip(
                DotTone::Warning,
                "解决期间画布又发生了修改，请先核对上方最新内容。".into(),
                s,
            )
            .child(
                primary_button("btn-coedit-reconfirm", "已核对最新内容", s).on_press(
                    cx,
                    move |this, _, cx| {
                        let _ = this
                            .coedit_engine
                            .acknowledge_latest_revision(op_id, latest_revision);
                        this.coedit_feedback = Some("已确认最新版本，可以继续选择裁决方式。".into());
                        cx.notify();
                    },
                ),
            ),
            CoEditStatus::ReadyDualKeep => div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .text_size(px(FS_META))
                        .line_height(px(LH_META))
                        .text_color(s.text)
                        .child(summary),
                )
                .child(
                    primary_button("btn-coedit-apply-dual", "两项都保留", s)
                        .child(pro_icon(ProIcon::Check, ICON_XS, s.on_primary))
                        .on_press(cx, move |this, window, cx| {
                            this.submit_coedit_choice(
                                op_id,
                                UserResolutionChoice::ApplyDualKeep,
                                window,
                                cx,
                            );
                        }),
                ),
            CoEditStatus::ConflictNeedsChoice => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(FS_META))
                        .line_height(px(LH_META))
                        .text_color(s.pro.amber_ink)
                        .child(summary),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    soft_button("btn-coedit-keep", "保留当前值", s)
                                        .fills(s.card, s.hover)
                                        .on_press(cx, move |this, window, cx| {
                                            this.submit_coedit_choice(
                                                op_id,
                                                UserResolutionChoice::KeepCurrent,
                                                window,
                                                cx,
                                            );
                                        }),
                                )
                                .child(
                                    soft_button("btn-coedit-adopt", "采用智能体提议", s)
                                        .fills(s.card, s.hover)
                                        .on_press(cx, move |this, window, cx| {
                                            this.submit_coedit_choice(
                                                op_id,
                                                UserResolutionChoice::AdoptProposal,
                                                window,
                                                cx,
                                            );
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .w(px(124.))
                                        .h(px(CTRL_H))
                                        .px(px(8.))
                                        .rounded(px(R_CTRL))
                                        .bg(s.card)
                                        .border_1()
                                        .border_color(s.line)
                                        .flex()
                                        .items_center()
                                        .child(self.coedit_manual_editor.clone()),
                                )
                                .child(
                                    primary_button("btn-coedit-manual-submit", "手工合并", s)
                                        .on_press(cx, move |this, window, cx| {
                                            let val = this
                                                .coedit_manual_editor
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_owned();
                                            this.submit_coedit_choice(
                                                op_id,
                                                UserResolutionChoice::ManualMerge {
                                                    merged_value: val,
                                                },
                                                window,
                                                cx,
                                            );
                                        }),
                                ),
                        ),
                ),
            CoEditStatus::TargetDeletedConflict => {
                status_strip(DotTone::Danger, summary, s).child(self.coedit_dismiss_morph.clone())
            }
            CoEditStatus::OutcomeUnknown { reason, .. } => status_strip(
                DotTone::Warning,
                format!("写入回执未确认（OutcomeUnknown）：{reason} · 请先核对内容，切勿盲目自动重放"),
                s,
            ),
            CoEditStatus::Resolved { summary } => status_strip(DotTone::Success, summary, s),
        };

        div()
            .id("coedit-inspector-panel")
            .max_h(px(280.))
            .overflow_y_scroll()
            .px(px(14.))
            .py(px(10.))
            .bg(s.stage)
            .border_b_1()
            .border_color(s.line)
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(FS_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child("人机并发双写裁决"),
                            )
                            .child(render_sample_tag(s)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(SelectionStrip::options(
                                "coedit-scenario-strip",
                                "示例场景",
                                Group::Choices,
                                [
                                    (ScenarioKey::WordSameParagraph, "Word"),
                                    (ScenarioKey::ExcelSameCellConflict, "Excel"),
                                    (ScenarioKey::PptMoveAndText, "PPT"),
                                ],
                                self.active_coedit_scenario,
                                s,
                                cx,
                                |wb, sc, win, cx| {
                                    wb.switch_coedit_scenario(sc, win, cx);
                                },
                            ))
                            .child(
                                text_button_sm("coedit-reset-all", "重置", s)
                                    .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                                    .on_press(cx, |this, window, cx| {
                                        this.trigger_coedit_human_step("reset_all", window, cx);
                                    }),
                            ),
                    ),
            )
            .child(sim_row)
            .child(versions)
            .child(decision)
            .into_any_element()
    }

    fn render_live_fence_conflicts(
        &self,
        conflicts: &[crate::coedit::LiveFencedConflict],
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut col = div()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .bg(s.pro.amber_soft)
            .border_b_1()
            .border_color(s.line)
            .flex()
            .flex_col()
            .gap(px(6.));
        for c in conflicts {
            let op_keep = c.operation_id;
            let op_apply = c.operation_id;
            col = col.child(
                div()
                    .w_full()
                    .p(px(10.))
                    .rounded(px(R_CARD))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.pro.amber_ink)
                                    .child(pro_icon(ProIcon::Shield, ICON_XS, s.pro.amber))
                                    .child(format!(
                                        "Revision Fence 拦截（期望 rev #{} · 当前 rev #{}）· {}",
                                        c.expected_revision, c.live_revision, c.target_desc
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(FS_META))
                                    .text_color(s.text)
                                    .child(format!(
                                        "当前内容：“{}”  →  智能体提案：“{}”",
                                        c.current_summary, c.proposed_summary
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                soft_button(
                                    SharedString::from(format!("fence-keep-{op_keep}")),
                                    "保留人工版本",
                                    s,
                                )
                                .on_press(cx, move |this, window, cx| {
                                    this.resolve_fenced_conflict(op_keep, false, window, cx);
                                }),
                            )
                            .child(
                                primary_button(
                                    SharedString::from(format!("fence-apply-{op_apply}")),
                                    "采用智能体修改",
                                    s,
                                )
                                .on_press(cx, move |this, window, cx| {
                                    this.resolve_fenced_conflict(op_apply, true, window, cx);
                                }),
                            ),
                    ),
            );
        }
        col.into_any_element()
    }
}

fn status_strip(tone: DotTone, text: String, s: &StudioPalette) -> Div {
    let (bg, ink, icon) = match tone {
        DotTone::Success => (s.pro.green_soft, s.pro.green_ink, ProIcon::Check),
        DotTone::Danger => (s.pro.red_soft, s.pro.red_ink, ProIcon::AlertTriangle),
        _ => (s.pro.amber_soft, s.pro.amber_ink, ProIcon::AlertTriangle),
    };
    div()
        .w_full()
        .px(px(10.))
        .py(px(7.))
        .rounded(px(R_CTRL))
        .bg(bg)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .child(pro_icon(icon, ICON_SM, ink))
        .child(
            div()
                .flex_1()
                .min_w(px(160.))
                .text_size(px(FS_META))
                .line_height(px(LH_META))
                .text_color(ink)
                .child(text),
        )
}

fn render_version_tile(
    heading: &'static str,
    value: &str,
    tone: DotTone,
    outcome: bool,
    s: &StudioPalette,
) -> Div {
    let bg = if outcome {
        match tone {
            DotTone::Success => s.pro.green_soft,
            DotTone::Warning => s.pro.amber_soft,
            DotTone::Danger => s.pro.red_soft,
            _ => s.card,
        }
    } else {
        s.card
    };

    div()
        .flex_1()
        .min_w(px(148.))
        .p(px(10.))
        .rounded(px(R_CTRL))
        .bg(bg)
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(FS_META))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone.text_color(s))
                .child(div().flex_none().size(px(6.)).rounded_full().bg(tone.dot_color(s)))
                .child(heading),
        )
        .child(
            div()
                .text_size(px(FS_META))
                .line_height(px(LH_META))
                .text_color(s.ink)
                .child(if value.is_empty() {
                    "（已删除）".to_owned()
                } else {
                    value.to_owned()
                }),
        )
}
