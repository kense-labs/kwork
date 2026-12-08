//! Single-select tree with visible-order keyboard navigation and optional compact IDE styling.
use crate::primitives::{
    family::{Paint, Slide, disabled_motion},
    glyph::{Glyph, transformed},
    nav::*,
    pro_icons::{ProIcon, pro_icon},
};
use gpui::{prelude::*, *};
use std::collections::BTreeSet;

/// Refined dark/light styling tokens for compact IDE file explorers.
#[derive(Clone, Copy, Debug)]
pub struct TreeIdeStyle {
    pub hover_bg: Hsla,
    pub selected_bg: Hsla,
    pub selected_border: Hsla,
    pub selected_accent: Hsla,
    pub indent_guide: Hsla,
    pub ink: Hsla,
    pub selected_ink: Hsla,
    pub muted: Hsla,
    pub chevron: Hsla,
}

pub struct TreeNode {
    pub id: SharedString,
    pub name: SharedString,
    pub children: Vec<TreeNode>,
    icon: ProIcon,
    open_icon: Option<ProIcon>,
    icon_color: Option<Hsla>,
    name_color: Option<Hsla>,
    badge: Option<(SharedString, Hsla)>,
    folder: bool,
}
impl TreeNode {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        children: Vec<Self>,
    ) -> Self {
        let icon = if children.is_empty() {
            ProIcon::PageDoc
        } else {
            ProIcon::Folder
        };
        Self {
            id: id.into(),
            name: name.into(),
            children,
            icon,
            open_icon: None,
            icon_color: None,
            name_color: None,
            badge: None,
            folder: false,
        }
    }

    pub fn with_icon(mut self, icon: ProIcon) -> Self {
        self.icon = icon;
        self
    }

    pub fn with_open_icon(mut self, icon: ProIcon) -> Self {
        self.open_icon = Some(icon);
        self
    }

    pub fn with_icon_color(mut self, color: Hsla) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn with_name_color(mut self, color: Hsla) -> Self {
        self.name_color = Some(color);
        self
    }

    pub fn with_badge(mut self, text: impl Into<SharedString>, color: Hsla) -> Self {
        self.badge = Some((text.into(), color));
        self
    }

    /// Display a directory before its children have been loaded.
    pub fn folder(mut self) -> Self {
        self.folder = true;
        self.icon = ProIcon::Folder;
        self
    }
}
pub struct TreeSelected(pub SharedString);
pub struct TreeActivated(pub SharedString);
pub struct TreeContextRequested(pub SharedString, pub Point<Pixels>);
pub struct TreeExpansionChanged {
    pub id: SharedString,
    pub expanded: bool,
}
struct RowEntrance {
    alpha: Slide,
    offset: Slide,
    starts: Option<web_time::Instant>,
}
pub struct TreeView {
    nodes: Vec<TreeNode>,
    expanded: BTreeSet<SharedString>,
    visible_cache: Vec<Entry>,
    scroll: UniformListScrollHandle,
    selected: Option<SharedString>,
    hovered: Option<SharedString>,
    focus: FocusHandle,
    appearance: BranchRows<Entry>,
    opened: Option<SharedString>,
    settled_once: bool,
    full_width: bool,
    embedded: bool,
    compact_ide: bool,
    ide_style: Option<TreeIdeStyle>,
    context_actions: bool,
    entrances: std::collections::BTreeMap<SharedString, RowEntrance>,
    chevrons: std::collections::BTreeMap<SharedString, Slide>,
}
#[derive(Clone)]
struct Entry {
    id: SharedString,
    name: SharedString,
    icon: ProIcon,
    open_icon: Option<ProIcon>,
    icon_color: Option<Hsla>,
    name_color: Option<Hsla>,
    badge: Option<(SharedString, Hsla)>,
    depth: usize,
    branch: bool,
    parent: Option<SharedString>,
}
impl EventEmitter<TreeSelected> for TreeView {}
impl EventEmitter<TreeActivated> for TreeView {}
impl EventEmitter<TreeContextRequested> for TreeView {}
impl EventEmitter<TreeExpansionChanged> for TreeView {}
impl TreeView {
    pub fn new(nodes: Vec<TreeNode>, cx: &App) -> Self {
        let mut tree = Self {
            nodes,
            expanded: Default::default(),
            visible_cache: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            selected: None,
            hovered: None,
            appearance: Default::default(),
            opened: None,
            settled_once: false,
            full_width: false,
            embedded: false,
            compact_ide: false,
            ide_style: None,
            context_actions: false,
            entrances: Default::default(),
            chevrons: Default::default(),
            focus: cx.focus_handle().tab_stop(true),
        };
        tree.rebuild_visible();
        tree
    }
    pub fn expanded(mut self, ids: Vec<SharedString>) -> Self {
        self.expanded.extend(ids);
        self.rebuild_visible();
        self
    }
    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }
    /// Render directly inside a host pane with its own edges and scrolling.
    pub fn embedded(mut self) -> Self {
        self.full_width = true;
        self.embedded = true;
        self
    }

    /// Use crisp compact IDE row height (25px), virtualized viewport rendering,
    /// indent guides, and refined dark selection shading.
    pub fn ide_compact(mut self) -> Self {
        self.compact_ide = true;
        self
    }

    pub fn set_ide_style(&mut self, style: Option<TreeIdeStyle>) {
        self.ide_style = style;
    }

    pub fn context_actions(mut self) -> Self {
        self.context_actions = true;
        self
    }

    pub fn replace_nodes(&mut self, nodes: Vec<TreeNode>, cx: &mut Context<Self>) {
        self.nodes = nodes;
        self.rebuild_visible();
        cx.notify();
    }

    pub fn replace_expansion(&mut self, ids: impl IntoIterator<Item = SharedString>) {
        self.expanded = ids.into_iter().collect();
        self.rebuild_visible();
    }

    pub fn reveal(
        &mut self,
        id: SharedString,
        ancestors: Vec<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.expanded.extend(ancestors);
        self.rebuild_visible();
        self.select(id, cx);
        self.scroll_selected_into_view();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn hovered_id(&self) -> Option<&SharedString> {
        self.hovered.as_ref()
    }

    fn rebuild_visible(&mut self) {
        self.visible_cache = self.visible();
        if let Some(hovered) = self.hovered.as_ref()
            && !self.visible_cache.iter().any(|entry| &entry.id == hovered)
        {
            self.hovered = None;
        }
    }

    fn scroll_selected_into_view(&self) {
        if self.compact_ide
            && let Some(selected) = self.selected.as_ref()
            && let Some(idx) = self.visible_cache.iter().position(|e| &e.id == selected)
        {
            self.scroll.scroll_to_item(idx, ScrollStrategy::Nearest);
        }
    }

    fn visible(&self) -> Vec<Entry> {
        fn walk(
            nodes: &[TreeNode],
            depth: usize,
            parent: Option<&SharedString>,
            expanded: &BTreeSet<SharedString>,
            out: &mut Vec<Entry>,
        ) {
            for node in nodes {
                out.push(Entry {
                    id: node.id.clone(),
                    name: node.name.clone(),
                    icon: node.icon,
                    open_icon: node.open_icon,
                    icon_color: node.icon_color,
                    name_color: node.name_color,
                    badge: node.badge.clone(),
                    depth,
                    branch: node.folder || !node.children.is_empty(),
                    parent: parent.cloned(),
                });
                if expanded.contains(&node.id) {
                    walk(&node.children, depth + 1, Some(&node.id), expanded, out)
                }
            }
        }
        let mut out = vec![];
        walk(&self.nodes, 0, None, &self.expanded, &mut out);
        out
    }
    fn toggle(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let expanded = !self.expanded.remove(id);
        if expanded {
            self.expanded.insert(id.clone());
            self.opened = Some(id.clone());
        }
        self.rebuild_visible();
        cx.emit(TreeExpansionChanged {
            id: id.clone(),
            expanded,
        });
        cx.notify();
    }
    fn select(&mut self, id: SharedString, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(&id) {
            self.selected = Some(id.clone());
            cx.emit(TreeSelected(id));
        }
        cx.notify()
    }

    fn activate(&mut self, id: SharedString, branch: bool, cx: &mut Context<Self>) {
        if branch {
            self.toggle(&id, cx);
        }
        self.select(id.clone(), cx);
        cx.emit(TreeActivated(id));
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.visible_cache.is_empty() {
            return;
        }
        let selected = self
            .visible_cache
            .iter()
            .position(|v| Some(&v.id) == self.selected.as_ref());
        let i = selected.unwrap_or(0);
        let it_id = self.visible_cache[i].id.clone();
        let it_branch = self.visible_cache[i].branch;
        let it_parent = self.visible_cache[i].parent.clone();
        let dir = e.keystroke.key.as_str();
        let j = match dir {
            "up" => i.saturating_sub(1),
            "down" => selected.map_or(0, |i| (i + 1).min(self.visible_cache.len() - 1)),
            "home" => 0,
            "end" => self.visible_cache.len() - 1,
            "left" if self.expanded.contains(&it_id) => {
                self.toggle(&it_id, cx);
                i
            }
            "left" => self
                .visible_cache
                .iter()
                .position(|e| Some(&e.id) == it_parent.as_ref())
                .unwrap_or(i),
            "right" if it_branch && !self.expanded.contains(&it_id) => {
                self.toggle(&it_id, cx);
                i
            }
            "right" if it_branch => self
                .visible_cache
                .get(i + 1)
                .filter(|child| child.parent.as_ref() == Some(&it_id))
                .map_or(i, |_| i + 1),
            "enter" | "space" => {
                self.activate(it_id, it_branch, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if let Some(target) = self.visible_cache.get(j).map(|e| e.id.clone()) {
            self.select(target, cx);
            self.scroll_selected_into_view();
        }
        cx.stop_propagation()
    }
}
impl Render for TreeView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Paint::get(cx);
        let full_w = self.full_width;
        let compact = self.compact_ide;
        let ide_style = self.ide_style;
        let row_h = if compact { 25. } else { 36. };
        let indent_step = if compact { 14. } else { 16. };
        let base_pad = if compact { 7. } else { 8. };

        // Fast virtualized path for KDE Solution Explorer: only renders the ~25-35
        // rows visible in the viewport with zero per-frame tree cloning, zero BTreeMap
        // animation bookkeeping, and GPU-cached SVG chevrons instead of CPU canvas paths.
        if compact {
            let st = ide_style.unwrap_or(TreeIdeStyle {
                hover_bg: p.hover,
                selected_bg: p.hover,
                selected_border: p.line,
                selected_accent: p.ink,
                indent_guide: p.line,
                ink: p.ink,
                selected_ink: p.ink,
                muted: p.secondary,
                chevron: p.faint,
            });
            let count = self.visible_cache.len();
            let list = uniform_list(
                "ide-tree-rows",
                count,
                cx.processor(move |tree, range: std::ops::Range<usize>, _w, cx| {
                    let mut out = Vec::with_capacity(range.len());
                    for idx in range {
                        let Some(entry) = tree.visible_cache.get(idx) else {
                            continue;
                        };
                        let id = entry.id.clone();
                        let open = tree.expanded.contains(&id);
                        let selected = tree.selected.as_ref() == Some(&id);
                        let hovered = !selected && tree.hovered.as_ref() == Some(&id);
                        let branch = entry.branch;
                        let active_icon = if open {
                            entry.open_icon.unwrap_or(entry.icon)
                        } else {
                            entry.icon
                        };
                        let icon_col = entry.icon_color.unwrap_or(st.muted);
                        let label_col = if selected {
                            entry.name_color.unwrap_or(st.selected_ink)
                        } else {
                            entry.name_color.unwrap_or(st.ink)
                        };
                        let context_id = id.clone();
                        let hover_id = id.clone();
                        let mut row_el = div()
                            .id(id.clone())
                            .w_full()
                            .h(px(row_h))
                            .relative()
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .role(Role::TreeItem)
                            .aria_selected(selected)
                            .when(branch, |d| d.aria_expanded(open))
                            .cursor_pointer()
                            .on_hover(cx.listener(move |tree, inside: &bool, _, cx| {
                                if *inside {
                                    if tree.hovered.as_ref() != Some(&hover_id) {
                                        tree.hovered = Some(hover_id.clone());
                                        cx.notify();
                                    }
                                } else if tree.hovered.as_ref() == Some(&hover_id) {
                                    tree.hovered = None;
                                    cx.notify();
                                }
                            }));

                        for guide_depth in 0..entry.depth {
                            let gx = 6. + base_pad + 5. + indent_step * guide_depth as f32;
                            row_el = row_el.child(
                                div()
                                    .absolute()
                                    .left(px(gx))
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.))
                                    .bg(st.indent_guide),
                            );
                        }

                        let inner = div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .h(px(row_h - 1.))
                            .relative()
                            .rounded(px(5.))
                            .pl(px(base_pad + indent_step * entry.depth as f32))
                            .pr(px(7.))
                            .flex()
                            .items_center()
                            .gap(px(5.5))
                            .text_size(px(12.5))
                            .text_color(label_col)
                            .when(selected, |d| {
                                d.bg(st.selected_bg)
                                    .border_1()
                                    .border_color(st.selected_border)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(
                                        div()
                                            .absolute()
                                            .left(px(0.))
                                            .top(px(5.))
                                            .bottom(px(5.))
                                            .w(px(2.))
                                            .rounded_full()
                                            .bg(st.selected_accent),
                                    )
                            })
                            .when(hovered, |d| d.bg(st.hover_bg))
                            .when(branch, |d| {
                                d.child(
                                    div()
                                        .w(px(11.))
                                        .h(px(11.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(pro_icon(
                                            if open {
                                                ProIcon::ChevronDown
                                            } else {
                                                ProIcon::ChevronRight
                                            },
                                            10.,
                                            st.chevron,
                                        )),
                                )
                            })
                            .when(!branch, |d| d.child(div().w(px(11.)).flex_none()))
                            .child(pro_icon(active_icon, 14., icon_col))
                            .child(div().flex_1().min_w_0().truncate().child(entry.name.clone()))
                            .when_some(entry.badge.clone(), |d, (badge_text, badge_color)| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .pl(px(4.))
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(badge_color)
                                        .child(badge_text),
                                )
                            });

                        out.push(
                            row_el
                                .child(inner)
                                .when(tree.context_actions, |row| {
                                    row.on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |tree, event: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                tree.focus.focus(window, cx);
                                                tree.select(context_id.clone(), cx);
                                                cx.emit(TreeContextRequested(
                                                    context_id.clone(),
                                                    event.position,
                                                ));
                                            },
                                        ),
                                    )
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.focus.focus(w, cx);
                                    s.activate(id.clone(), branch, cx)
                                })),
                        );
                    }
                    out
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .py(px(3.));

            return div()
                .id("tree")
                .size_full()
                .flex()
                .flex_col()
                .role(Role::Tree)
                .relative()
                .text_color(st.ink)
                .track_focus(&self.focus)
                .tab_stop(true)
                .on_hover(cx.listener(|tree, inside: &bool, _, cx| {
                    if !*inside && tree.hovered.take().is_some() {
                        cx.notify();
                    }
                }))
                .on_key_down(cx.listener(|s, e, _, cx| s.key(e, cx)))
                .child(list);
        }

        let container = if self.embedded {
            div()
                .w_full()
                .flex()
                .flex_col()
                .text_color(ide_style.map_or(p.ink, |st| st.ink))
        } else {
            panel(cx).p_2()
        };
        let mut root = container
            .id("tree")
            .role(Role::Tree)
            .relative()
            .track_focus(&self.focus)
            .tab_stop(true)
            .map(|d| {
                if full_w {
                    d.w_full()
                } else {
                    d.w(fit(w, 390.))
                }
            })
            .on_key_down(cx.listener(|s, e, _, cx| s.key(e, cx)));
        let visible = self.visible_cache.clone();
        let opened = visible
            .iter()
            .position(|e| Some(&e.id) == self.opened.as_ref());
        let rows = self.appearance.sync(visible, |v| v.id.clone(), w, cx);
        let mut previous = std::mem::take(&mut self.entrances);
        let now = cx.background_executor().now();
        let still = disabled_motion(cx);
        let initial = !self.settled_once;
        self.settled_once = true;
        for (index, (entry, frame, live)) in rows.into_iter().enumerate() {
            let a = frame.height;
            let id = entry.id;
            let mut entrance = previous.remove(&id).unwrap_or_else(|| {
                let rank = opened.map_or(0, |parent| index.saturating_sub(parent + 1).min(6));
                let animate = !initial && !still;
                RowEntrance {
                    alpha: Slide::new(if animate { 0. } else { 1. }),
                    offset: Slide::new(if animate { -4. } else { 0. }),
                    starts: (animate && rank > 0)
                        .then(|| now + std::time::Duration::from_millis(22 * rank as u64)),
                }
            });
            if !live || still {
                entrance.starts = None;
            }
            if entrance.starts.is_some_and(|t| now < t) {
                w.request_animation_frame();
            } else {
                entrance.starts = None;
                entrance.alpha.duration(
                    if live { 1. } else { 0. },
                    if live { 0.13 } else { 0.08 },
                    cx,
                );
                entrance.offset.duration(
                    if live { 0. } else { -3. },
                    if live { 0.24 } else { 0.08 },
                    cx,
                );
            }
            let opacity = entrance.alpha.get(w, cx).clamp(0., 1.);
            let offset = entrance.offset.get(w, cx);
            self.entrances.insert(id.clone(), entrance);
            let open = self.expanded.contains(&id);
            let selected = self.selected.as_ref() == Some(&id);
            let context_id = id.clone();
            let branch = entry.branch;
            let target = if open { 1. } else { 0. };
            let chevron = self
                .chevrons
                .entry(id.clone())
                .or_insert_with(|| Slide::new(target));
            chevron.duration(target, 0.16, cx);
            let angle = (chevron.get(w, cx) - 1.) * std::f32::consts::FRAC_PI_2;
            let active_icon = if open {
                entry.open_icon.unwrap_or(entry.icon)
            } else {
                entry.icon
            };

            if compact {
                let st = ide_style.unwrap_or(TreeIdeStyle {
                    hover_bg: p.hover,
                    selected_bg: p.hover,
                    selected_border: p.line,
                    selected_accent: p.ink,
                    indent_guide: p.line,
                    ink: p.ink,
                    selected_ink: p.ink,
                    muted: p.secondary,
                    chevron: p.faint,
                });
                let icon_col = entry.icon_color.unwrap_or(st.muted);
                let label_col = if selected {
                    entry.name_color.unwrap_or(st.selected_ink)
                } else {
                    entry.name_color.unwrap_or(st.ink)
                };
                let hovered = !selected && self.hovered.as_ref() == Some(&id);
                let hover_id = id.clone();
                let mut row_el = div()
                    .id(id.clone())
                    .w_full()
                    .h(px(row_h))
                    .relative()
                    .left(px(offset))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .role(Role::TreeItem)
                    .aria_selected(selected)
                    .when(branch, |d| d.aria_expanded(open))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |tree, inside: &bool, _, cx| {
                        if *inside {
                            if tree.hovered.as_ref() != Some(&hover_id) {
                                tree.hovered = Some(hover_id.clone());
                                cx.notify();
                            }
                        } else if tree.hovered.as_ref() == Some(&hover_id) {
                            tree.hovered = None;
                            cx.notify();
                        }
                    }));

                // Vertical indent guides for every ancestor depth level.
                for guide_depth in 0..entry.depth {
                    let gx = 6. + base_pad + 5. + indent_step * guide_depth as f32;
                    row_el = row_el.child(
                        div()
                            .absolute()
                            .left(px(gx))
                            .top_0()
                            .bottom_0()
                            .w(px(1.))
                            .bg(st.indent_guide),
                    );
                }

                let inner = div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .h(px(row_h - 1.))
                    .relative()
                    .rounded(px(5.))
                    .pl(px(base_pad + indent_step * entry.depth as f32))
                    .pr(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(5.5))
                    .text_size(px(12.5))
                    .text_color(label_col)
                    .when(selected, |d| {
                        d.bg(st.selected_bg)
                            .border_1()
                            .border_color(st.selected_border)
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.))
                                    .top(px(5.))
                                    .bottom(px(5.))
                                    .w(px(2.))
                                    .rounded_full()
                                    .bg(st.selected_accent),
                            )
                    })
                    .when(hovered, |d| d.bg(st.hover_bg))
                    .when(branch, |d| {
                        d.child(
                            div()
                                .w(px(11.))
                                .h(px(11.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(transformed(
                                    Glyph::Down,
                                    10.,
                                    st.chevron,
                                    angle,
                                    1.,
                                    (0., 0.),
                                    1.,
                                )),
                        )
                    })
                    .when(!branch, |d| d.child(div().w(px(11.)).flex_none()))
                    .child(pro_icon(active_icon, 14., icon_col))
                    .child(div().flex_1().min_w_0().truncate().child(entry.name))
                    .when_some(entry.badge, |d, (badge_text, badge_color)| {
                        d.child(
                            div()
                                .flex_none()
                                .pl(px(4.))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(badge_color)
                                .child(badge_text),
                        )
                    });

                row_el = row_el
                    .child(inner)
                    .when(self.context_actions && live, |row| {
                        row.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |tree, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                tree.focus.focus(window, cx);
                                tree.select(context_id.clone(), cx);
                                cx.emit(TreeContextRequested(
                                    context_id.clone(),
                                    event.position,
                                ));
                            }),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !live {
                            return;
                        }
                        s.focus.focus(w, cx);
                        s.activate(id.clone(), branch, cx)
                    }));

                root = root.child(
                    div()
                        .h(px(row_h * a))
                        .opacity(opacity)
                        .overflow_hidden()
                        .child(row_el),
                );
            } else {
                root = root.child(
                    div()
                        .h(px(row_h * a))
                        .opacity(opacity)
                        .overflow_hidden()
                        .child(
                            button(id.clone(), entry.name.clone(), cx)
                                .when(full_w, |b| b.w_full())
                                .min_w_0()
                                .overflow_hidden()
                                .relative()
                                .left(px(offset))
                                .tab_index(-1)
                                .justify_start()
                                .pl(px(base_pad + indent_step * entry.depth as f32))
                                .h(px(row_h))
                                .role(Role::TreeItem)
                                .aria_selected(selected)
                                .when(selected, |b| b.bg(p.hover))
                                .when(branch, |b| {
                                    b.aria_expanded(open).child(transformed(
                                        Glyph::Down,
                                        12.,
                                        p.faint,
                                        angle,
                                        1.,
                                        (0., 0.),
                                        1.,
                                    ))
                                })
                                .when(!branch, |b| b.child(div().w(px(12.)).flex_none()))
                                .child(pro_icon(active_icon, 16., entry.icon_color.unwrap_or(p.secondary)))
                                .child(div().flex_1().min_w_0().truncate().child(entry.name))
                                .when(self.context_actions && live, |row| {
                                    row.on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |tree, event: &MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            tree.focus.focus(window, cx);
                                            tree.select(context_id.clone(), cx);
                                            cx.emit(TreeContextRequested(
                                                context_id.clone(),
                                                event.position,
                                            ));
                                        }),
                                    )
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if !live {
                                        return;
                                    }
                                    s.focus.focus(w, cx);
                                    s.activate(id.clone(), branch, cx)
                                })),
                        ),
                );
            }
        }
        root
    }
}
