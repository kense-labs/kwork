//! Single-select tree with visible-order keyboard navigation.
use crate::primitives::{
    family::{Paint, Slide, disabled_motion},
    glyph::{Glyph, transformed},
    nav::*,
    pro_icons::{ProIcon, pro_icon},
};
use gpui::{prelude::*, *};
use std::collections::BTreeSet;
pub struct TreeNode {
    pub id: SharedString,
    pub name: SharedString,
    pub children: Vec<TreeNode>,
    icon: ProIcon,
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
            folder: false,
        }
    }

    pub fn with_icon(mut self, icon: ProIcon) -> Self {
        self.icon = icon;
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
    selected: Option<SharedString>,
    focus: FocusHandle,
    appearance: BranchRows<Entry>,
    opened: Option<SharedString>,
    settled_once: bool,
    full_width: bool,
    embedded: bool,
    context_actions: bool,
    entrances: std::collections::BTreeMap<SharedString, RowEntrance>,
    chevrons: std::collections::BTreeMap<SharedString, Slide>,
}
#[derive(Clone)]
struct Entry {
    id: SharedString,
    name: SharedString,
    icon: ProIcon,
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
        Self {
            nodes,
            expanded: Default::default(),
            selected: None,
            appearance: Default::default(),
            opened: None,
            settled_once: false,
            full_width: false,
            embedded: false,
            context_actions: false,
            entrances: Default::default(),
            chevrons: Default::default(),
            focus: cx.focus_handle().tab_stop(true),
        }
    }
    pub fn expanded(mut self, ids: Vec<SharedString>) -> Self {
        self.expanded.extend(ids);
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

    pub fn context_actions(mut self) -> Self {
        self.context_actions = true;
        self
    }

    pub fn replace_nodes(&mut self, nodes: Vec<TreeNode>, cx: &mut Context<Self>) {
        self.nodes = nodes;
        cx.notify();
    }

    pub fn replace_expansion(&mut self, ids: impl IntoIterator<Item = SharedString>) {
        self.expanded = ids.into_iter().collect();
    }

    pub fn reveal(
        &mut self,
        id: SharedString,
        ancestors: Vec<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.expanded.extend(ancestors);
        self.select(id, cx);
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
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
        cx.emit(TreeExpansionChanged {
            id: id.clone(),
            expanded,
        });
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
        let visible = self.visible();
        if visible.is_empty() {
            return;
        }
        let selected = visible
            .iter()
            .position(|v| Some(&v.id) == self.selected.as_ref());
        let i = selected.unwrap_or(0);
        let it = &visible[i];
        let dir = e.keystroke.key.as_str();
        let j = match dir {
            "up" => i.saturating_sub(1),
            "down" => selected.map_or(0, |i| (i + 1).min(visible.len() - 1)),
            "home" => 0,
            "end" => visible.len() - 1,
            "left" if self.expanded.contains(&it.id) => {
                self.toggle(&it.id, cx);
                i
            }
            "left" => visible
                .iter()
                .position(|e| Some(&e.id) == it.parent.as_ref())
                .unwrap_or(i),
            "right" if it.branch && !self.expanded.contains(&it.id) => {
                self.toggle(&it.id, cx);
                i
            }
            "right" if it.branch => visible
                .get(i + 1)
                .filter(|child| child.parent.as_ref() == Some(&it.id))
                .map_or(i, |_| i + 1),
            "enter" | "space" => {
                self.activate(it.id.clone(), it.branch, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.select(visible[j].id.clone(), cx);
        cx.stop_propagation()
    }
}
impl Render for TreeView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Paint::get(cx);
        let full_w = self.full_width;
        let container = if self.embedded {
            div().w_full().flex().flex_col().text_color(p.ink)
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
        let visible = self.visible();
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
                let rank = opened.map_or(0, |parent| index.saturating_sub(parent + 1).min(7));
                let animate = !initial && !still;
                RowEntrance {
                    alpha: Slide::new(if animate { 0. } else { 1. }),
                    offset: Slide::new(if animate { -6. } else { 0. }),
                    starts: (animate && rank > 0)
                        .then(|| now + std::time::Duration::from_millis(35 * rank as u64)),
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
                    if live { 0.15 } else { 0.09 },
                    cx,
                );
                entrance.offset.duration(
                    if live { 0. } else { -4. },
                    if live { 0.4 } else { 0.09 },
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
            chevron.duration(target, 0.2, cx);
            let angle = (chevron.get(w, cx) - 1.) * std::f32::consts::FRAC_PI_2;
            root = root.child(
                div()
                    .h(px(36. * a))
                    .opacity(opacity)
                    .overflow_hidden()
                    .child(
                        button(id.clone(), entry.name.clone(), cx)
                            .when(full_w, |b| b.w_full())
                            .relative()
                            .left(px(offset))
                            .tab_index(-1)
                            .justify_start()
                            .pl(px(8. + 16. * entry.depth as f32))
                            .h(px(36.))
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
                            .child(pro_icon(entry.icon, 16., p.secondary))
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
            )
        }
        root
    }
}
