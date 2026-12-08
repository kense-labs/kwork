//! Git changes, index and working tree diffs, branch selection and commit history.

use crate::ui_motion::selection::{Group, SelectionStrip};
use std::path::{Path, PathBuf};

use gpui::{prelude::*, *};
use kui::{
    components::{
        branch_graph::{
            BranchAuthor, BranchCommit, BranchGraph, BranchGraphOptions, BranchLane,
            BranchPullRequest, BranchStrategy,
        },
        code_block::CodeBlock,
        code_suggestion::{Decision, Hunk, PatchReview},
    },
    primitives::pro_icons::{ProIcon, pro_icon},
};

use crate::{
    kar_bridge::KarCommand,
    studio_hub::{GitFileEntry, GitWorkspaceSnapshot, WorkspaceFilePreview},
    types::{OfficeKind, SelectionLocator, SelectionTarget},
    ui_motion::{
        MenuPlacement, Tactile, copy_text_button, menu_caption, menu_check, menu_divider, menu_host, menu_icon_item,
        menu_item, primary_button, soft_button, text_button,
    },
    ui_primitives::{
        FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_UI, ICON_SM, LH_CONTROL, LH_META,
        R_PILL, R_SM, StudioPalette, UiLocale, frosted_card, mono_font, render_git_branch_icon,
        render_sample_tag, tnum_features,
    },
    workbench::{GitSubMode, KarWorkbench, Menu},
};

/// Entity wrapper around `gpui_kit::component::input::Editor` so the code editor pane
/// can be mounted with GPUI's `Entity::cached(...)`. Hovering in the File Explorer or
/// toolbar then reuses the editor's cached prepaint and GPU paint primitives in O(1)
/// instead of re-shaping syntax-highlighted lines on every mouse-move frame.
struct CachedCodeEditor {
    editor: Entity<gpui_kit::component::input::EditorState>,
    aria_label: SharedString,
    _subs: Vec<Subscription>,
}

impl CachedCodeEditor {
    fn new(
        editor: Entity<gpui_kit::component::input::EditorState>,
        aria_label: SharedString,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            editor,
            aria_label,
            _subs: Vec::new(),
        };
        this.bind_subscriptions(cx);
        this
    }

    fn bind_subscriptions(&mut self, cx: &mut Context<Self>) {
        self._subs.clear();
        self._subs.push(cx.observe(&self.editor, |_, _, cx| cx.notify()));
        self._subs.push(cx.observe_global::<gpui_kit::base::Theme>(|_, cx| cx.notify()));
        self._subs.push(cx.observe_global::<crate::ActiveIdeTheme>(|_, cx| cx.notify()));
    }

    fn needs_sync(
        &self,
        editor: &Entity<gpui_kit::component::input::EditorState>,
        aria_label: &str,
    ) -> bool {
        self.editor.entity_id() != editor.entity_id() || self.aria_label.as_ref() != aria_label
    }

    fn sync(
        &mut self,
        editor: Entity<gpui_kit::component::input::EditorState>,
        aria_label: SharedString,
        cx: &mut Context<Self>,
    ) {
        if self.needs_sync(&editor, &aria_label) {
            self.editor = editor;
            self.aria_label = aria_label;
            self.bind_subscriptions(cx);
            cx.notify();
        }
    }
}

impl Render for CachedCodeEditor {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::component::input::Editor::new(&self.editor)
            .size_full()
            .appearance(false)
            .bordered(false)
            .h(relative(1.))
            .aria_label(self.aria_label.clone())
    }
}

/// Interactive canvas-drawn Code Minimap mounted alongside the code editor in KDE.
/// Observes only `EditorState` and `ActiveIdeTheme` so GPUI `.cached(...)` skips
/// repaints completely while hovering elsewhere in the workbench.
struct CodeMinimap {
    editor: Entity<gpui_kit::component::input::EditorState>,
    dragging: bool,
    last_bounds: Bounds<Pixels>,
    _subs: Vec<Subscription>,
}

impl CodeMinimap {
    fn new(
        editor: Entity<gpui_kit::component::input::EditorState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            editor,
            dragging: false,
            last_bounds: Bounds::default(),
            _subs: Vec::new(),
        };
        this.bind_subscriptions(cx);
        this
    }

    fn bind_subscriptions(&mut self, cx: &mut Context<Self>) {
        self._subs.clear();
        self._subs.push(cx.observe(&self.editor, |_, _, cx| cx.notify()));
        self._subs.push(cx.observe_global::<crate::ActiveIdeTheme>(|_, cx| cx.notify()));
    }

    fn sync(&mut self, editor: Entity<gpui_kit::component::input::EditorState>, cx: &mut Context<Self>) {
        if self.editor.entity_id() != editor.entity_id() {
            self.editor = editor;
            self.bind_subscriptions(cx);
            cx.notify();
        }
    }

    fn scroll_to_mouse(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let h = f32::from(self.last_bounds.size.height);
        if h <= 1.0 {
            return;
        }
        let local_y = f32::from(position.y - self.last_bounds.origin.y);
        self.editor.update(cx, |ed, cx| {
            use gpui_kit::component::input::RopeExt as _;
            let total_lines = ed.text().lines_len().max(1) as f32;
            let row_pitch = (h / total_lines).clamp(1.2, 3.0);
            let map_h = (total_lines * row_pitch).min(h).max(1.0);
            let rel_y = (local_y / map_h).clamp(0.0, 1.0);
            let lh = f32::from(ed.line_height().unwrap_or(px(20.))).max(12.0);
            let visible_rows = ed
                .visible_row_range()
                .map(|r| r.end.saturating_sub(r.start).max(1) as f32)
                .unwrap_or(30.0);
            // Never overscroll short files into blank void; map 0..1 cleanly across scrollable range.
            let max_scroll = ((total_lines - visible_rows).max(0.0)) * lh;
            let target_y = -(rel_y * max_scroll);
            let cur = ed.scroll_offset();
            ed.set_scroll_offset(Point::new(cur.x, px(target_y)), cx);
        });
    }
}

impl Render for CodeMinimap {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::ide_theme::parse_hex_hsla;
        use gpui_kit::component::input::RopeExt as _;
        let theme = cx.global::<crate::ActiveIdeTheme>().0.clone();
        let bg = parse_hex_hsla(&theme.surfaces.editor_bg, 0x282C34);
        let line_border = parse_hex_hsla(&theme.surfaces.border, 0x181A1F);
        let ink_base = parse_hex_hsla(&theme.surfaces.foreground, 0xABB2BF);
        let kw_color = parse_hex_hsla(&theme.syntax.keyword, 0xC678DD);
        let str_color = parse_hex_hsla(&theme.syntax.string, 0x98C379);
        let cmt_color = parse_hex_hsla(&theme.syntax.comment, 0x5C6370);
        let fn_color = parse_hex_hsla(&theme.syntax.function, 0x61AFEF);
        let accent = parse_hex_hsla(&theme.surfaces.accent, 0x61AFEF);

        // Snapshot compact line summaries (max 400 sampled lines for O(1) 120fps paint).
        let (sampled_lines, total_lines, vis_range, diag_lines) =
            self.editor.read_with(cx, |ed, _| {
                let rope = ed.text();
                let total = rope.lines_len().max(1);
                let step = (total / 400).max(1);
                let mut samples: Vec<(usize, u8, u8, u8)> = Vec::with_capacity(total.min(400));
                let mut row = 0usize;
                while row < total {
                    let slice = rope.slice_line(row).to_string();
                    let indent = slice
                        .bytes()
                        .take_while(|b| *b == b' ' || *b == b'\t')
                        .count()
                        .min(32) as u8;
                    let trimmed = slice.trim();
                    let len = trimmed.len().min(96) as u8;
                    let kind = if trimmed.starts_with("//")
                        || trimmed.starts_with('#')
                        || trimmed.starts_with("/*")
                    {
                        1 // comment
                    } else if trimmed.starts_with("pub ")
                        || trimmed.starts_with("fn ")
                        || trimmed.starts_with("struct ")
                        || trimmed.starts_with("class ")
                        || trimmed.starts_with("impl ")
                        || trimmed.starts_with("def ")
                        || trimmed.starts_with("func ")
                    {
                        2 // keyword/decl
                    } else if trimmed.contains('"') {
                        3 // string
                    } else if trimmed.contains('(') {
                        4 // call/fn
                    } else {
                        0
                    };
                    samples.push((row, indent, len, kind));
                    row += step;
                }
                let vis = ed.visible_row_range().unwrap_or(0..total.min(40));
                let mut diags: Vec<(usize, bool)> = Vec::new();
                if let Some(set) = ed.diagnostics() {
                    for d in set.iter().take(80) {
                        let line = rope.offset_to_position(d.range.start).line as usize;
                        let is_err = matches!(
                            d.severity,
                            gpui_kit::base::input::DiagnosticSeverity::Error
                        );
                        diags.push((line, is_err));
                    }
                }
                (samples, total, vis, diags)
            });

        let weak = cx.weak_entity();
        div()
            .id("kde-code-minimap")
            .w(px(72.))
            .h_full()
            .flex_none()
            .bg(bg)
            .border_l_1()
            .border_color(line_border)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.dragging = true;
                    this.scroll_to_mouse(ev.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.dragging {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.scroll_to_mouse(ev.position, cx);
                    } else {
                        this.dragging = false;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.dragging = false;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.dragging = false;
                }),
            )
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let _ = weak.update(cx, |this, _| {
                            this.last_bounds = bounds;
                        });
                        bounds
                    },
                    move |bounds, _, window, _cx| {
                        let h = f32::from(bounds.size.height);
                        let w = f32::from(bounds.size.width);
                        if h <= 4.0 || w <= 4.0 {
                            return;
                        }
                        let total_f = total_lines as f32;
                        let row_pitch = (h / total_f).clamp(1.2, 3.0);
                        let map_h = (total_f * row_pitch).min(h);
                        let scale_y = map_h / total_f;

                        // Viewport highlight box — safely clamp so `min <= max` even at EOF of huge files!
                        let min_box_h = 12.0_f32.min(h);
                        let raw_top = (vis_range.start as f32 * scale_y).clamp(0.0, h);
                        let raw_bot = (vis_range.end as f32 * scale_y).clamp(raw_top, h);
                        let box_h = (raw_bot - raw_top).max(min_box_h).min(h);
                        let vis_top = raw_top.min((h - box_h).max(0.0));
                        window.paint_quad(fill(
                            Bounds::new(
                                point(bounds.origin.x, bounds.origin.y + px(vis_top)),
                                size(bounds.size.width, px(box_h)),
                            ),
                            accent.opacity(0.14),
                        ));
                        window.paint_quad(fill(
                            Bounds::new(
                                point(bounds.origin.x, bounds.origin.y + px(vis_top)),
                                size(px(2.), px(box_h)),
                            ),
                            accent.opacity(0.65),
                        ));

                        // Miniature syntax-tinted code lines
                        for &(row, indent, len, kind) in &sampled_lines {
                            if len == 0 {
                                continue;
                            }
                            let y = row as f32 * scale_y;
                            if y > h - 1.0 {
                                break;
                            }
                            let x = 6.0 + (indent as f32 * 0.8).min(w * 0.35);
                            let bar_w = ((len as f32) * 0.62).clamp(4.0, (w - x - 6.0).max(4.0));
                            let color = match kind {
                                1 => cmt_color.opacity(0.35),
                                2 => kw_color.opacity(0.62),
                                3 => str_color.opacity(0.55),
                                4 => fn_color.opacity(0.50),
                                _ => ink_base.opacity(0.32),
                            };
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.origin.x + px(x), bounds.origin.y + px(y)),
                                    size(px(bar_w), px(1.5)),
                                ),
                                color,
                            ));
                        }

                        // Diagnostic tick marks on right edge
                        for &(line, is_err) in &diag_lines {
                            let y = (line as f32 * scale_y).clamp(0.0, h - 2.0);
                            let color: Hsla = if is_err {
                                rgb(0xE06C75).into()
                            } else {
                                rgb(0xE5C07B).into()
                            };
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.origin.x + px(w - 5.0), bounds.origin.y + px(y)),
                                    size(px(4.), px(2.5)),
                                ),
                                color,
                            ));
                        }
                    },
                )
                .size_full(),
            )
    }
}

pub fn build_branch_graph_options(snap: &GitWorkspaceSnapshot) -> BranchGraphOptions {
    let base_branch = if snap.default_branch.is_empty() {
        "main".to_owned()
    } else {
        snap.default_branch.clone()
    };
    let active_branch = snap
        .current_branch
        .clone()
        .unwrap_or_else(|| base_branch.clone());

    let mut lanes = vec![BranchLane::new(base_branch.clone())];
    if active_branch != base_branch {
        lanes.push(BranchLane::new(active_branch.clone()));
    }
    for b in &snap.local_branches {
        if b != &base_branch && b != &active_branch && lanes.len() < 4 {
            lanes.push(BranchLane::new(b.clone()));
        }
    }

    let commits: Vec<BranchCommit> = if snap.commits.is_empty() {
        vec![BranchCommit {
            id: "head".into(),
            hash: "HEAD".into(),
            message: "当前代码仓暂无提交历史或正在加载".into(),
            body: None,
            branch: active_branch.clone().into(),
            parents: Vec::new(),
            author: BranchAuthor {
                name: "Workspace".into(),
                avatar: None,
            },
            date: "刚刚".into(),
            additions: None,
            deletions: None,
            files: None,
        }]
    } else {
        snap.commits
            .iter()
            .map(|c| BranchCommit {
                id: c.id.clone().into(),
                hash: c.hash.clone().into(),
                message: c.message.clone().into(),
                body: c.body.clone().map(Into::into),
                branch: c.branch.clone().into(),
                parents: c.parents.iter().cloned().map(Into::into).collect(),
                author: BranchAuthor {
                    name: c.author.clone().into(),
                    avatar: None,
                },
                date: c.date.clone().into(),
                additions: Some(c.additions),
                deletions: Some(c.deletions),
                files: Some(c.files),
            })
            .collect()
    };

    let pr_branch = if active_branch != base_branch {
        active_branch.clone()
    } else {
        lanes
            .get(1)
            .map(|l| l.name.to_string())
            .unwrap_or_else(|| base_branch.clone())
    };

    BranchGraphOptions {
        commits,
        branches: lanes,
        pull_request: BranchPullRequest {
            number: 1,
            title: format!("{pr_branch} → {base_branch}").into(),
            branch: pr_branch.into(),
        },
        strategy: None,
        default_strategy: BranchStrategy::Open,
        strategies: vec![
            BranchStrategy::Open,
            BranchStrategy::Merge,
            BranchStrategy::Rebase,
            BranchStrategy::Squash,
        ],
        title: Some("分支拓扑与合并策略模拟".into()),
        autoplay: false,
        speed: 1.0,
        paused: true,
        accent: None,
        label: Some("Git 分支历史图".into()),
    }
}

impl KarWorkbench {
    pub(crate) fn rebuild_git_branch_graph(&mut self, cx: &mut Context<Self>) {
        let opts = build_branch_graph_options(&self.git_snapshot);
        self.git_branch_graph = Some(cx.new(|cx| BranchGraph::new(opts, cx)));
    }

    pub(crate) fn render_git_workbench_body(
        &mut self,
        pane_w: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.git_snapshot.is_demo && self.git_branch_graph.is_none() {
            self.rebuild_git_branch_graph(cx);
        }

        let snap = self.git_snapshot.clone();
        let ws = self.effective_workspace_dir();
        let loc = self.ui_locale;
        if (!snap.is_repo && !snap.is_demo) || snap.error.is_some() {
            let (title, detail) = match snap.error.as_deref() {
                Some(error) => (loc.pick("无法读取 Git 仓库", "Couldn’t read Git repository"), error),
                None => (
                    loc.pick("当前文件夹没有 Git 仓库", "No Git repository in this folder"),
                    loc.pick("选择已有仓库，查看分支和文件更改。", "Choose a repository to see its branches and changes."),
                ),
            };
            return crate::ui_primitives::pane_empty(render_git_branch_icon(20., s.muted), title, detail, s)
            .child(
                soft_button("git-pick-project", loc.pick("选择项目文件夹…", "Choose project folder…"), s)
                    .mt(px(16.))
                    .on_press(cx, |this, win, cx| this.pick_workspace(win, cx)),
            )
            .into_any_element();
        }
        let branch_name = snap.current_branch.clone().unwrap_or_else(|| "HEAD".into());
        let dirty_count = snap.dirty_count();
        let staged_count = snap.staged_count();

        let commit_open = window.use_keyed_state("git-show-commit-form", cx, |_, _| false);
        let show_commit = *commit_open.read(cx);

        let is_changes = self.git_sub_mode == GitSubMode::Changes;
        let ws_for_forge = ws.clone();
        let sub_mode_pill = SelectionStrip::options(
            "git-views",
            loc.pick("Git 视图", "Git views"),
            Group::Tabs,
            [
                (
                    GitSubMode::Changes,
                    format!("{} {dirty_count}", loc.pick("更改", "Changes")),
                ),
                (
                    GitSubMode::Graph,
                    if snap.is_demo {
                        loc.pick("拓扑", "Demo")
                    } else {
                        loc.pick("历史", "History")
                    }
                    .to_owned(),
                ),
                (GitSubMode::PullRequests, "PR".to_owned()),
                (GitSubMode::Issues, loc.pick("议题", "Issues").to_owned()),
            ],
            self.git_sub_mode,
            s,
            cx,
            move |wb, mode, _, cx| {
                wb.git_sub_mode = mode;
                if matches!(mode, GitSubMode::PullRequests | GitSubMode::Issues) {
                    wb.bridge.send(KarCommand::RefreshForgeData {
                        workspace: ws_for_forge.clone(),
                    });
                }
                cx.notify();
            },
        );

        // ── Branch Picker Trigger + Menu ────────────────────────────────────
        let compact_toolbar = pane_w < 470.;
        let branch_trigger = Tactile::ghost("git-branch-trigger", s)
            .radius(5.)
            .h(px(28.))
            .px(px(6.))
            .gap(px(5.))
            .lit(self.open_menu == Some(Menu::GitBranch))
            .aria(format!("{} · {}", loc.pick("切换分支", "Switch branch"), branch_name))
            .tip(loc.pick("切换或新建本地分支", "Switch or create a local branch"))
            .child(render_git_branch_icon(12., s.text))
            .child(
                div()
                    .max_w(px(if compact_toolbar { 74. } else { 132. }))
                    .truncate()
                    .text_size(px(FS_CONTROL))
                    .line_height(px(LH_CONTROL))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(branch_name.clone()),
            )
            .child(pro_icon(ProIcon::ChevronDown, 10., s.text))
            .on_press(cx, |this, _, cx| this.toggle_menu(Menu::GitBranch, cx));

        let branch_menu =
            self.render_git_branch_menu(Menu::GitBranch, &snap, &branch_name, MenuPlacement::BelowStart, s, cx);

        let ws_refresh = ws.clone();
        let ws_pull = ws.clone();
        let ws_push = ws.clone();

        let ws_stage = ws.clone();
        let ws_unstage = ws.clone();
        let index_paths: Vec<_> = snap
            .files
            .iter()
            .filter(|f| f.is_staged())
            .map(|f| f.path.clone())
            .collect();
        let mut remote_rows = vec![
            menu_icon_item(
                "git-menu-stage-all",
                ProIcon::Plus,
                loc.pick("全部暂存", "Stage all changes"),
                s,
            )
            .disabled(snap.is_demo || !snap.files.iter().any(|f| f.has_unstaged()))
            .on_press(cx, move |wb, _, cx| {
                wb.open_menu = None;
                wb.bridge.send(KarCommand::GitStageAll {
                    workspace: ws_stage.clone(),
                });
                cx.notify();
            })
            .into_any_element(),
            menu_icon_item(
                "git-menu-unstage-all",
                ProIcon::Minus,
                loc.pick("全部取消暂存", "Unstage all changes"),
                s,
            )
            .disabled(snap.is_demo || index_paths.is_empty())
            .on_press(cx, move |wb, _, cx| {
                wb.open_menu = None;
                wb.bridge.send(KarCommand::GitUnstagePaths {
                    workspace: ws_unstage.clone(),
                    paths: index_paths.clone(),
                });
                cx.notify();
            })
            .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("git-pull-btn", ProIcon::Download, loc.pick("拉取上游更改", "Pull from upstream"), s)
                .disabled(snap.is_demo || snap.upstream.is_none())
                .when(snap.upstream.is_none(), |item| item.tip(loc.pick("当前分支未设置上游", "This branch has no upstream")))
                .on_press(cx, move |this, _, cx| {
                    this.open_menu = None;
                    this.bridge.send(KarCommand::GitPull {
                        workspace: ws_pull.clone(),
                    });
                    cx.notify();
                })
                .into_any_element(),
            menu_icon_item("git-push-btn", ProIcon::Upload, loc.pick("推送当前分支", "Push current branch"), s)
                .disabled(snap.is_demo || !snap.has_origin || snap.current_branch.is_none())
                .when(!snap.has_origin, |item| item.tip(loc.pick("尚未配置 origin 远端", "No origin remote configured")))
                .on_press(cx, move |this, _, cx| {
                    this.open_menu = None;
                    this.bridge.send(KarCommand::GitPush {
                        workspace: ws_push.clone(),
                    });
                    cx.notify();
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item(
                "git-open-external-editor",
                ProIcon::ExternalArrow,
                loc.pick("在外部编辑器中打开仓库", "Open in external editor"),
                s,
            )
            .on_press(cx, |this, _, cx| {
                this.open_menu = None;
                this.open_workspace_in_preferred_editor(None, cx);
            })
            .into_any_element(),
        ];
        if compact_toolbar {
            let workspace = ws.clone();
            let refresh = menu_icon_item(
                "git-menu-refresh",
                ProIcon::Refresh,
                loc.pick("刷新变更", "Refresh changes"),
                s,
            )
            .on_press(cx, move |this, _, cx| {
                this.open_menu = None;
                this.bridge.send(KarCommand::RefreshGitWorkspace {
                    workspace: workspace.clone(),
                });
                cx.notify();
            });
            remote_rows.insert(0, refresh.into_any_element());
        }
        let remote_menu = menu_host(
            crate::ui_motion::icon_button(
                "git-more",
                ProIcon::MoreHorizontal,
                loc.pick("更多 Git 操作", "More Git actions"),
                s,
            )
            .lit(self.open_menu == Some(Menu::GitMore))
            .on_press(cx, |this, _, cx| this.toggle_menu(Menu::GitMore, cx)),
            self.render_menu(
                Menu::GitMore,
                MenuPlacement::BelowEnd,
                192.,
                remote_rows,
                s,
                cx,
            ),
        );

        let status_strip = div()
            .min_h(px(40.))
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex_none()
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
                    .child(sub_mode_pill)
                    .child(menu_host(branch_trigger, branch_menu))
                    .when(snap.ahead > 0 || snap.behind > 0, |row| {
                        row.child(
                            div()
                                .h(px(20.))
                                .px(px(6.))
                                .rounded(px(5.))
                                .bg(s.soft)
                                .font_features(tnum_features())
                                .text_size(px(FS_TAG))
                                .text_color(s.text)
                                .flex()
                                .items_center()
                                .child(format!("↑{} ↓{}", snap.ahead, snap.behind)),
                        )
                    })
                    .when(snap.is_demo, |row| row.child(render_sample_tag(s))),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .when(!compact_toolbar, |row| {
                        row.child(crate::ui_motion::icon_button(
                            "git-refresh-btn",
                            ProIcon::Refresh,
                            loc.pick("刷新变更", "Refresh changes"),
                            s,
                        )
                        .on_press(cx, move |this, _, _| {
                            this.bridge.send(KarCommand::RefreshGitWorkspace {
                                workspace: ws_refresh.clone(),
                            });
                        }))
                    })
                    .child(remote_menu)
                    .when(is_changes && dirty_count > 0 && !snap.is_demo, |d| {
                        d.child(
                            crate::ui_motion::icon_button(
                                "git-toggle-commit",
                                ProIcon::Check,
                                loc.pick("编写提交说明", "Write commit message"),
                                s,
                            )
                            .lit(show_commit)
                            .on_press(cx, move |this, window, cx| {
                                commit_open.update(cx, |open, cx| {
                                    *open = !*open;
                                    cx.notify();
                                });
                                if *commit_open.read(cx) {
                                    window.focus(&this.git_commit_input.focus_handle(cx), cx);
                                }
                            }),
                        )
                    })
                    .child(
                        text_button(
                            "git-ai-review-btn",
                            loc.pick("起草审查请求", "Draft review"),
                            s,
                        )
                        .tip(loc.pick("将当前分支和改动文件填入输入框，确认发送后由智能体审查", "Add the current branch and changed files to a review draft you can edit and send"))
                        .disabled(
                            dirty_count == 0
                                || snap.is_demo
                                || !(self.access_mode.is_writable()
                                    || matches!(
                                        self.access_mode,
                                        crate::types::ChatAccessMode::NoneSelected
                                    )),
                        )
                        .on_press(cx, move |this, win, cx| {
                            this.pin_git_changes_to_composer(win, cx);
                        }),
                    ),
            );

        let body = match self.git_sub_mode {
            GitSubMode::Changes => self.render_git_changes_section(
                &snap,
                &ws,
                staged_count,
                dirty_count,
                show_commit,
                s,
                cx,
            ),
            GitSubMode::Graph => self.render_git_graph_section(&snap, s, cx),
            GitSubMode::PullRequests => self.render_git_prs_section(&snap, &ws, s, window, cx),
            GitSubMode::Issues => self.render_git_issues_section(&ws, s, window, cx),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(status_strip)
            .child(
                div()
                    .id("kar-git-workbench-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(8.))
                    .child(body),
            )
            .into_any_element()
    }

    pub(crate) fn render_git_branch_menu(
        &self,
        menu: Menu,
        snap: &GitWorkspaceSnapshot,
        current: &str,
        placement: MenuPlacement,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let ws = self.effective_workspace_dir();
        let mut rows: Vec<AnyElement> =
            vec![menu_caption(loc.pick("切换本地分支", "Switch branch"), s).into_any_element()];

        for (ix, br) in snap.local_branches.iter().enumerate() {
            let is_cur = br == current;
            let br_target = br.clone();
            let ws_sw = ws.clone();
            rows.push(
                menu_item(
                    ("git-br-item", ix),
                    Some(render_git_branch_icon(
                        13.,
                        if is_cur { s.ink } else { s.muted },
                    )),
                    br.clone(),
                    s,
                )
                .when(is_cur, |r| r.child(menu_check(s)))
                .on_press(cx, move |this, _, cx| {
                    this.open_menu = None;
                    if !is_cur {
                        this.bridge.send(KarCommand::GitSwitchBranch {
                            workspace: ws_sw.clone(),
                            branch: br_target.clone(),
                            create: false,
                        });
                    }
                    cx.notify();
                })
                .into_any_element(),
            );
        }

        rows.push(menu_divider(s).into_any_element());
        let ws_new = ws;
        rows.push(
            menu_icon_item(
                "git-br-create",
                ProIcon::Plus,
                loc.pick("新建分支…", "Create new branch…"),
                s,
            )
            .disabled(snap.is_demo)
            .on_press(cx, move |this, window, cx| {
                this.open_menu = None;
                this.branch_workspace = Some(ws_new.clone());
                this.branch_input.update(cx, |field, cx| {
                    field.set_value("", window, cx);
                    field.set_error("", cx);
                });
                this.branch_dialog
                    .update(cx, |dialog, cx| dialog.set_open(true, window, cx));
                cx.notify();
            })
            .into_any_element(),
        );

        self.render_menu(menu, placement, 228., rows, s, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_git_changes_section(
        &mut self,
        snap: &GitWorkspaceSnapshot,
        ws: &Path,
        staged_count: usize,
        dirty_count: usize,
        show_commit: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let ws_commit = ws.to_path_buf();
        let committing = self.committing_workspaces.contains(ws);
        let stage_paths: Vec<_> = snap
            .files
            .iter()
            .filter(|_| staged_count == 0)
            .map(|f| f.path.clone())
            .collect();
        let commit_label = if committing {
            loc.pick("正在提交…", "Committing…").to_owned()
        } else if staged_count > 0 {
            format!("{} ({staged_count})", loc.pick("提交暂存", "Commit staged"))
        } else if dirty_count > 0 {
            format!(
                "{} ({dirty_count})",
                loc.pick("全部暂存并提交", "Stage all and commit")
            )
        } else {
            loc.pick("提交", "Commit").to_owned()
        };

        // ── 1. Top Commit Composer Box (with ✨ AI Commit Writer) ───────────
        let ws_ai_msg = ws.to_path_buf();
        let commit_card = div()
            .w_full()
            .pb(px(12.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.git_commit_input.clone()),
            )
            .child(
                crate::ui_motion::icon_button(
                    "git-ai-commit-msg",
                    ProIcon::Sparkles,
                    loc.pick("根据当前改动自动生成提交说明", "Generate commit message from diff"),
                    s,
                )
                .disabled(dirty_count == 0 || snap.is_demo || self.generating_commits.contains_key(&ws_ai_msg))
                .on_press(cx, move |this, _, cx| {
                    let draft = this.git_commit_input.read(cx).value(cx).to_string();
                    this.generating_commits.insert(ws_ai_msg.clone(), draft);
                    cx.notify();
                    this.bridge.send(KarCommand::GenerateAiCommitMessage {
                        workspace: ws_ai_msg.clone(),
                        style: this.prefs.commit_writing_style,
                        custom_instructions: this.prefs.commit_custom_instructions.clone(),
                    });
                }),
            )
            .child(
                primary_button("git-commit-submit", commit_label, s)
                    .h(px(32.))
                    .px(px(12.))
                    .disabled(
                        dirty_count == 0
                            || committing
                            || snap.is_demo
                            || self.git_commit_input.read(cx).value(cx).trim().is_empty(),
                    )
                    .on_press(cx, move |this, _, cx| {
                        let msg = this.git_commit_input.read(cx).value(cx).trim().to_owned();
                        if msg.is_empty() {
                            this.notify_warning("请先输入提交说明（例如 feat: ...）", cx);
                            return;
                        }
                        if !this.committing_workspaces.insert(ws_commit.clone()) {
                            return;
                        }
                        cx.notify();
                        this.bridge.send(KarCommand::GitCommit {
                            stage_paths: stage_paths.clone(),
                            workspace: ws_commit.clone(),
                            message: msg,
                        });
                    }),
            );

        if snap.files.is_empty() {
            return div()
                .w_full()
                .pt(px(56.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .text_size(px(FS_META))
                .text_color(s.muted)
                .child(
                    self.ui_locale
                        .pick("工作树干净，没有未提交更改", "No uncommitted changes"),
                )
                .child(
                    text_button(
                        "git-jump-graph",
                        self.ui_locale.pick("查看提交历史", "View history"),
                        s,
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.git_sub_mode = GitSubMode::Graph;
                        cx.notify();
                    }),
                )
                .into_any_element();
        }

        let staged_files: Vec<GitFileEntry> = snap
            .files
            .iter()
            .filter(|f| f.is_staged())
            .cloned()
            .collect();
        let unstaged_files: Vec<GitFileEntry> = snap
            .files
            .iter()
            .filter(|f| f.has_unstaged())
            .cloned()
            .collect();

        let mixed = !staged_files.is_empty() && !unstaged_files.is_empty();
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(show_commit, |d| d.child(commit_card));

        // ── 2. Staged Files (`已暂存的更改` + Unstage!) ─────────────────────
        if !staged_files.is_empty() {
            let all_staged_paths: Vec<PathBuf> =
                staged_files.iter().map(|f| f.path.clone()).collect();
            let ws_unstage_all = ws.to_path_buf();
            let mut st_box = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(1.))
                .when(mixed, |rows| {
                    rows.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(FS_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(self.ui_locale.pick("已暂存", "Staged changes")),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .rounded(px(R_PILL))
                                            .bg(s.soft)
                                            .font_features(tnum_features())
                                            .text_size(px(FS_TAG))
                                            .text_color(s.muted)
                                            .child(format!("{}", staged_files.len())),
                                    ),
                            )
                            .child(
                                text_button(
                                    "git-unstage-all",
                                    self.ui_locale.pick("全部取消暂存", "Unstage all"),
                                    s,
                                )
                                .disabled(snap.is_demo)
                                .on_press(cx, move |this, _, _| {
                                    this.bridge.send(KarCommand::GitUnstagePaths {
                                        workspace: ws_unstage_all.clone(),
                                        paths: all_staged_paths.clone(),
                                    });
                                }),
                            ),
                    )
                });

            for (ix, file) in staged_files.iter().take(self.git_staged_limit).enumerate() {
                st_box =
                    st_box.child(self.render_git_file_row(file, ix, true, ws, snap.is_demo, s, cx));
            }
            if staged_files.len() > self.git_staged_limit {
                let next = (staged_files.len() - self.git_staged_limit).min(32);
                st_box = st_box.child(
                    soft_button("more-git_staged_limit", format!("再显示 {next} 个文件"), s)
                        .on_press(cx, |this, _, cx| {
                            this.git_staged_limit += 32;
                            cx.notify();
                        }),
                );
            }
            col = col.child(st_box);
        }

        // ── 3. Unstaged / Untracked Files (`未暂存的更改` + Stage!) ─────────
        if !unstaged_files.is_empty() {
            let ws_stage_all = ws.to_path_buf();
            let mut un_box = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(1.))
                .when(mixed, |rows| {
                    rows.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(FS_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(self.ui_locale.pick("工作树", "Working tree")),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .rounded(px(R_PILL))
                                            .bg(s.soft)
                                            .font_features(tnum_features())
                                            .text_size(px(FS_TAG))
                                            .text_color(s.muted)
                                            .child(format!("{}", unstaged_files.len())),
                                    ),
                            )
                            .child(
                                text_button(
                                    "git-stage-all-btn",
                                    self.ui_locale.pick("全部暂存", "Stage all"),
                                    s,
                                )
                                .disabled(snap.is_demo)
                                .child(pro_icon(ProIcon::Plus, 10., s.ink))
                                .on_press(cx, move |this, _, _| {
                                    this.bridge.send(KarCommand::GitStageAll {
                                        workspace: ws_stage_all.clone(),
                                    });
                                }),
                            ),
                    )
                });

            for (ix, file) in unstaged_files
                .iter()
                .take(self.git_unstaged_limit)
                .enumerate()
            {
                un_box = un_box.child(self.render_git_file_row(
                    file,
                    staged_files.len() + ix,
                    false,
                    ws,
                    snap.is_demo,
                    s,
                    cx,
                ));
            }
            if unstaged_files.len() > self.git_unstaged_limit {
                let next = (unstaged_files.len() - self.git_unstaged_limit).min(32);
                un_box = un_box.child(
                    soft_button(
                        "more-git_unstaged_limit",
                        format!("再显示 {next} 个文件"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| {
                        this.git_unstaged_limit += 32;
                        cx.notify();
                    }),
                );
            }
            col = col.child(un_box);
        }

        col.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_git_file_row(
        &mut self,
        f: &GitFileEntry,
        ix: usize,
        staged: bool,
        ws: &Path,
        is_demo: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let badge = if staged {
            f.index_status
        } else {
            f.worktree_status
        };
        let badge_color = match badge {
            'A' | '?' => s.pro.green_ink,
            'D' => s.pro.red_ink,
            _ => s.pro.amber_ink,
        };
        let file_name = f
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| f.path.display().to_string());
        let folder = f
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_string_lossy().into_owned());
        let file_key = (f.path.clone(), staged);
        let expanded = self.expanded_git_diff_file.as_ref() == Some(&file_key);
        let rel_toggle = f.path.clone();
        let rel_open = self
            .git_snapshot
            .repo_root
            .as_deref()
            .unwrap_or(ws)
            .join(&f.path)
            .strip_prefix(ws)
            .ok()
            .map(Path::to_path_buf)
            .filter(|_| f.worktree_status != 'D' && !(staged && f.index_status == 'D'));
        let rel_stage = f.path.clone();
        let ws_toggle = ws.to_path_buf();
        let ws_stage = ws.to_path_buf();

        let inline_patch = if expanded {
            let cache_key = format!("inline-diff-{staged}-{}", f.path.display());
            if let Some(hunks_data) = self.inline_git_diffs.get(&file_key).cloned() {
                if hunks_data.is_empty() {
                    Some(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child("无可显示的文本行差异（可能为二进制文件或仅权限变更）。")
                            .into_any_element(),
                    )
                } else if self.prefs.diff_layout == crate::prefs::DiffLayoutMode::Split {
                    Some(render_split_diff_hunks(&hunks_data, s, cx).into_any_element())
                } else {
                    let pr = self
                        .patch_review_cache
                        .get_mut()
                        .entry(cache_key)
                        .or_insert_with(|| {
                            let hunks = hunks_data
                                .iter()
                                .map(|h| Hunk {
                                    line: h.start_line,
                                    before: h.before.clone(),
                                    after: h.after.clone(),
                                    decision: Decision::Pending,
                                })
                                .collect();
                            cx.new(|cx| {
                                PatchReview::new(
                                    format!("inline-pr-{}", f.path.display()),
                                    f.path.display().to_string(),
                                    hunks,
                                    cx,
                                )
                                .read_only(mono_font(cx))
                            })
                        })
                        .clone();
                    Some(div().pt(px(6.)).w_full().child(pr).into_any_element())
                }
            } else {
                Some(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child("正在读取差异块…")
                        .into_any_element(),
                )
            }
        } else {
            None
        };

        div()
            .w_full()
            .rounded(px(5.))
            .when(expanded, |d| d.border_1().border_color(s.line_soft))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(28.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        Tactile::ghost(("git-file-expand", ix), s)
                            .flex_1()
                            .min_w_0()
                            .h(px(26.))
                            .px(px(4.))
                            .gap(px(6.))
                            .tip("展开或收起文件差异")
                            .child(pro_icon(
                                if expanded {
                                    ProIcon::ChevronDown
                                } else {
                                    ProIcon::ChevronRight
                                },
                                10.,
                                s.faint,
                            ))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(badge_color)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(mono_font(cx))
                                    .text_size(px(FS_TAG))
                                    .line_height(px(12.))
                                    .text_color(badge_color)
                                    .child(match badge {
                                        'A' | '?' => "+",
                                        'D' => "−",
                                        'R' => "R",
                                        _ => "~",
                                    }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_CONTROL))
                                    .text_color(s.ink)
                                    .child(file_name),
                            )
                            .when_some(folder, |d, folder| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(FS_META))
                                        .text_color(s.faint)
                                        .child(folder),
                                )
                            })
                            .on_press(cx, move |this, _, cx| {
                                if this.expanded_git_diff_file.as_ref() == Some(&file_key) {
                                    this.expanded_git_diff_file = None;
                                } else {
                                    this.expanded_git_diff_file = Some(file_key.clone());
                                    if !this.inline_git_diffs.contains_key(&file_key) {
                                        this.bridge.send(KarCommand::LoadGitFileDiff {
                                            staged,
                                            workspace: ws_toggle.clone(),
                                            rel_path: rel_toggle.clone(),
                                            is_demo,
                                        });
                                    }
                                }
                                cx.notify();
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(
                                (f.added_lines != 0 || f.deleted_lines != 0)
                                    && !(f.is_staged() && f.has_unstaged()),
                                |d| {
                                    d.child(
                                        div()
                                            .font_family(mono_font(cx))
                                            .font_features(tnum_features())
                                            .text_size(px(FS_TAG))
                                            .text_color(s.pro.green_ink)
                                            .child(format!("+{}", f.added_lines)),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono_font(cx))
                                            .font_features(tnum_features())
                                            .text_size(px(FS_TAG))
                                            .text_color(s.pro.red_ink)
                                            .child(format!("−{}", f.deleted_lines)),
                                    )
                                },
                            )
                            .child(
                                Tactile::ghost(("git-file-tab-open", ix), s)
                                    .size(px(24.))
                                    .radius(R_SM)
                                    .justify_center()
                                    .disabled(rel_open.is_none())
                                    .tip("在新标签页打开文件")
                                    .child(pro_icon(ProIcon::ExternalArrow, 11., s.muted))
                                    .on_press(cx, move |this, _, cx| {
                                        if let Some(path) = rel_open.clone() {
                                            this.open_workspace_code_tab(path, cx);
                                        }
                                    }),
                            )
                            .child(if staged {
                                Tactile::ghost(("git-unstage-one", ix), s)
                                    .size(px(24.))
                                    .radius(R_SM)
                                    .justify_center()
                                    .tip(self.ui_locale.pick("取消暂存此文件", "Unstage file"))
                                    .child(pro_icon(ProIcon::Minus, 13., s.muted))
                                    .disabled(is_demo)
                                    .on_press(cx, move |this, _, _| {
                                        this.bridge.send(KarCommand::GitUnstagePaths {
                                            workspace: ws_stage.clone(),
                                            paths: vec![rel_stage.clone()],
                                        });
                                    })
                            } else {
                                Tactile::ghost(("git-stage-one", ix), s)
                                    .size(px(24.))
                                    .radius(R_SM)
                                    .justify_center()
                                    .tip(self.ui_locale.pick("暂存此文件", "Stage file"))
                                    .child(pro_icon(ProIcon::Plus, 13., s.muted))
                                    .disabled(is_demo)
                                    .on_press(cx, move |this, _, _| {
                                        this.bridge.send(KarCommand::GitStagePaths {
                                            workspace: ws_stage.clone(),
                                            paths: vec![rel_stage.clone()],
                                        });
                                    })
                            }),
                    ),
            )
            .when_some(inline_patch, |d, patch| d.child(patch))
    }

    #[cfg(test)]
    pub(crate) fn refresh_commit_graph(&mut self, cx: &mut Context<Self>) {
        let ws = self.effective_workspace_dir();
        self.commit_graph = crate::ide_git_merge::load_commit_graph(&ws, 80);
        self.commit_graph_workspace = Some(ws);
        self.commit_graph_loading = false;
        cx.notify();
    }

    pub(crate) fn refresh_commit_graph_async(&mut self, cx: &mut Context<Self>) {
        let ws = self.effective_workspace_dir();
        self.commit_graph_workspace = Some(ws.clone());
        self.commit_graph_loading = true;
        cx.notify();
        self.commit_graph_task = Some(cx.spawn(async move |this, cx| {
            let ws_bg = ws.clone();
            let rows = cx
                .background_spawn(async move {
                    crate::ide_git_merge::load_commit_graph(&ws_bg, 80)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if wb.commit_graph_workspace.as_deref() == Some(ws.as_path()) {
                    wb.commit_graph = rows;
                    wb.commit_graph_loading = false;
                    cx.notify();
                }
            });
        }));
    }

    fn render_git_graph_section(
        &mut self,
        snap: &GitWorkspaceSnapshot,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let ws = self.effective_workspace_dir();
        if !snap.is_demo && self.commit_graph_workspace.as_deref() != Some(ws.as_path()) {
            self.refresh_commit_graph_async(cx);
        }

        let lane_palette: [Hsla; 6] = [
            rgb(0x61AFEF).into(),
            rgb(0x98C379).into(),
            rgb(0xC678DD).into(),
            rgb(0xE5C07B).into(),
            rgb(0x56B6C2).into(),
            rgb(0xE06C75).into(),
        ];

        let graph_rows = self.commit_graph.clone();
        let has_graph = !graph_rows.is_empty();

        let mut commits_card = frosted_card(s)
            .w_full()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .pb(px(4.))
                    .flex()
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
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick(
                                        "多分支拓扑提交图 (Commit Graph)",
                                        "Topological Commit Graph",
                                    )),
                            )
                            .when(self.commit_graph_loading, |d| {
                                d.child(
                                    div()
                                        .text_size(px(FS_TAG))
                                        .text_color(s.primary)
                                        .child(loc.pick("正在后台加载…", "Loading…")),
                                )
                            })
                            .when(has_graph && !self.commit_graph_loading, |d| {
                                d.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(R_PILL))
                                        .bg(s.soft)
                                        .text_size(px(FS_TAG))
                                        .text_color(s.muted)
                                        .child(format!("{} commits", graph_rows.len())),
                                )
                            }),
                    )
                    .child(
                        crate::ui_motion::soft_button_sm(
                            "git-graph-refresh",
                            loc.pick("刷新提交图", "Refresh Graph"),
                            s,
                        )
                        .disabled(self.commit_graph_loading)
                        .on_press(cx, |this, _, cx| this.refresh_commit_graph_async(cx)),
                    ),
            );

        if !has_graph && snap.commits.is_empty() {
            return crate::ui_primitives::pane_empty(
                render_git_branch_icon(20., s.muted),
                loc.pick("还没有提交", "No commits yet"),
                loc.pick(
                    "提交暂存的更改后，可以在这里查看多分支拓扑提交图。",
                    "Commit your staged changes to view the topological commit graph.",
                ),
                s,
            )
            .into_any_element();
        }

        if has_graph {
            let max_lanes = graph_rows
                .iter()
                .map(|r| r.lane_count.max(r.lane + 1))
                .max()
                .unwrap_or(1)
                .clamp(1, 8);
            let rail_w = (max_lanes as f32 * 14.0 + 10.0).max(24.0);

            for (idx, row) in graph_rows.iter().enumerate() {
                let active_lane = row.lane.min(max_lanes - 1);
                let lane_count = row.lane_count.max(active_lane + 1).min(max_lanes);
                let node_color = lane_palette[active_lane % lane_palette.len()];
                let is_merge = row.is_merge;
                let has_head = row.refs.iter().any(|r| r.contains("HEAD"));

                let mut graph_cell = div()
                    .relative()
                    .w(px(rail_w))
                    .h(px(28.))
                    .flex_none();

                // Draw vertical lane rails for all active lanes in this row.
                for l in 0..lane_count {
                    let rail_x = 8.0 + l as f32 * 14.0;
                    let rail_col = lane_palette[l % lane_palette.len()];
                    graph_cell = graph_cell.child(
                        div()
                            .absolute()
                            .left(px(rail_x))
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(rail_col.opacity(if l == active_lane { 0.85 } else { 0.38 })),
                    );
                }
                // Merge connector bar to adjacent lane when commit has 2+ parents.
                if is_merge && active_lane + 1 < max_lanes {
                    let conn_x = 9.0 + active_lane as f32 * 14.0;
                    graph_cell = graph_cell.child(
                        div()
                            .absolute()
                            .left(px(conn_x))
                            .top(px(13.))
                            .w(px(14.))
                            .h(px(2.))
                            .bg(node_color.opacity(0.75)),
                    );
                }
                // Commit node dot (hollow ring for merge commits, solid pill for HEAD/regular).
                let dot_x = 4.0 + active_lane as f32 * 14.0;
                graph_cell = graph_cell.child(
                    div()
                        .absolute()
                        .left(px(dot_x))
                        .top(px(9.))
                        .size(px(10.))
                        .rounded_full()
                        .border_2()
                        .border_color(node_color)
                        .bg(if is_merge { s.card } else { node_color }),
                );

                let mut refs_row = div().flex().items_center().gap(px(4.)).flex_none();
                for (r_ix, rf) in row.refs.iter().take(4).enumerate() {
                    let is_tag = rf.starts_with("tag:");
                    let is_head_ref = rf.contains("HEAD");
                    let badge_bg = if is_head_ref {
                        s.primary.opacity(0.22)
                    } else if is_tag {
                        s.pro.amber_soft
                    } else {
                        node_color.opacity(0.18)
                    };
                    let badge_fg = if is_head_ref {
                        s.primary
                    } else if is_tag {
                        s.pro.amber_ink
                    } else {
                        node_color
                    };
                    refs_row = refs_row.child(
                        div()
                            .id(("git-graph-ref", idx * 8 + r_ix))
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(badge_fg.opacity(0.4))
                            .bg(badge_bg)
                            .font_family(mono_font(cx))
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(badge_fg)
                            .child(rf.clone()),
                    );
                }

                let full_hash = row.hash.clone();
                commits_card = commits_card.child(
                    div()
                        .id(("git-graph-row", idx))
                        .h(px(28.))
                        .px(px(4.))
                        .rounded(px(4.))
                        .border_t_1()
                        .border_color(s.line_soft.opacity(0.6))
                        .when(has_head, |d| d.bg(s.primary.opacity(0.06)))
                        .hover(|h| h.bg(s.soft.opacity(0.7)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |wb, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(full_hash.clone()));
                                wb.notify_toast(
                                    format!(
                                        "{}: {}",
                                        wb.ui_locale.pick("已复制提交哈希", "Copied commit hash"),
                                        &full_hash[..full_hash.len().min(10)]
                                    ),
                                    cx,
                                );
                            }),
                        )
                        .child(graph_cell)
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(R_SM))
                                .bg(s.soft)
                                .font_family(mono_font(cx))
                                .text_size(px(FS_TAG))
                                .text_color(node_color)
                                .child(row.short_hash.clone()),
                        )
                        .when(!row.refs.is_empty(), |r| r.child(refs_row))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(FS_META))
                                .when(has_head, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .text_color(s.ink)
                                .child(row.subject.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(FS_TAG))
                                .text_color(s.faint)
                                .child(format!("{} · {}", row.author, row.relative_time)),
                        ),
                );
            }
        } else {
            for c in &snap.commits {
                commits_card = commits_card.child(
                    div()
                        .py(px(5.))
                        .border_t_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(R_SM))
                                        .bg(s.soft)
                                        .font_family(mono_font(cx))
                                        .text_size(px(FS_TAG))
                                        .text_color(s.muted)
                                        .child(c.hash.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(FS_META))
                                        .text_color(s.ink)
                                        .child(c.message.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(FS_TAG))
                                .text_color(s.faint)
                                .child(format!("{} · {}", c.author, c.date)),
                        ),
                );
            }
        }

        if !snap.is_demo {
            return commits_card.into_any_element();
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                frosted_card(s)
                    .w_full()
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(FS_SECTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child("分支演进与合并策略预览（KUI BranchGraph）"),
                            )
                            .child(
                                div()
                                    .text_size(px(FS_META))
                                    .line_height(px(LH_META))
                                    .text_color(s.muted)
                                    .child("切换「合并前 / 合并 / 变基 / 压缩」可实时观察提交拓扑重排动画。"),
                            ),
                    )
                    .when_some(self.git_branch_graph.clone(), |d, g| d.child(g)),
            )
            .child(commits_card)
            .into_any_element()
    }

    pub(crate) fn render_workspace_code_tab_body(
        &mut self,
        rel_path: &PathBuf,
        pane_width: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_workspace_code_tab_body_in_pane(rel_path, pane_width, 0, None, s, window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_workspace_code_tab_body_in_pane(
        &mut self,
        rel_path: &PathBuf,
        pane_width: f32,
        pane_slot: usize,
        editor_override: Option<Entity<gpui_kit::component::input::EditorState>>,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_source_editor_prefs(rel_path, window, cx);
        let Some(preview) = self.open_code_tabs.get(rel_path) else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(FS_UI))
                .text_color(s.muted)
                .child("正在加载工作区文件…")
                .into_any_element();
        };

        let editor = editor_override.or_else(|| self.source_editor(rel_path));
        let show_diff = self.source_shows_diff(rel_path);
        let dirty = self.source_is_dirty(rel_path);
        let saving = self.source_is_saving(rel_path);
        let save_error = self.source_error(rel_path).map(str::to_owned);
        let language_server = self.language_button(rel_path).filter(|_| editor.is_some());
        let can_format = editor.is_some() && !show_diff && pane_width >= 440.
            && self.ide_format_available(rel_path);
        let key = preview.rel_path.to_string_lossy().into_owned();
        let has_diff_hunks = !preview.diff_hunks.is_empty();
        let code_entity = editor.is_none().then(|| {
            self.code_block_cache
                .entry(key.clone())
                .or_insert_with(|| cx.new(|_| CodeBlock::source_only(preview.content.clone())))
                .clone()
        });

        let patch_entity = if has_diff_hunks && (show_diff || editor.is_none()) {
            Some(
                self.patch_review_cache
                    .get_mut()
                    .entry(format!("tab-patch-{key}"))
                    .or_insert_with(|| {
                        let hunks = preview
                            .diff_hunks
                            .iter()
                            .map(|h| Hunk {
                                line: h.start_line,
                                before: h.before.clone(),
                                after: h.after.clone(),
                                decision: Decision::Pending,
                            })
                            .collect();
                        cx.new(|cx| {
                            PatchReview::new(
                                format!("patch-{}", preview.rel_path.display()),
                                preview.rel_path.display().to_string(),
                                hunks,
                                cx,
                            )
                            .read_only(mono_font(cx))
                            .within_file_preview()
                        })
                    })
                    .clone(),
            )
        } else {
            None
        };

        let file_to_pin = rel_path.clone();
        let is_web_previewable = rel_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm" | "svg"));
        let preview_rel_arg = rel_path.display().to_string();
        let loc = self.ui_locale;
        let pin_label = loc.pick("引用到对话", "Add to chat");
        let copy_label = loc.pick("复制文件内容", "Copy file contents");
        let copy = if let Some(editor) = editor.clone() {
            Tactile::ghost(("copy-editor-source", pane_slot), s)
                .size(px(28.))
                .justify_center()
                .aria(copy_label)
                .tip(copy_label)
                .child(pro_icon(ProIcon::Copy, ICON_SM, s.muted))
                .on_press(cx, move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(editor.read(cx).value().to_string()));
                    this.notify_toast(loc.pick("已复制文件内容", "Copied file contents"), cx);
                })
                .into_any_element()
        } else {
            let source_text = code_entity
                .as_ref()
                .map(|e| e.read(cx).source())
                .unwrap_or_default();
            copy_text_button(
                format!("file-preview-copy-{pane_slot}-{key}"), copy_label, source_text, window, cx,
            ).into_any_element()
        };
        let save_path = rel_path.clone();
        let reload_path = rel_path.clone();
        let diff_path = rel_path.clone();
        let save_label = if saving { loc.pick("保存中…", "Saving…") } else { loc.pick("保存", "Save") };
        let diff_label = if show_diff { loc.pick("返回编辑", "Return to editor") } else { loc.pick("查看 Git 差异", "Show Git diff") };
        let reload_label = loc.pick("从磁盘重载", "Reload from disk");
        let bp_hint = self.prefs.ide_keymap.hint(crate::ide_keymap::IdeAction::DebugToggleBreakpoint);
        let fmt_hint = self.prefs.ide_keymap.hint(crate::ide_keymap::IdeAction::FormatCode);
        let active_cursor_line = editor
            .as_ref()
            .map(|ed| ed.read(cx).cursor_position().line as usize)
            .unwrap_or(0);
        let enclosing_symbols = if self.ide_active() {
            self.workspace_index
                .enclosing_symbols(&preview.rel_path, active_cursor_line)
        } else {
            Vec::new()
        };
        let path_segments: Vec<String> = preview
            .rel_path
            .iter()
            .map(|seg| seg.to_string_lossy().into_owned())
            .collect();
        let breadcrumb = if self.ide_active() && !path_segments.is_empty() {
            let last_idx = path_segments.len().saturating_sub(1);
            let mut row = div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(4.));
            for (ix, seg) in path_segments.into_iter().enumerate() {
                if ix > 0 {
                    row = row.child(pro_icon(ProIcon::ChevronRight, 10., s.faint));
                }
                let is_last = ix == last_idx && enclosing_symbols.is_empty();
                row = row.child(
                    div()
                        .when(is_last, |d| d.min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(s.ink))
                        .when(!is_last, |d| d.flex_none().text_color(s.muted))
                        .text_size(px(FS_META))
                        .child(seg),
                );
            }
            let sym_list: Vec<_> = enclosing_symbols.into_iter().take(2).collect();
            let sym_last = sym_list.len().saturating_sub(1);
            for (sym_ix, sym) in sym_list.into_iter().enumerate() {
                let sym_path = sym.rel_path.clone();
                let sym_line = sym.line;
                let sym_col = sym.column;
                let is_last_sym = sym_ix == sym_last;
                row = row
                    .child(pro_icon(ProIcon::ChevronRight, 10., s.faint))
                    .child(
                        div()
                            .id(("kde-crumb-sym", pane_slot * 16 + sym_ix))
                            .when(is_last_sym, |d| d.min_w_0())
                            .when(!is_last_sym, |d| d.flex_none())
                            .cursor_pointer()
                            .px(px(4.))
                            .rounded(px(3.))
                            .hover(|h| h.bg(s.soft))
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |wb, _, window, cx| {
                                    wb.focus_ide_split_slot(pane_slot, cx);
                                    wb.open_source_at(
                                        crate::workbench::SourceLocation {
                                            path: sym_path.clone(),
                                            line: sym_line,
                                            column: sym_col,
                                            utf16_column: false,
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(10.))
                                    .text_color(s.pro.accent_info)
                                    .child(sym.kind.short_badge()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(sym.name),
                            ),
                    );
            }
            row.into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(mono_font(cx))
                .text_size(px(FS_META))
                .text_color(s.ink)
                .child(preview.rel_path.display().to_string())
                .into_any_element()
        };
        let subbar = div()
            .h(px(if self.ide_active() { 27. } else { 32. }))
            .px(px(12.))
            .border_b_1()
            .border_color(s.line_soft)
            .when(self.ide_active(), |bar| bar.bg(s.surface))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .max_w(relative(0.32))
                            .truncate()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(s.soft)
                            .font_family(mono_font(cx))
                            .text_size(px(FS_TAG))
                            .text_color(s.text)
                            .child(preview.language.clone()),
                    )
                    .child(breadcrumb)
                    .when(pane_width >= 680., |row| row.child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .font_features(tnum_features())
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(if editor.is_some() {
                                if dirty { loc.pick("未保存", "Unsaved") } else { "UTF-8" }
                            } else if preview.truncated {
                                loc.pick("部分预览", "Partial preview")
                            } else {
                                loc.pick("只读预览", "Read-only preview")
                            }),
                    )),
            )
            .when(is_web_previewable && !self.ide_active(), |bar| {
                bar.child(
                    crate::ui_motion::soft_button_sm(
                        "code-preview-in-browser",
                        loc.pick("浏览器预览", "Preview"),
                        s,
                    )
                    .child(pro_icon(ProIcon::Globe, 12., s.pro.accent_info))
                    .on_press(cx, move |wb, win, cx| {
                        wb.open_url_in_browser(&preview_rel_arg, false, win, cx);
                    }),
                )
            })
            .when(editor.is_some(), |bar| {
                let bp_tip = format!(
                    "{} · {bp_hint}",
                    loc.pick("切换当前行断点", "Toggle breakpoint on current line")
                );
                let fmt_tip = format!("{} · {fmt_hint}", loc.pick("格式化文档", "Format document"));
                let in_ide = self.ide_active();
                bar.when(!in_ide, |bar| {
                    bar.child(
                        crate::ui_motion::soft_button_sm("save-workspace-source", save_label, s)
                            .disabled(!dirty || saving)
                            .on_press(cx, move |wb, _, cx| wb.save_workspace_source(&save_path, cx)),
                    )
                })
                .when(in_ide, |bar| {
                    let qf_hint = self.prefs.ide_keymap.hint(crate::ide_keymap::IdeAction::QuickFix);
                    let qf_tip = format!("{} · {qf_hint}", loc.pick("快速修复与重构", "Quick Fix & Refactor"));
                    let minimap_on = self.prefs.ide_minimap;
                    let minimap_tip = if minimap_on {
                        loc.pick("隐藏代码微缩图", "Hide Minimap")
                    } else {
                        loc.pick("显示代码微缩图", "Show Minimap")
                    };
                    bar.child(
                        Tactile::ghost(("editor-quick-fix", pane_slot), s)
                            .size(px(24.))
                            .flex_none()
                            .justify_center()
                            .aria(qf_tip.clone())
                            .tip(qf_tip)
                            .child(pro_icon(ProIcon::Sparkles, 13., s.pro.amber_ink))
                            .on_press(cx, move |wb, window, cx| {
                                wb.focus_ide_split_slot(pane_slot, cx);
                                wb.trigger_code_actions_active_source(window, cx);
                            }),
                    )
                    .child(
                        Tactile::ghost(("editor-inline-find", pane_slot), s)
                            .size(px(24.))
                            .flex_none()
                            .justify_center()
                            .aria(loc.pick("在当前文件中查找 · ⌘F", "Find in file · ⌘F"))
                            .tip(loc.pick("在当前文件中查找 · ⌘F", "Find in file · ⌘F"))
                            .child(pro_icon(ProIcon::Search, 13., s.muted))
                            .on_press(cx, move |wb, window, cx| {
                                wb.focus_ide_split_slot(pane_slot, cx);
                                wb.dispatch_editor_find(window, cx);
                            }),
                    )
                    .child(
                        Tactile::ghost(("editor-toggle-minimap", pane_slot), s)
                            .size(px(24.))
                            .flex_none()
                            .justify_center()
                            .aria(minimap_tip)
                            .tip(minimap_tip)
                            .child(pro_icon(
                                ProIcon::Grid,
                                13.,
                                if minimap_on { s.pro.accent_info } else { s.muted },
                            ))
                            .on_press(cx, |wb, _, cx| {
                                wb.prefs.ide_minimap = !wb.prefs.ide_minimap;
                                wb.save_prefs();
                                cx.notify();
                            }),
                    )
                })
                .child(
                    Tactile::ghost(("toggle-source-breakpoint", pane_slot), s)
                        .size(px(24.))
                        .flex_none()
                        .justify_center()
                        .aria(bp_tip.clone())
                        .tip(bp_tip)
                        .child(div().size(px(8.)).rounded_full().bg(s.pro.red_ink))
                        .on_press(cx, move |wb, _, cx| {
                            wb.focus_ide_split_slot(pane_slot, cx);
                            wb.toggle_source_breakpoint(cx);
                        }),
                )
                .when_some(language_server, |bar, (label, busy, language)| {
                    let is_ready = self
                        .language_document(&(self.effective_workspace_dir(), rel_path.clone()))
                        .is_some();
                    bar.child(
                        Tactile::ghost(("workspace-language-server", pane_slot), s)
                            .size(px(24.))
                            .flex_none()
                            .justify_center()
                            .aria(label.clone())
                            .tip(label)
                            .disabled(busy)
                            .child(pro_icon(
                                ProIcon::Bolt,
                                ICON_SM,
                                if is_ready { s.pro.green_ink } else { s.muted },
                            ))
                            .on_press(cx, move |wb, _, cx| wb.toggle_language(language, cx)),
                    )
                })
                .when(can_format && !in_ide, |bar| {
                    bar.child(Tactile::ghost(("format-workspace-source", pane_slot), s)
                        .size(px(24.)).flex_none().justify_center().aria(fmt_tip.clone()).tip(fmt_tip).disabled(saving)
                        .child(pro_icon(ProIcon::Code, ICON_SM, s.muted))
                        .on_press(cx, |wb, window, cx| wb.format_ide_source(window, cx)))
                })
                .child(
                    Tactile::ghost(("reload-workspace-source", pane_slot), s)
                        .size(px(28.))
                        .justify_center()
                        .aria(reload_label)
                        .tip(reload_label)
                        .disabled(saving)
                        .child(pro_icon(ProIcon::Refresh, ICON_SM, s.muted))
                        .on_press(cx, move |wb, window, cx| wb.reload_workspace_source(&reload_path, window, cx)),
                )
                .when(has_diff_hunks || show_diff, |bar| bar.child(
                    Tactile::ghost(("toggle-workspace-source-diff", pane_slot), s)
                        .size(px(28.))
                        .justify_center()
                        .aria(diff_label)
                        .tip(diff_label)
                        .child(pro_icon(if show_diff { ProIcon::Code } else { ProIcon::GitBranch }, ICON_SM, s.muted))
                        .on_press(cx, move |wb, _, cx| wb.toggle_source_diff(&diff_path, cx)),
                ))
            })
            .child(copy)
            .when(!self.ide_active(), |bar| bar.child(
                Tactile::ghost("code-pin-to-chat", s)
                    .flex_none()
                    .h(px(28.))
                    .map(|d| if pane_width >= 390. { d.px(px(6.)) } else { d.w(px(28.)) })
                    .justify_center()
                    .aria(pin_label)
                    .when(pane_width < 390., |d| d.tip(pin_label))
                    .gap(px(5.))
                    .text_size(px(FS_META))
                    .text_color(s.ink)
                    .child(pro_icon(ProIcon::Pin, ICON_SM, s.muted))
                    .when(pane_width >= 390., |d| d.child(pin_label))
                    .on_press(cx, move |this, win, cx| {
                        if let Some(mut preview) = this.open_code_tabs.get(&file_to_pin).cloned() {
                            if let Some(editor) = this.source_editor(&file_to_pin) {
                                preview.content = editor.read(cx).value().to_string();
                                preview.total_lines = preview.content.lines().count().max(1);
                            }
                            this.pin_code_file_to_composer(&preview, win, cx);
                        }
                    }),
            ));

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(subbar)
            .when(editor.is_none(), |pane| pane.child(
                div().px(px(12.)).py(px(6.)).text_size(px(FS_META)).text_color(s.muted)
                    .child(if preview.truncated {
                        loc.pick("文件过大，仅显示开头。", "This file is large. Showing its beginning.")
                    } else {
                        loc.pick("只读预览。源码编辑支持 UTF-8 文件。", "Read-only preview. Source editing supports UTF-8 files.")
                    }),
            ))
            .when_some(save_error, |pane, error| pane.child(
                div().px(px(12.)).py(px(6.)).text_size(px(FS_META))
                    .text_color(s.pro.red_ink).bg(s.pro.red_soft)
                    .child(format!("{} {error}", loc.pick("保存失败。", "Save failed."))),
            ))
            .child(match editor {
                Some(editor) if !show_diff => {
                    let cached_slot = window.use_keyed_state(
                        SharedString::from(format!("kwrok-cached-source-editor-{pane_slot}")),
                        cx,
                        |_, cx| {
                            let label: SharedString = key.clone().into();
                            cx.new(|cx| CachedCodeEditor::new(editor.clone(), label, cx))
                        },
                    );
                    let editor_view = cached_slot.read(cx).clone();
                    if editor_view.read(cx).needs_sync(&editor, &key) {
                        let label: SharedString = key.clone().into();
                        editor_view.update(cx, |view, cx| view.sync(editor.clone(), label, cx));
                    }

                    let show_minimap = self.ide_active() && self.prefs.ide_minimap && pane_width >= 520.;
                    let minimap_el = show_minimap.then(|| {
                        let minimap_slot = window.use_keyed_state(
                            SharedString::from(format!("kwrok-cached-minimap-{pane_slot}")),
                            cx,
                            |_, cx| cx.new(|cx| CodeMinimap::new(editor.clone(), cx)),
                        );
                        let minimap_view = minimap_slot.read(cx).clone();
                        minimap_view.update(cx, |m, cx| m.sync(editor.clone(), cx));
                        minimap_view.cached(div().w(px(72.)).h_full().style().clone())
                    });

                    // Inline virtual-text Inlay Hints anchored cleanly right beside each visible line's code.
                    let source_key = (self.effective_workspace_dir(), rel_path.clone());
                    let inlay_overlay = if self.ide_active() && self.prefs.ide_inlay_hints {
                        self.inlay_hints.get(&source_key).and_then(|hints| {
                            if hints.is_empty() {
                                return None;
                            }
                            let font_px = self.prefs.code_font_size.clamp(11., 22.);
                            let char_w = font_px * 0.61;
                            let gutter_px = 58.0;
                            let right_margin = if show_minimap { 84.0 } else { 18.0 };
                            let max_x = (pane_width - right_margin - 120.0).max(gutter_px + 40.0);
                            let (vis_range, lh, line_widths) = editor.read_with(cx, |ed, _| {
                                use gpui_kit::component::input::RopeExt as _;
                                let rope = ed.text();
                                let vis = ed.visible_row_range().unwrap_or(0..60);
                                let total = rope.lines_len();
                                let mut widths: std::collections::HashMap<usize, usize> =
                                    std::collections::HashMap::new();
                                for h in hints {
                                    if h.line >= vis.start && h.line < vis.end && h.line < total {
                                        widths.entry(h.line).or_insert_with(|| {
                                            rope.slice_line(h.line)
                                                .chars()
                                                .take_while(|c| *c != '\r' && *c != '\n')
                                                .count()
                                        });
                                    }
                                }
                                (
                                    vis,
                                    f32::from(ed.line_height().unwrap_or(px(20.))).max(14.0),
                                    widths,
                                )
                            });
                            let mut visible_badges: Vec<(f32, f32, String)> = Vec::new();
                            let mut by_line: std::collections::BTreeMap<usize, Vec<&str>> =
                                std::collections::BTreeMap::new();
                            for h in hints {
                                if h.line >= vis_range.start && h.line < vis_range.end {
                                    by_line.entry(h.line).or_default().push(h.label.as_str());
                                }
                            }
                            for (line, parts) in by_line {
                                let y = (line - vis_range.start) as f32 * lh + 2.0;
                                let cols = line_widths.get(&line).copied().unwrap_or(0) as f32;
                                let x = (gutter_px + cols * char_w + 12.0).min(max_x);
                                visible_badges.push((x, y, parts.join(" · ")));
                            }
                            if visible_badges.is_empty() {
                                return None;
                            }
                            let mut layer = div()
                                .absolute()
                                .inset_0()
                                .overflow_hidden();
                            for (x, y, text) in visible_badges {
                                layer = layer.child(
                                    div()
                                        .absolute()
                                        .left(px(x))
                                        .top(px(y))
                                        .max_w(px(220.))
                                        .truncate()
                                        .px(px(5.))
                                        .py(px(0.5))
                                        .rounded(px(3.))
                                        .bg(s.soft.opacity(0.72))
                                        .font_family(mono_font(cx))
                                        .text_size(px((font_px - 2.0).max(10.0)))
                                        .text_color(s.muted.opacity(0.88))
                                        .child(text),
                                );
                            }
                            Some(layer)
                        })
                    } else {
                        None
                    };

                    // Signature Help floating popover (only in the active pane, clamped inside pane bounds).
                    let active_slot = if self.is_secondary_split_active() {
                        1
                    } else {
                        0
                    };
                    let sig_overlay = self
                        .signature_help
                        .as_ref()
                        .filter(|sh| sh.key == source_key && pane_slot == active_slot)
                        .and_then(|sh| {
                            let sig = sh.current()?;
                            let active_idx = sig
                                .active_parameter
                                .map(|p| p as usize)
                                .or(sh.active_parameter);
                            let total = sh.signatures.len();
                            let current_idx = sh.active_signature + 1;
                            let doc_text = sig.documentation.as_ref().map(|d| match d {
                                lsp_types::Documentation::String(st) => st.clone(),
                                lsp_types::Documentation::MarkupContent(mc) => mc.value.clone(),
                            });
                            let active_param_label = active_idx.and_then(|idx| {
                                sig.parameters.as_ref()?.get(idx).map(|p| match &p.label {
                                    lsp_types::ParameterLabel::Simple(s) => s.clone(),
                                    lsp_types::ParameterLabel::LabelOffsets([a, b]) => {
                                        slice_utf16_offsets(&sig.label, *a as usize, *b as usize)
                                    }
                                })
                            });
                            Some(
                                div()
                                    .id(("kde-signature-help", pane_slot))
                                    .occlude()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                                    .absolute()
                                    .top(px(8.))
                                    .left(px(16.))
                                    .right(px(16.))
                                    .max_w(px(520.))
                                    .overflow_hidden()
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(7.))
                                    .bg(s.surface)
                                    .border_1()
                                    .border_color(s.pro.accent_info.opacity(0.55))
                                    .shadow_md()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(mono_font(cx))
                                                    .text_size(px(12.))
                                                    .text_color(s.ink)
                                                    .child(sig.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .when(total > 1, |row| {
                                                        row.child(
                                                            Tactile::ghost(("sig-prev", pane_slot), s)
                                                                .size(px(18.))
                                                                .justify_center()
                                                                .child(pro_icon(ProIcon::ChevronUp, 11., s.muted))
                                                                .on_press(cx, |wb, _, cx| wb.cycle_signature_help(-1, cx)),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .text_color(s.muted)
                                                                .child(format!("{current_idx}/{total}")),
                                                        )
                                                        .child(
                                                            Tactile::ghost(("sig-next", pane_slot), s)
                                                                .size(px(18.))
                                                                .justify_center()
                                                                .child(pro_icon(ProIcon::ChevronDown, 11., s.muted))
                                                                .on_press(cx, |wb, _, cx| wb.cycle_signature_help(1, cx)),
                                                        )
                                                    })
                                                    .child(
                                                        Tactile::ghost(("sig-close", pane_slot), s)
                                                            .size(px(18.))
                                                            .justify_center()
                                                            .child(pro_icon(ProIcon::Close, 11., s.muted))
                                                            .on_press(cx, |wb, _, cx| wb.dismiss_signature_help(cx)),
                                                    ),
                                            ),
                                    )
                                    .when_some(active_param_label, |col, param| {
                                        col.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(11.))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(3.))
                                                        .bg(s.pro.accent_info.opacity(0.16))
                                                        .text_color(s.pro.accent_info)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(loc.pick("当前参数", "Active param")),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .font_family(mono_font(cx))
                                                        .text_color(s.ink)
                                                        .child(param),
                                                ),
                                        )
                                    })
                                    .when_some(doc_text.filter(|d| !d.trim().is_empty()), |col, doc| {
                                        col.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(s.muted)
                                                .child(doc.chars().take(180).collect::<String>()),
                                        )
                                    }),
                            )
                        });

                    // 3-Way Git Merge Conflict Resolver (zero-allocation cached hunks from SourceDocument).
                    let merge_conflicts_panel = {
                        let hunks = self.source_conflict_hunks(rel_path).to_vec();
                        if hunks.is_empty() && self.resolved_conflict_files.contains(rel_path) {
                            let p_stage = rel_path.clone();
                            let p_dismiss = rel_path.clone();
                            let ws_stage = self.effective_workspace_dir();
                            Some(
                                div()
                                    .w_full()
                                    .flex_none()
                                    .border_b_1()
                                    .border_color(s.pro.green_ink.opacity(0.45))
                                    .bg(s.pro.green_soft.opacity(0.35))
                                    .px(px(10.))
                                    .py(px(5.))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(pro_icon(ProIcon::Check, 13., s.pro.green_ink))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(FS_META))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(s.pro.green_ink)
                                                    .child(loc.pick(
                                                        "所有合并冲突已解决 — 请保存并暂存",
                                                        "All merge conflicts resolved — Save & Stage",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                crate::ui_motion::primary_button_sm(
                                                    ("merge-resolved-save-stage", pane_slot),
                                                    loc.pick("保存并暂存", "Save & Stage"),
                                                    s,
                                                )
                                                .on_press(cx, move |wb, _, cx| {
                                                    if wb.source_is_dirty(&p_stage) {
                                                        wb.pending_stage_after_save.insert((
                                                            ws_stage.clone(),
                                                            p_stage.clone(),
                                                        ));
                                                        wb.save_workspace_source(&p_stage, cx);
                                                    } else {
                                                        wb.resolved_conflict_files.remove(&p_stage);
                                                        wb.bridge.send(KarCommand::GitStagePaths {
                                                            workspace: ws_stage.clone(),
                                                            paths: vec![p_stage.clone()],
                                                        });
                                                        wb.notify_toast(
                                                            wb.ui_locale.pick(
                                                                "已暂存合并解决结果",
                                                                "Staged resolved merge file",
                                                            ),
                                                            cx,
                                                        );
                                                    }
                                                }),
                                            )
                                            .child(
                                                Tactile::ghost(
                                                    ("merge-resolved-dismiss", pane_slot),
                                                    s,
                                                )
                                                .size(px(20.))
                                                .justify_center()
                                                .child(pro_icon(ProIcon::Close, 11., s.muted))
                                                .on_press(cx, move |wb, _, cx| {
                                                    wb.resolved_conflict_files.remove(&p_dismiss);
                                                    cx.notify();
                                                }),
                                            ),
                                    ),
                            )
                        } else if hunks.is_empty() {
                            None
                        } else {
                            let collapsed = self.source_conflict_banner_collapsed(rel_path);
                            let conflict_count = hunks.len();
                            let p_toggle = rel_path.clone();
                            let p_all_cur = rel_path.clone();
                            let p_all_inc = rel_path.clone();
                            let p_all_both = rel_path.clone();
                            let p_stage = rel_path.clone();
                            let ws_stage = self.effective_workspace_dir();
                            let cards = (!collapsed).then(|| {
                                let mut cards = div()
                                    .id(("kde-merge-conflict-list", pane_slot))
                                    .max_h(px(210.))
                                    .overflow_y_scroll()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.));
                                for hunk in hunks {
                                    let h_idx = hunk.index;
                                    let jump_line = hunk.start_line;
                                    let p_jump = rel_path.clone();
                                    let p_c = rel_path.clone();
                                    let p_i = rel_path.clone();
                                    let p_b = rel_path.clone();
                                    let cur_preview: String = hunk
                                        .current_text
                                        .lines()
                                        .take(4)
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    let inc_preview: String = hunk
                                        .incoming_text
                                        .lines()
                                        .take(4)
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    let base_preview = hunk.base_text.as_ref().map(|b| {
                                        b.lines().take(3).collect::<Vec<_>>().join("\n")
                                    });
                                    cards = cards.child(
                                        div()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(s.pro.amber_ink.opacity(0.45))
                                            .bg(s.stage)
                                            .p(px(6.))
                                            .overflow_hidden()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .id(("merge-hunk-jump", pane_slot * 256 + h_idx))
                                                            .min_w_0()
                                                            .truncate()
                                                            .cursor_pointer()
                                                            .px(px(4.))
                                                            .py(px(1.))
                                                            .rounded(px(3.))
                                                            .hover(|h| h.bg(s.soft))
                                                            .text_size(px(11.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(s.pro.amber_ink)
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |wb, _, win, cx| {
                                                                    wb.open_source_at(
                                                                        crate::workbench::SourceLocation {
                                                                            path: p_jump.clone(),
                                                                            line: jump_line,
                                                                            column: 0,
                                                                            utf16_column: false,
                                                                        },
                                                                        win,
                                                                        cx,
                                                                    );
                                                                }),
                                                            )
                                                            .child(format!(
                                                                "↗ #{} · L{}–L{} ({} ↔ {})",
                                                                h_idx + 1,
                                                                hunk.start_line + 1,
                                                                hunk.end_line + 1,
                                                                hunk.current_label,
                                                                hunk.incoming_label,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .flex()
                                                            .flex_wrap()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .child(
                                                                crate::ui_motion::soft_button_sm(
                                                                    ("merge-accept-cur", pane_slot * 256 + h_idx),
                                                                    loc.pick("采用当前 (Ours)", "Accept Current"),
                                                                    s,
                                                                )
                                                                .on_press(cx, move |wb, win, cx| {
                                                                    wb.resolve_merge_conflict_in_editor(
                                                                        &p_c,
                                                                        Some(h_idx),
                                                                        crate::ide_git_merge::MergeChoice::Current,
                                                                        win,
                                                                        cx,
                                                                    );
                                                                }),
                                                            )
                                                            .child(
                                                                crate::ui_motion::soft_button_sm(
                                                                    ("merge-accept-inc", pane_slot * 256 + h_idx),
                                                                    loc.pick("采用传入 (Theirs)", "Accept Incoming"),
                                                                    s,
                                                                )
                                                                .on_press(cx, move |wb, win, cx| {
                                                                    wb.resolve_merge_conflict_in_editor(
                                                                        &p_i,
                                                                        Some(h_idx),
                                                                        crate::ide_git_merge::MergeChoice::Incoming,
                                                                        win,
                                                                        cx,
                                                                    );
                                                                }),
                                                            )
                                                            .child(
                                                                crate::ui_motion::soft_button_sm(
                                                                    ("merge-accept-both", pane_slot * 256 + h_idx),
                                                                    loc.pick("保留两者", "Accept Both"),
                                                                    s,
                                                                )
                                                                .on_press(cx, move |wb, win, cx| {
                                                                    wb.resolve_merge_conflict_in_editor(
                                                                        &p_b,
                                                                        Some(h_idx),
                                                                        crate::ide_git_merge::MergeChoice::Both,
                                                                        win,
                                                                        cx,
                                                                    );
                                                                }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .rounded(px(4.))
                                                            .border_1()
                                                            .border_color(s.pro.green_ink.opacity(0.35))
                                                            .bg(s.pro.green_soft.opacity(0.55))
                                                            .p(px(5.))
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(2.))
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(10.))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(s.pro.green_ink)
                                                                    .child(format!("Current ({})", hunk.current_label)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .whitespace_normal()
                                                                    .font_family(mono_font(cx))
                                                                    .text_size(px(11.))
                                                                    .text_color(s.ink)
                                                                    .child(if cur_preview.is_empty() {
                                                                        "(empty)".to_owned()
                                                                    } else {
                                                                        cur_preview
                                                                    }),
                                                            ),
                                                    )
                                                    .when_some(base_preview, |row, base| {
                                                        row.child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .rounded(px(4.))
                                                                .border_1()
                                                                .border_color(s.line_soft)
                                                                .bg(s.soft.opacity(0.6))
                                                                .p(px(5.))
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .child(
                                                                    div()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_size(px(10.))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(s.muted)
                                                                        .child("Base (Common Ancestor)"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .min_w_0()
                                                                        .whitespace_normal()
                                                                        .font_family(mono_font(cx))
                                                                        .text_size(px(11.))
                                                                        .text_color(s.muted)
                                                                        .child(base),
                                                                ),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .rounded(px(4.))
                                                            .border_1()
                                                            .border_color(s.pro.accent_info.opacity(0.35))
                                                            .bg(s.pro.accent_info.opacity(0.10))
                                                            .p(px(5.))
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(2.))
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(10.))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(s.pro.accent_info)
                                                                    .child(format!("Incoming ({})", hunk.incoming_label)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .whitespace_normal()
                                                                    .font_family(mono_font(cx))
                                                                    .text_size(px(11.))
                                                                    .text_color(s.ink)
                                                                    .child(if inc_preview.is_empty() {
                                                                        "(empty)".to_owned()
                                                                    } else {
                                                                        inc_preview
                                                                    }),
                                                            ),
                                                    ),
                                            ),
                                    );
                                }
                                cards
                            });
                            Some(
                                div()
                                    .w_full()
                                    .flex_none()
                                    .border_b_1()
                                    .border_color(s.pro.amber_ink.opacity(0.5))
                                    .bg(s.pro.amber_soft.opacity(0.35))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .px(px(10.))
                                            .py(px(5.))
                                            .when(!collapsed, |d| {
                                                d.border_b_1().border_color(s.line_soft)
                                            })
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        Tactile::ghost(("merge-toggle-collapse", pane_slot), s)
                                                            .size(px(20.))
                                                            .justify_center()
                                                            .child(pro_icon(
                                                                if collapsed {
                                                                    ProIcon::ChevronRight
                                                                } else {
                                                                    ProIcon::ChevronDown
                                                                },
                                                                11.5,
                                                                s.pro.amber_ink,
                                                            ))
                                                            .on_press(cx, move |wb, _, cx| {
                                                                wb.toggle_source_conflict_banner(&p_toggle, cx);
                                                            }),
                                                    )
                                                    .child(pro_icon(ProIcon::AlertTriangle, 13., s.pro.amber_ink))
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(FS_META))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(s.pro.amber_ink)
                                                            .child(format!(
                                                                "{conflict_count} {}",
                                                                loc.pick(
                                                                    "处三路合并冲突 (3-Way Merge Resolver)",
                                                                    "merge conflicts (3-Way Merge Resolver)"
                                                                )
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        crate::ui_motion::soft_button_sm(
                                                            ("merge-all-cur", pane_slot),
                                                            loc.pick("全部当前", "All Current"),
                                                            s,
                                                        )
                                                        .on_press(cx, move |wb, win, cx| {
                                                            wb.resolve_merge_conflict_in_editor(
                                                                &p_all_cur,
                                                                None,
                                                                crate::ide_git_merge::MergeChoice::Current,
                                                                win,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                    .child(
                                                        crate::ui_motion::soft_button_sm(
                                                            ("merge-all-inc", pane_slot),
                                                            loc.pick("全部传入", "All Incoming"),
                                                            s,
                                                        )
                                                        .on_press(cx, move |wb, win, cx| {
                                                            wb.resolve_merge_conflict_in_editor(
                                                                &p_all_inc,
                                                                None,
                                                                crate::ide_git_merge::MergeChoice::Incoming,
                                                                win,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                    .child(
                                                        crate::ui_motion::soft_button_sm(
                                                            ("merge-all-both", pane_slot),
                                                            loc.pick("全部保留两者", "All Both"),
                                                            s,
                                                        )
                                                        .on_press(cx, move |wb, win, cx| {
                                                            wb.resolve_merge_conflict_in_editor(
                                                                &p_all_both,
                                                                None,
                                                                crate::ide_git_merge::MergeChoice::Both,
                                                                win,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                    .child(
                                                        crate::ui_motion::primary_button_sm(
                                                            ("merge-save-stage", pane_slot),
                                                            loc.pick("保存并暂存", "Save & Stage"),
                                                            s,
                                                        )
                                                        .on_press(cx, move |wb, _, cx| {
                                                            if wb.source_is_dirty(&p_stage) {
                                                                wb.pending_stage_after_save.insert((
                                                                    ws_stage.clone(),
                                                                    p_stage.clone(),
                                                                ));
                                                                wb.save_workspace_source(&p_stage, cx);
                                                            } else {
                                                                wb.resolved_conflict_files
                                                                    .remove(&p_stage);
                                                                wb.bridge.send(
                                                                    KarCommand::GitStagePaths {
                                                                        workspace: ws_stage.clone(),
                                                                        paths: vec![p_stage.clone()],
                                                                    },
                                                                );
                                                                wb.notify_toast(
                                                                    wb.ui_locale.pick(
                                                                        "已暂存合并解决结果",
                                                                        "Staged resolved merge file",
                                                                    ),
                                                                    cx,
                                                                );
                                                            }
                                                        }),
                                                    ),
                                            ),
                                    )
                                    .when_some(cards, |col, c| col.child(c)),
                            )
                        }
                    };

                    div()
                        .id(("kwrok-source-editor", pane_slot))
                        .key_context("KwrokSourceEditor")
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |wb, _, _, cx| wb.focus_ide_split_slot(pane_slot, cx)),
                        )
                        .when_some(merge_conflicts_panel, |col, panel| col.child(panel))
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .min_w_0()
                                .flex()
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .child(editor_view.cached(div().size_full().style().clone()))
                                        .when_some(inlay_overlay, |d, layer| d.child(layer))
                                        .when_some(sig_overlay, |d, popup| d.child(popup)),
                                )
                                .when_some(minimap_el, |row, map| row.child(map)),
                        )
                        .into_any_element()
                }
                editor => div()
                    .id(("kar-code-preview-scroll", pane_slot))
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .when(patch_entity.is_none() && show_diff, |col| {
                        col.child(loc.pick("这个文件没有 Git 差异。", "This file has no Git diff."))
                    })
                    .when(
                        show_diff
                            && self.prefs.diff_layout == crate::prefs::DiffLayoutMode::Split
                            && !preview.diff_hunks.is_empty(),
                        |col| col.child(render_split_diff_hunks(&preview.diff_hunks, s, cx)),
                    )
                    .when_some(
                        patch_entity.filter(|_| {
                            !(show_diff
                                && self.prefs.diff_layout == crate::prefs::DiffLayoutMode::Split)
                        }),
                        |col, patch| col.child(patch),
                    )
                    .when_some(code_entity.filter(|_| editor.is_none()), |col, code| col.child(code))
                    .into_any_element(),
            })
            .into_any_element()
    }

    pub(crate) fn resolve_merge_conflict_in_editor(
        &mut self,
        rel_path: &Path,
        hunk_index: Option<usize>,
        choice: crate::ide_git_merge::MergeChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.source_editor(rel_path) else {
            return false;
        };
        let current = editor.read(cx).value().to_string();
        let next = match hunk_index {
            Some(idx) => crate::ide_git_merge::resolve_hunk(&current, idx, choice),
            None => crate::ide_git_merge::resolve_all_hunks(&current, choice),
        };
        let Some(updated) = next else {
            return false;
        };
        editor.update(cx, |ed, cx| {
            ed.replace_all(&updated, window, cx);
        });
        self.update_source_conflict_hunks(rel_path, &updated);
        let remaining = self.source_conflict_hunks(rel_path).len();
        let loc = self.ui_locale;
        self.notify_toast(
            if remaining == 0 {
                loc.pick("所有合并冲突已解决", "All merge conflicts resolved")
                    .to_owned()
            } else {
                format!(
                    "{} ({remaining} {})",
                    loc.pick("已解决当前冲突块", "Resolved conflict hunk"),
                    loc.pick("处剩余", "remaining")
                )
            },
            cx,
        );
        cx.notify();
        true
    }

    pub fn pin_git_changes_to_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snap = &self.git_snapshot;
        let branch = snap.current_branch.as_deref().unwrap_or("HEAD");
        let mut files = snap
            .files
            .iter()
            .take(10)
            .map(|f| format!("{} {}", f.badge_char(), f.path.display()))
            .collect::<Vec<_>>()
            .join(", ");
        if snap.files.len() > 10 {
            let remaining = snap.files.len() - 10;
            files.push_str(
                match self.ui_locale {
                    UiLocale::Zh => format!("，另有 {remaining} 个改动文件"),
                    UiLocale::En => format!(", and {remaining} more changed files"),
                }
                .as_str(),
            );
        }
        let prompt = match (self.ui_locale, files.is_empty()) {
            (UiLocale::Zh, true) => {
                format!("当前工作树干净，请审查分支 `{branch}` 的最新一次提交。")
            }
            (UiLocale::En, true) => {
                format!("The working tree is clean. Review the latest commit on `{branch}`.")
            }
            (UiLocale::Zh, false) => format!(
                "请审查当前分支 `{branch}` 的 Git 变更（{files}），检查潜在边界缺陷并给出一段清晰的提交说明。"
            ),
            (UiLocale::En, false) => format!(
                "Review the Git changes on `{branch}` ({files}). Check for edge cases and suggest a commit message."
            ),
        };
        self.fill_starter_prompt(&prompt, window, cx);
        self.notify_toast(
            self.ui_locale.pick(
                "审查请求已填入输入框，可编辑后发送",
                "Review draft added. Edit it before sending.",
            ),
            cx,
        );
    }

    /// Bug #9 Fix: Pins source code using `SelectionLocator::CodeLines` (`[CODE]` badge & accurate
    /// jump back to Right-Dock `CodeFile` tab) instead of pretending to be a Word document!
    pub fn pin_code_file_to_composer(
        &mut self,
        preview: &WorkspaceFilePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown_lines = preview.total_lines.clamp(1, 36);
        let excerpt: String = preview
            .content
            .lines()
            .take(shown_lines)
            .collect::<Vec<_>>()
            .join("\n");
        self.pinned_target = Some(SelectionTarget {
            tab_id: 0,
            file_path: Some(preview.abs_path.clone()),
            doc_name: preview.rel_path.display().to_string(),
            kind: OfficeKind::Word,
            base_revision: None,
            locator: SelectionLocator::CodeLines {
                rel_path: preview.rel_path.clone(),
                language: preview.language.clone(),
                start_line: 1,
                end_line: shown_lines,
                total_lines: preview.total_lines,
            },
            excerpt,
        });
        self.reveal_chat_composer(window, cx);
        self.notify_toast(
            format!("已引用源码「{}」到对话", preview.rel_path.display()),
            cx,
        );
        cx.notify();
    }

    pub fn expand_first_git_diff(&mut self, cx: &mut Context<Self>) {
        let Some(first) = self
            .git_snapshot
            .files
            .iter()
            .find(|f| !f.is_untracked())
            .or_else(|| self.git_snapshot.files.first())
            .cloned()
        else {
            return;
        };
        let ws = self.effective_workspace_dir();
        let is_demo = self.git_snapshot.is_demo;
        let staged = first.is_staged();
        let file_key = (first.path.clone(), staged);
        self.expanded_git_diff_file = Some(file_key.clone());
        if !self.inline_git_diffs.contains_key(&file_key) {
            self.bridge.send(KarCommand::LoadGitFileDiff {
                staged,
                workspace: ws,
                rel_path: first.path,
                is_demo,
            });
        }
        cx.notify();
    }

    fn render_git_prs_section(
        &mut self,
        snap: &GitWorkspaceSnapshot,
        ws: &Path,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let current_workspace = self.forge_workspace.as_deref() == Some(ws);
        let prs = if current_workspace { self.forge_prs.as_slice() } else { &[] };
        let chat = match self.access_mode {
            crate::types::ChatAccessMode::WriteController {chat_id} => Some(chat_id),
            _ => None,
        };
        let can_create=chat.is_some() && self.forge_pending.is_none() && !snap.is_demo && snap.current_branch.is_some();
        let field_key = |field: &str| (SharedString::from(format!("git-pr/{field}/{chat:?}/{}",ws.display())),self.forge_draft_epoch);
        let pr_title_inp = window.use_keyed_state(field_key("title"), cx, |win, cx| {
            kui::components::input::Input::new(
                "git-pr-title-inp",
                loc.pick("PR 标题", "Pull Request title"),
                win,
                cx,
            )
            .with_placeholder("feat: ...", cx)
        });
        let pr_body_inp = window.use_keyed_state(field_key("body"), cx, |win, cx| {
            kui::components::input::Input::new(
                "git-pr-body-inp",
                loc.pick("变更摘要", "Summary"),
                win,
                cx,
            )
            .with_placeholder(loc.pick("描述主要改动与验证结果…", "Summary & test plan…"), cx)
        });
        let pr_draft_state = window.use_keyed_state(field_key("draft"), cx, |_, _| false);
        let is_draft = *pr_draft_state.read(cx);

        let ws_refresh = ws.to_path_buf();
        let head_for_create=snap.current_branch.clone().unwrap_or_default();
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.muted)
                            .child(format!(
                                "{} ({})",
                                loc.pick("开启中的 Pull Requests", "Open Pull Requests"),
                                prs.len()
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                crate::ui_motion::soft_button_sm(
                                    "git-pr-refresh",
                                    loc.pick("刷新", "Refresh"),
                                    s,
                                )
                                .on_press(cx, move |wb, _, _| {
                                    wb.bridge.send(KarCommand::RefreshForgeData {
                                        workspace: ws_refresh.clone(),
                                    });
                                }),
                            )
                            .child(
                                crate::ui_motion::soft_button_sm(
                                    "git-pr-open-full-stage",
                                    loc.pick("全屏工作台 ↗", "Full View ↗"),
                                    s,
                                )
                                .on_press(cx, |wb, _, cx| {
                                    wb.open_prs_stage(cx);
                                }),
                            )
                            .child(
                                crate::ui_motion::primary_button_sm(
                                    "git-pr-toggle-create",
                                    if self.forge_create_pr_open {
                                        loc.pick("取消创建", "Cancel")
                                    } else {
                                        loc.pick("新建 PR", "New PR")
                                    },
                                    s,
                                )
                                .disabled(!can_create)
                                .on_press(cx, |wb, _, cx| {
                                    wb.forge_create_pr_open = !wb.forge_create_pr_open;
                                    cx.notify();
                                }),
                            ),
                    ),
            );

        if self.forge_create_pr_open {
            let t_inp = pr_title_inp.clone();
            let b_inp = pr_body_inp.clone();
            let d_st = pr_draft_state.clone();
            let ws_create = ws.to_path_buf();
            let base_br = snap.default_branch.clone();
            col = col.child(
                crate::ui_primitives::card_box(s)
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(pr_title_inp)
                    .child(pr_body_inp)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                crate::ui_motion::soft_button_sm(
                                    "git-pr-draft-toggle",
                                    if is_draft {
                                        loc.pick("✓ 草稿 PR (Draft)", "✓ Draft PR")
                                    } else {
                                        loc.pick("设为草稿 PR", "Mark as draft")
                                    },
                                    s,
                                )
                                .lit(is_draft)
                                .on_press(cx, move |_, _, cx| {
                                    d_st.update(cx, |v, _| *v = !*v);
                                    cx.notify();
                                }),
                            )
                            .child(
                                crate::ui_motion::primary_button_sm(
                                    "git-pr-submit",
                                    format!("推送并创建 PR → {base_br}"),
                                    s,
                                )
                                .disabled(!can_create)
                                .on_press(cx, move |wb, _, cx| {
                                    let Some(chat)=chat else{return;};
                                    let title = t_inp.read(cx).value(cx).trim().to_owned();
                                    let body = b_inp.read(cx).value(cx).trim().to_owned();
                                    if title.is_empty() {
                                        wb.notify_warning("请填写 PR 标题", cx);
                                        return;
                                    }
                                    let key=serde_json::json!(["create", chat, ws_create, base_br, head_for_create, title, body, is_draft]).to_string();
                                    let operation=wb.forge_operation(&key);
                                    wb.bridge.send(KarCommand::CreatePullRequest {workspace:ws_create.clone(),chat,operation,title,body,base:base_br.clone(),draft:is_draft});
                                    cx.notify();
                                }),
                            ),
                    ),
            );
        }

        if let Some(ref err) = self.forge_error
            && current_workspace
        {
            col = col.child(
                crate::ui_primitives::card_box(s)
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(err.clone()),
                    )
                    .child(
                        div().flex().justify_end().child(
                            crate::ui_motion::soft_button_sm(
                                "git-pr-cfg-token",
                                loc.pick("前往设置配置 GitHub / GitLab 令牌", "Configure Token"),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.open_settings(crate::ui_settings::SettingsTab::ProjectsGit, cx)
                            }),
                        ),
                    ),
            );
        }

        for (ix, pr) in prs.iter().enumerate() {
            let pr_url = pr.url.clone();
            let pr_num = pr.number;
            let sha=pr.head_sha.clone();
            let pr_title = pr.title.clone();
            let pr_head = pr.head_branch.clone();
            let ws_merge = ws.to_path_buf();
            col = col.child(
                crate::ui_primitives::card_box(s)
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_features(tnum_features())
                                    .text_size(px(FS_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(format!("#{} {}", pr.number, pr.title)),
                            )
                            .when(!pr.checks_summary.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px(px(6.))
                                        .rounded(px(R_PILL))
                                        .bg(s.tray)
                                        .text_size(px(FS_TAG))
                                        .text_color(s.muted)
                                        .child(pr.checks_summary.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(format!("{} → {} · @{}", pr.head_branch, pr.base_branch, pr.author)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .child(
                                crate::ui_motion::soft_button_sm(
                                    ("pr-ai-review", ix),
                                    loc.pick("交给智能体审查", "AI Review"),
                                    s,
                                )
                                .on_press(cx, move |wb, win, cx| {
                                    let prompt = format!(
                                        "请审查 Pull Request #{pr_num}「{pr_title}」（分支 `{pr_head}`），检查代码风险与测试覆盖。"
                                    );
                                    wb.fill_starter_prompt(&prompt, win, cx);
                                }),
                            )
                            .when(url::Url::parse(&pr_url).is_ok_and(|u| matches!(u.scheme(), "https" | "http")), |row| {
                                row.child(
                                    crate::ui_motion::soft_button_sm(
                                        ("pr-open-web", ix),
                                        loc.pick("网页查看 ↗", "Open ↗"),
                                        s,
                                    )
                                    .on_press(cx, move |_, _, cx| cx.open_url(&pr_url)),
                                )
                            })
                            .child(
                                crate::ui_motion::primary_button_sm(
                                    ("pr-merge", ix),
                                    loc.pick("合并 PR", "Merge"),
                                    s,
                                )
                                .disabled(chat.is_none() || self.forge_pending.is_some() || sha.is_empty() || pr.is_draft)
                                .on_press(cx, move |wb, _, cx| {
                                    let Some(chat)=chat else{return;};
                                    let key=format!("merge/{chat}/{}/{pr_num}/{sha}/{:?}",ws_merge.display(),wb.prefs.pr_default_merge_method);
                                    wb.confirm_or_run(key.clone(),true,format!("再次点击以合并 PR #{pr_num}"),cx,|wb,cx| {
                                        let operation=wb.forge_operation(&key);
                                        wb.bridge.send(KarCommand::MergePullRequest{workspace:ws_merge.clone(),chat,operation,number:pr_num,method:wb.prefs.pr_default_merge_method,expected_head_sha:sha.clone()});
                                        cx.notify();
                                    });
                                }),
                            ),
                    ),
            );
        }

        col.into_any_element()
    }

    fn render_git_issues_section(
        &mut self,
        ws: &Path,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let issues = if self.forge_workspace.as_deref() == Some(ws) { self.forge_issues.as_slice() } else { &[] };
        let ws_refresh = ws.to_path_buf();
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.muted)
                            .child(format!(
                                "{} ({})",
                                loc.pick("待处理议题 (GitHub / GitLab / Linear)", "Open Issues"),
                                issues.len()
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                crate::ui_motion::soft_button_sm(
                                    "git-issues-refresh",
                                    loc.pick("刷新议题", "Refresh"),
                                    s,
                                )
                                .on_press(cx, move |wb, _, _| {
                                    wb.bridge.send(KarCommand::RefreshForgeData {
                                        workspace: ws_refresh.clone(),
                                    });
                                }),
                            )
                            .child(
                                crate::ui_motion::soft_button_sm(
                                    "git-issues-open-full-stage",
                                    loc.pick("全屏工作台 ↗", "Full View ↗"),
                                    s,
                                )
                                .on_press(cx, |wb, _, cx| {
                                    wb.open_issues_stage(cx);
                                }),
                            )
                            .child(
                                crate::ui_motion::primary_button_sm(
                                    "git-issues-create",
                                    loc.pick("+ 新建 Issue", "+ New Issue"),
                                    s,
                                )
                                .on_press(cx, |wb, win, cx| {
                                    wb.open_github_issue_sheet(
                                        crate::ui_github_issue::IssueTargetMode::WorkspaceRepo,
                                        win,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            );

        if let Some(error)=self.forge_error.as_ref().filter(|_|self.forge_workspace.as_deref()==Some(ws)) {
            col=col.child(div().text_size(px(FS_META)).text_color(s.muted).child(error.clone()));
        }
        if issues.is_empty() {
            col = col.child(
                crate::ui_primitives::card_box(s)
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "暂无待办议题（可在「设置 → 项目与代码托管」中配置 GitHub / GitLab / Linear 令牌同步团队任务）。",
                                "No open issues found. Configure GitHub / GitLab / Linear tokens in Settings.",
                            )),
                    )
                    .child(
                        div().flex().justify_end().child(
                            crate::ui_motion::soft_button_sm(
                                "git-issue-cfg-btn",
                                loc.pick("配置 Linear / GitHub", "Configure"),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.open_settings(crate::ui_settings::SettingsTab::ProjectsGit, cx)
                            }),
                        ),
                    ),
            );
        }

        for (ix, issue) in issues.iter().enumerate() {
            let i_url = issue.url.clone();
            let i_num = issue.number_label.clone();
            let i_title = issue.title.clone();
            let i_body = issue.body.clone();
            col = col.child(
                crate::ui_primitives::card_box(s)
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_features(tnum_features())
                                    .text_size(px(FS_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(format!("{} {}", issue.number_label, issue.title)),
                            )
                            .child(
                                div()
                                    .px(px(6.))
                                    .rounded(px(R_PILL))
                                    .bg(s.tray)
                                    .text_size(px(FS_TAG))
                                    .text_color(s.muted)
                                    .child(issue.source.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .when(url::Url::parse(&i_url).is_ok_and(|u| matches!(u.scheme(), "https" | "http")), |row| {
                                row.child(
                                    crate::ui_motion::soft_button_sm(
                                        ("issue-open-web", ix),
                                        loc.pick("网页打开 ↗", "Open ↗"),
                                        s,
                                    )
                                    .on_press(cx, move |_, _, cx| cx.open_url(&i_url)),
                                )
                            })
                            .child(
                                crate::ui_motion::primary_button_sm(
                                    ("issue-to-chat", ix),
                                    loc.pick("转为新对话处理", "Start thread"),
                                    s,
                                )
                                .on_press(cx, move |wb, win, cx| {
                                    wb.start_new_chat(win, cx);
                                    let excerpt: String = i_body.chars().take(600).collect();
                                    let prompt = if excerpt.trim().is_empty() {
                                        format!("请帮我分析并实现议题 {i_num}：{i_title}")
                                    } else {
                                        format!("请帮我分析并实现议题 {i_num}：{i_title}\n\n背景描述：\n{excerpt}")
                                    };
                                    wb.fill_starter_prompt(&prompt, win, cx);
                                }),
                            ),
                    ),
            );
        }

        col.into_any_element()
    }
}

pub(crate) fn render_split_diff_hunks(
    hunks: &[crate::studio_hub::DiffHunkData],
    s: &StudioPalette,
    cx: &App,
) -> Div {
    const MAX_SPLIT_DIFF_ROWS: usize = 400;
    let mono = mono_font(cx);
    let mut box_col = div()
        .mt(px(6.))
        .w_full()
        .rounded(px(crate::ui_primitives::R_CTRL))
        .bg(s.card)
        .border_1()
        .border_color(s.line_soft)
        .overflow_hidden()
        .font_family(mono)
        .text_size(px(crate::ui_primitives::effective_code_font_size(cx)))
        .line_height(relative(1.5))
        .flex()
        .flex_col();

    let mut rendered_rows = 0usize;
    let mut omitted_rows = 0usize;
    for (hix, hunk) in hunks.iter().enumerate() {
        let max_rows = hunk.before.len().max(hunk.after.len());
        if rendered_rows >= MAX_SPLIT_DIFF_ROWS {
            omitted_rows += max_rows;
            continue;
        }
        if hix > 0 {
            box_col = box_col.child(div().h(px(1.)).w_full().bg(s.line_soft));
        }
        box_col = box_col.child(
            div()
                .px(px(8.))
                .py(px(3.))
                .bg(s.tray)
                .font_features(tnum_features())
                .text_size(px(FS_TAG))
                .text_color(s.muted)
                .child(format!("@@ +{} @@", hunk.start_line)),
        );
        let take_rows = max_rows.min(MAX_SPLIT_DIFF_ROWS - rendered_rows);
        omitted_rows += max_rows.saturating_sub(take_rows);
        for r in 0..take_rows {
            rendered_rows += 1;
            let left = hunk.before.get(r);
            let right = hunk.after.get(r);
            let line_no = hunk.start_line.saturating_add(r);
            box_col = box_col.child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols(2)
                    .border_t_1()
                    .border_color(s.line_soft.opacity(0.45))
                    .child(
                        div()
                            .id(("split-diff-l", hix * 1000 + r))
                            .px(px(8.))
                            .py(px(2.))
                            .min_w_0()
                            .overflow_x_scroll()
                            .whitespace_nowrap()
                            .bg(if left.is_some() {
                                s.pro.red_soft.opacity(0.55)
                            } else {
                                gpui::transparent_black()
                            })
                            .text_color(s.pro.red_ink)
                            .child(left.map_or_else(String::new, |l| format!("{line_no:>4} − {l}"))),
                    )
                    .child(
                        div()
                            .id(("split-diff-r", hix * 1000 + r))
                            .px(px(8.))
                            .py(px(2.))
                            .min_w_0()
                            .overflow_x_scroll()
                            .whitespace_nowrap()
                            .border_l_1()
                            .border_color(s.line_soft)
                            .bg(if right.is_some() {
                                s.pro.green_soft.opacity(0.55)
                            } else {
                                gpui::transparent_black()
                            })
                            .text_color(s.pro.green_ink)
                            .child(right.map_or_else(String::new, |l| format!("{line_no:>4} + {l}"))),
                    ),
            );
        }
    }
    if omitted_rows > 0 {
        box_col = box_col.child(
            div()
                .px(px(10.))
                .py(px(6.))
                .border_t_1()
                .border_color(s.line_soft)
                .bg(s.tray)
                .text_size(px(FS_TAG))
                .text_color(s.muted)
                .child(format!(
                    "… {omitted_rows} additional diff rows omitted for 120fps responsiveness"
                )),
        );
    }
    box_col
}

fn slice_utf16_offsets(text: &str, start_u16: usize, end_u16: usize) -> String {
    if start_u16 >= end_u16 {
        return String::new();
    }
    let mut u16_pos = 0usize;
    let mut byte_start = None;
    let mut byte_end = text.len();
    for (byte_idx, ch) in text.char_indices() {
        if byte_start.is_none() && u16_pos >= start_u16 {
            byte_start = Some(byte_idx);
        }
        if u16_pos >= end_u16 {
            byte_end = byte_idx;
            break;
        }
        u16_pos += ch.len_utf16();
    }
    let Some(s) = byte_start else {
        return String::new();
    };
    text.get(s..byte_end.max(s)).unwrap_or("").to_string()
}
