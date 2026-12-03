//! Local development mode inside the Kwork window.

use std::path::{Path, PathBuf};

use gpui::{prelude::*, *};
use kui::{
    components::pro_chrome::pro_mix_color,
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        family::{PhaseClock, standard_ease},
        ops_surface::arrive,
        pro_icons::{ProIcon, pro_icon},
    },
};

use super::{KarWorkbench, MainStageView, Menu, RightPaneSurface, build_tasks::CargoTask};
use crate::{
    ide_files::EntryKind,
    ide_keymap::{IdeAction, resolve_ide_keystroke},
    ide_navigation::NavigationMode,
    kar_bridge::KarCommand,
    prefs::{
        DesktopMode, IdeActivityItem, default_ide_activity_order, normalize_ide_activity_order,
        reorder_ide_activity_item,
    },
    pty_terminal::InteractivePtySession,
    ui_motion::{
        MenuPlacement, Tactile, icon_button_sm, menu_check, menu_divider, menu_hint, menu_host,
        menu_icon_item, primary_button_sm, render_toast, soft_button_sm,
    },
    ui_primitives::{
        CTRL_SM_H, FS_META, FS_TAG, FS_UI, ICON, R_CTRL, R_MODAL, R_SM, StudioPalette,
        macos_traffic_pad, mono_font, render_switch_to_ide_icon, render_switch_to_kwork_icon,
        render_vs_build_icon, render_vs_comment_icon, render_vs_debug_play_icon,
        render_vs_new_file_icon, render_vs_redo_icon, render_vs_run_hollow_icon,
        render_vs_save_all_icon, render_vs_save_icon, render_vs_split_horizontal_icon,
        render_vs_split_vertical_icon, render_vs_step_into_icon, render_vs_step_out_icon,
        render_vs_step_over_icon, render_vs_stop_square_icon, render_vs_undo_icon,
        render_vs_word_wrap_icon, titlebar_row, tnum_features, ui_font,
    },
};

#[derive(Clone, Copy)]
struct ActivityBarDrag {
    item: IdeActivityItem,
    index: usize,
    icon: ProIcon,
    label: &'static str,
    accent: Hsla,
    card: Hsla,
    ink: Hsla,
    dark: bool,
}

struct ActivityBarGhost(ActivityBarDrag);

impl Render for ActivityBarGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.0;
        let shadow = if d.dark {
            vec![BoxShadow {
                color: hsla(0., 0., 0., 0.52),
                offset: point(px(0.), px(8.)),
                blur_radius: px(20.),
                spread_radius: px(-4.),
                inset: false,
            }]
        } else {
            vec![BoxShadow {
                color: hsla(0., 0., 0., 0.16),
                offset: point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(-3.),
                inset: false,
            }]
        };
        div()
            .h(px(30.))
            .px(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(d.accent.opacity(0.75))
            .bg(d.card)
            .shadow(shadow)
            .flex()
            .items_center()
            .gap(px(6.))
            .child(pro_icon(d.icon, 14., d.accent))
            .child(
                div()
                    .text_size(px(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(d.ink)
                    .child(d.label),
            )
    }
}

struct ConversationSurface {
    workspace: PathBuf,
    stage: MainStageView,
    dock: RightPaneSurface,
    terminal_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdeSplitDirection {
    /// Side-by-side panes (左右分屏 — Visual Studio Vertical Document Group).
    Vertical,
    /// Top/bottom panes (上下分屏 — Visual Studio Horizontal Document Group).
    Horizontal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum IdeSplitFocus {
    #[default]
    Primary,
    Secondary,
}

pub(super) struct IdeSplitState {
    pub(super) direction: IdeSplitDirection,
    pub(super) secondary_file: Option<PathBuf>,
    pub(super) secondary_tabs: Vec<PathBuf>,
    pub(super) ratio: f32,
    pub(super) active_pane: IdeSplitFocus,
}

pub(super) struct SplitMirrorEditor {
    workspace: PathBuf,
    path: PathBuf,
    editor: Entity<gpui_kit::component::input::EditorState>,
    _changes: Subscription,
}

#[derive(Default)]
pub(super) struct IdeSurface {
    conversation: Option<ConversationSurface>,
    pub(super) active_file: Option<PathBuf>,
    pub(super) restoring_tabs: Vec<PathBuf>,
    pub(super) show_changes: bool,
    pub(super) sidebar_hidden: bool,
    pub(super) plugins_open: bool,
    pub(super) output_visible: bool,
    pub(super) nav_history: Vec<PathBuf>,
    pub(super) nav_index: usize,
    pub(super) tab_menu_target: Option<PathBuf>,
    pub(super) tab_menu_secondary: bool,
    pub(super) goto_line_open: bool,
    pub(super) goto_line_input: Option<Entity<Editor>>,
    pub(super) explorer_drag: Option<(f32, f32)>,
    pub(super) dock_drag: Option<(f32, f32)>,
    pub(super) split: Option<IdeSplitState>,
    pub(super) split_drag: Option<(f32, f32, f32)>,
    pub(super) split_mirror: Option<SplitMirrorEditor>,
    pub(super) syncing_split_mirror: bool,
    pub(super) workspace_valid_cache: Option<(PathBuf, bool)>,
    pub(super) cached_palette: Option<(String, bool, StudioPalette)>,
    pub(super) cached_ide_themes: Option<Vec<crate::ide_theme::IdeThemePlugin>>,
    pub(super) cached_code_fonts: Option<Vec<SharedString>>,
    pub(super) search: super::search::WorkspaceSearch,
    pub(super) navigation: super::navigation::CodeNavigation,
    pub(super) rename: super::refactor::SymbolRename,
    pub(super) problems: super::problems::Problems,
    pub(super) formatting: Option<Task<()>>,
    pub(super) explorer: super::file_explorer::IdeFileExplorer,
    pub(super) pending_entry_rename: Option<(PathBuf, PathBuf)>,
    inactive_pty: Option<std::sync::Arc<InteractivePtySession>>,
    pub(super) inactive_task_reveal: bool,
    pub(super) mode_transition_clock: PhaseClock,
    pub(super) mode_transition_from_bg: Option<Hsla>,
    pub(super) mode_transition_dir: f32,
    pub(super) settled_chat_turns: std::collections::HashSet<uuid::Uuid>,
}

impl IdeSurface {
    pub(super) fn is_secondary_split_active(&self) -> bool {
        self.split
            .as_ref()
            .is_some_and(|s| s.active_pane == IdeSplitFocus::Secondary)
    }

    pub(super) fn split_mirror_editor(
        &self,
    ) -> Option<Entity<gpui_kit::component::input::EditorState>> {
        self.split_mirror.as_ref().map(|m| m.editor.clone())
    }

    pub(super) fn split_mirror_editor_for(
        &self,
        workspace: &Path,
        path: &Path,
    ) -> Option<Entity<gpui_kit::component::input::EditorState>> {
        self.split_mirror
            .as_ref()
            .filter(|m| m.workspace == workspace && m.path == path)
            .map(|m| m.editor.clone())
    }

    pub(super) fn prune_closed_split_path(&mut self, rel_path: &Path) {
        if self
            .split_mirror
            .as_ref()
            .is_some_and(|m| m.path == rel_path)
        {
            self.split_mirror = None;
        }
        let Some(split) = self.split.as_mut() else {
            return;
        };
        split.secondary_tabs.retain(|p| p != rel_path);
        if split.secondary_file.as_deref() == Some(rel_path) {
            split.secondary_file = split.secondary_tabs.last().cloned();
        }
        if split.secondary_tabs.is_empty() {
            self.split = None;
            self.split_drag = None;
        }
    }

    pub(super) fn promote_secondary_split_to_primary(
        &mut self,
        primary_tabs: &mut Vec<PathBuf>,
    ) -> Option<PathBuf> {
        let split = self.split.take()?;
        self.split_mirror = None;
        self.split_drag = None;
        for tab in split.secondary_tabs {
            if !primary_tabs.contains(&tab) {
                primary_tabs.push(tab);
            }
        }
        split.secondary_file.or_else(|| primary_tabs.last().cloned())
    }

    pub(super) fn relocate_split_paths(&mut self, workspace: &Path, old: &Path, new: &Path) {
        self.split_mirror = None;
        let Some(split) = self.split.as_mut() else {
            return;
        };
        let remap = |path: &Path| -> Option<PathBuf> {
            let abs = if path.is_absolute() {
                path.to_path_buf()
            } else {
                workspace.join(path)
            };
            let suffix = abs.strip_prefix(old).ok()?;
            let dest = new.join(suffix);
            Some(dest.strip_prefix(workspace).unwrap_or(&dest).to_path_buf())
        };
        for tab in &mut split.secondary_tabs {
            if let Some(dest) = remap(tab) {
                *tab = dest;
            }
        }
        if let Some(active) = split.secondary_file.as_mut()
            && let Some(dest) = remap(active)
        {
            *active = dest;
        }
    }
}

impl KarWorkbench {
    pub(crate) fn ide_active(&self) -> bool {
        self.desktop_mode == DesktopMode::Ide
    }

    pub(crate) fn is_settled_chat_turn(&self, id: uuid::Uuid) -> bool {
        self.ide_surface.settled_chat_turns.contains(&id)
    }

    pub(crate) fn set_desktop_mode(
        &mut self,
        mode: DesktopMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode == self.desktop_mode {
            return;
        }
        let outgoing_bg = if self.ide_active() {
            cx.try_global::<crate::ActiveIdeTheme>()
                .map(|g| g.0.editor_bg())
                .unwrap_or_else(|| crate::ide_theme::atom_one_dark().editor_bg())
        } else {
            let base = StudioPalette::get(cx);
            if base.dark { base.surface } else { base.stage }
        };
        self.ide_surface.mode_transition_from_bg = Some(outgoing_bg);
        self.ide_surface.mode_transition_dir = if mode == DesktopMode::Ide { 1. } else { -1. };
        self.ide_surface.mode_transition_clock.restart(cx);
        self.close_all_overlays(cx);
        self.close_command_palette(window, cx);
        self.close_launch_profiles();
        self.ide_surface.rename.reset();
        self.ide_surface.formatting = None;
        self.ide_surface.explorer.form = None;
        self.ide_surface.goto_line_open = false;
        self.ide_surface.workspace_valid_cache = None;
        self.ide_surface.cached_palette = None;
        self.ide_surface.tab_menu_target = None;
        self.ide_surface.tab_menu_secondary = false;
        self.focus_handle.focus(window, cx);
        self.toast = None;
        self.hide_all_browser_webviews();
        std::mem::swap(&mut self.active_pty, &mut self.ide_surface.inactive_pty);
        std::mem::swap(
            &mut self.reveal_build_task,
            &mut self.ide_surface.inactive_task_reveal,
        );
        self.swap_test_explorer_view();

        match mode {
            DesktopMode::Ide => {
                self.ide_surface.conversation = Some(ConversationSurface {
                    workspace: self.panel_workspace.clone(),
                    stage: self.main_stage_view,
                    dock: self.right_surface.clone(),
                    terminal_open: self.bottom_terminal_open,
                });
                if self
                    .prefs
                    .ide_workspace
                    .as_ref()
                    .is_none_or(|path| !path.is_dir())
                {
                    // Start from the configured local project, independently of the selected chat or its worktree.
                    self.prefs.ide_workspace = Some(self.config.workspace_dir.clone());
                }
                self.desktop_mode = mode;
                self.sync_workspace_panels(window, cx);
                self.activate_ide_editor();
                self.restore_ide_session(window, cx);
                self.bottom_terminal_open = self.prefs.ide_panel_open;
                self.refresh_ide_files(cx);
                self.refresh_ide_search(cx);
                self.refresh_code_outline(cx);
            }
            DesktopMode::Kwork => {
                self.ide_surface.search.suspend();
                self.ide_surface.navigation.suspend();
                self.ide_surface.settled_chat_turns.clear();
                self.ide_surface
                    .settled_chat_turns
                    .extend(self.projected.turns.iter().map(|t| t.id));
                if self.ide_pending_source_path().is_none()
                    && let RightPaneSurface::CodeFile(path) = &self.right_surface
                {
                    self.ide_surface.active_file = Some(path.clone());
                }
                self.checkpoint_ide_session(cx);
                self.desktop_mode = mode;
                self.sync_workspace_panels(window, cx);
                if let Some(previous) = self.ide_surface.conversation.take() {
                    self.main_stage_view = previous.stage;
                    self.right_surface = previous.dock;
                    self.bottom_terminal_open = previous.terminal_open;
                }
            }
        }
        self.bottom_terminal_anim.duration(
            if self.bottom_terminal_open {
                self.bottom_terminal_h
            } else {
                0.
            },
            0.,
            cx,
        );
        self.pty_needs_focus = false;
        self.prefs.desktop_mode = mode;
        crate::sync_desktop_mode_theme(
            mode == DesktopMode::Ide,
            self.theme_mode,
            &self.prefs,
            &self.config.chat_dir,
            cx,
        );
        self.save_prefs();
        cx.notify();
    }

    fn activate_ide_editor(&mut self) {
        let selected = self
            .ide_surface
            .active_file
            .as_ref()
            .filter(|path| self.open_code_tabs.contains_key(*path))
            .cloned()
            .or_else(|| self.code_tab_order.last().cloned());
        if self.ide_pending_source_path().is_none() {
            self.ide_surface.active_file.clone_from(&selected);
        }
        self.right_surface = selected.map_or(RightPaneSurface::Files, RightPaneSurface::CodeFile);
    }

    pub(super) fn relocate_conversation_dock(&mut self, workspace: &Path, old: &Path, new: &Path) {
        if let Some(previous) = self.ide_surface.conversation.as_mut()
            && previous.workspace == workspace
            && let RightPaneSurface::CodeFile(path) = &mut previous.dock
            && let Some(destination) = crate::ide_files::relocated(path, old, new)
        {
            *path = destination;
        }
    }

    pub(super) fn open_ide_folder(
        &mut self,
        directory: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ide_active() {
            return;
        }
        let Ok(directory) = directory.canonicalize() else {
            self.notify_warning(
                self.ui_locale
                    .pick("打不开这个文件夹。", "Could not open this folder."),
                cx,
            );
            return;
        };
        if !directory.is_dir() {
            return;
        }
        if self.prefs.ide_workspace.as_ref() != Some(&directory) {
            self.checkpoint_ide_session(cx);
            self.prefs.ide_workspace = Some(directory);
            self.close_launch_profiles();
            self.ide_surface.rename.reset();
            self.ide_surface.formatting = None;
            self.ide_surface.explorer.form = None;
            self.ide_surface.explorer.clear_selected();
            self.ide_surface.active_file = None;
            self.ide_surface.show_changes = false;
            self.ide_surface.workspace_valid_cache = None;
            self.ide_surface.split = None;
            self.ide_surface.split_mirror = None;
            self.ide_surface.split_drag = None;
            self.ide_surface.tab_menu_target = None;
            self.ide_surface.tab_menu_secondary = false;
            self.ide_surface.nav_history.clear();
            self.ide_surface.nav_index = 0;
            self.sync_workspace_panels(window, cx);
            self.activate_ide_editor();
            self.restore_ide_session(window, cx);
            self.refresh_ide_search(cx);
            self.ide_surface.navigation.suspend();
            self.refresh_code_outline(cx);
            self.save_prefs();
        }
        self.refresh_ide_files(cx);
        cx.notify();
    }

    pub(super) fn pick_ide_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.ui_locale.pick("打开项目", "Open Project").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(directory) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_ide_folder(directory, window, cx)
                });
            }
        })
        .detach();
    }

    pub(super) fn refresh_ide_files(&mut self, cx: &mut Context<Self>) {
        self.refresh_ide_explorer(cx);
        let workspace = self.effective_workspace_dir();
        self.bridge.send(KarCommand::RefreshWorkspaceTree {
            workspace: workspace.clone(),
            show_hidden: self.tree_show_hidden,
        });
        self.bridge
            .send(KarCommand::RefreshGitWorkspace { workspace });
    }

    pub(super) fn open_ide_file_view(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.search.hide();
        self.ide_surface.navigation.hide();
        self.ide_surface.plugins_open = false;
        self.ide_surface.sidebar_hidden = false;
        self.ide_surface.show_changes = false;
        cx.notify();
    }

    pub(super) fn open_ide_git_view(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.search.hide();
        self.ide_surface.navigation.hide();
        self.ide_surface.plugins_open = false;
        self.ide_surface.show_changes = true;
        self.git_sub_mode = super::GitSubMode::Changes;
        let workspace = self.effective_workspace_dir();
        self.bridge
            .send(KarCommand::RefreshGitWorkspace { workspace });
        cx.notify();
    }

    pub(super) fn open_ide_goto_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ide_active() || self.active_source_path().is_none() {
            return;
        }
        let loc = self.ui_locale;
        if self.ide_surface.goto_line_input.is_none() {
            let input = cx.new(|cx| {
                let mut ed = Editor::new(
                    loc.pick("跳转到行:列", "Go to line:column"),
                    InputMode::Single,
                    window,
                    cx,
                );
                ed.set_placeholder(loc.pick("输入行号或 行:列（如 42 或 42:8）", "Line or line:col (e.g. 42 or 42:8)"));
                ed.font_size = FS_UI;
                ed
            });
            cx.subscribe_in(&input, window, |wb, ed, event: &EditEvent, window, cx| match event {
                EditEvent::Submitted => {
                    let raw = ed.read(cx).value().to_owned();
                    wb.ide_surface.goto_line_open = false;
                    if !wb.jump_active_source_to_line(&raw, window, cx) {
                        wb.notify_warning(
                            wb.ui_locale
                                .pick("请输入有效的行号（如 42 或 42:8）", "Enter a valid line number (e.g. 42 or 42:8)"),
                            cx,
                        );
                    }
                    cx.notify();
                }
                EditEvent::Escape => wb.close_ide_goto_line(window, cx),
                _ => {}
            })
            .detach();
            self.ide_surface.goto_line_input = Some(input);
        }
        let current = self
            .active_source_cursor_1based(cx)
            .map(|(ln, col)| format!("{ln}:{col}"))
            .unwrap_or_default();
        self.ide_surface.goto_line_open = true;
        if let Some(input) = &self.ide_surface.goto_line_input {
            input.update(cx, |ed, cx| {
                ed.set_value(&current, window, cx);
                ed.focus(window, cx);
                ed.select_all(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn close_ide_goto_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ide_surface.goto_line_open = false;
        if let Some(path) = self.active_source_path() {
            self.focus_source_editor(&path, window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn show_ide_terminal(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.problems.visible = false;
        self.ide_surface.output_visible = false;
        self.hide_test_explorer();
        self.show_terminal_instead_of_debugger();
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(crate) fn ide_output_visible(&self) -> bool {
        self.ide_surface.output_visible
    }

    pub(crate) fn set_ide_output_visible(&mut self, visible: bool) {
        self.ide_surface.output_visible = visible;
    }

    pub(super) fn show_ide_output(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.problems.visible = false;
        self.ide_surface.output_visible = true;
        self.hide_test_explorer();
        self.show_terminal_instead_of_debugger();
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(super) fn record_ide_nav(&mut self, path: &Path) {
        let hist = &mut self.ide_surface.nav_history;
        if let Some(current) = hist.get(self.ide_surface.nav_index)
            && current.as_path() == path
        {
            return;
        }
        if !hist.is_empty() && self.ide_surface.nav_index + 1 < hist.len() {
            hist.truncate(self.ide_surface.nav_index + 1);
        }
        hist.push(path.to_path_buf());
        if hist.len() > 64 {
            hist.remove(0);
        }
        self.ide_surface.nav_index = hist.len().saturating_sub(1);
    }

    pub(super) fn can_ide_nav_back(&self) -> bool {
        !self.ide_surface.nav_history.is_empty() && self.ide_surface.nav_index > 0
    }

    pub(super) fn can_ide_nav_forward(&self) -> bool {
        self.ide_surface.nav_index + 1 < self.ide_surface.nav_history.len()
    }

    pub(super) fn ide_nav_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_ide_nav_back() {
            return;
        }
        self.ide_surface.nav_index -= 1;
        if let Some(path) = self
            .ide_surface
            .nav_history
            .get(self.ide_surface.nav_index)
            .cloned()
        {
            self.ide_surface.show_changes = false;
            self.open_workspace_code_tab(path.clone(), cx);
            self.focus_source_editor(&path, window, cx);
            cx.notify();
        }
    }

    pub(super) fn ide_nav_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_ide_nav_forward() {
            return;
        }
        self.ide_surface.nav_index += 1;
        if let Some(path) = self
            .ide_surface
            .nav_history
            .get(self.ide_surface.nav_index)
            .cloned()
        {
            self.ide_surface.show_changes = false;
            self.open_workspace_code_tab(path.clone(), cx);
            self.focus_source_editor(&path, window, cx);
            cx.notify();
        }
    }

    fn close_ide_tabs_to_right(&mut self, keep: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pos) = self
            .code_tab_order
            .iter()
            .position(|p| p.as_path() == keep)
        else {
            return;
        };
        let to_close: Vec<PathBuf> = self.code_tab_order[pos + 1..].to_vec();
        for path in to_close {
            self.request_ide_close_tab(&path, window, cx);
        }
    }

    fn close_all_ide_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut to_close = self.code_tab_order.clone();
        if let Some(split) = self.ide_surface.split.take() {
            for path in split.secondary_tabs {
                if !to_close.contains(&path) {
                    to_close.push(path);
                }
            }
        }
        self.ide_surface.split_mirror = None;
        self.ide_surface.split_drag = None;
        for path in to_close {
            self.close_workspace_code_tab(&path, window, cx);
        }
    }

    pub(crate) fn ide_split_active(&self) -> bool {
        self.ide_surface.split.is_some()
    }

    pub(crate) fn focus_ide_split_slot(&mut self, slot: usize, cx: &mut Context<Self>) {
        let target = if slot == 0 {
            IdeSplitFocus::Primary
        } else {
            IdeSplitFocus::Secondary
        };
        if let Some(split) = self.ide_surface.split.as_mut()
            && split.active_pane != target
        {
            split.active_pane = target;
            self.ide_surface.active_file = match target {
                IdeSplitFocus::Primary => match &self.right_surface {
                    RightPaneSurface::CodeFile(p) => Some(p.clone()),
                    _ => self.ide_surface.active_file.clone(),
                },
                IdeSplitFocus::Secondary => split.secondary_file.clone(),
            };
            self.refresh_code_outline(cx);
            cx.notify();
        }
    }

    /// Open or switch Visual Studio-style Split Editor (Vertical = 左右分屏, Horizontal = 上下分屏).
    pub(crate) fn split_ide_editor(
        &mut self,
        direction: IdeSplitDirection,
        target: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ide_surface.show_changes = false;
        let primary_file = match &self.right_surface {
            RightPaneSurface::CodeFile(path) => Some(path.clone()),
            _ => self.code_tab_order.last().cloned(),
        };
        let chosen = target
            .or_else(|| {
                if let Some(ref primary) = primary_file {
                    self.code_tab_order
                        .iter()
                        .find(|p| *p != primary)
                        .cloned()
                        .or_else(|| Some(primary.clone()))
                } else {
                    self.code_tab_order.last().cloned()
                }
            });
        let Some(secondary_path) = chosen else {
            self.notify_toast(
                self.ui_locale
                    .pick("请先打开至少一个代码文件再分屏", "Open a file before splitting the editor"),
                cx,
            );
            return;
        };

        if let Some(split) = self.ide_surface.split.as_mut() {
            split.direction = direction;
            if !split.secondary_tabs.contains(&secondary_path) {
                split.secondary_tabs.push(secondary_path.clone());
            }
            split.secondary_file = Some(secondary_path.clone());
            split.active_pane = IdeSplitFocus::Secondary;
        } else {
            self.ide_surface.split = Some(IdeSplitState {
                direction,
                secondary_file: Some(secondary_path.clone()),
                secondary_tabs: vec![secondary_path.clone()],
                ratio: 0.5,
                active_pane: IdeSplitFocus::Secondary,
            });
        }
        self.ide_surface.active_file = Some(secondary_path.clone());
        if !self.open_code_tabs.contains_key(&secondary_path) {
            self.request_workspace_file_read(secondary_path.clone());
        } else if primary_file.as_ref() != Some(&secondary_path) {
            self.focus_source_editor(&secondary_path, window, cx);
        }
        self.refresh_code_outline(cx);
        cx.notify();
    }

    pub(crate) fn toggle_ide_split_direction(&mut self, cx: &mut Context<Self>) {
        if let Some(split) = self.ide_surface.split.as_mut() {
            split.direction = match split.direction {
                IdeSplitDirection::Vertical => IdeSplitDirection::Horizontal,
                IdeSplitDirection::Horizontal => IdeSplitDirection::Vertical,
            };
            cx.notify();
        }
    }

    pub(crate) fn swap_ide_split_panes(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.ide_surface.split.as_mut() else {
            return;
        };
        let primary_file = match &self.right_surface {
            RightPaneSurface::CodeFile(p) => Some(p.clone()),
            _ => None,
        };
        let secondary_file = split.secondary_file.take();
        std::mem::swap(&mut self.code_tab_order, &mut split.secondary_tabs);
        if let Some(sec) = secondary_file {
            self.right_surface = RightPaneSurface::CodeFile(sec);
        }
        split.secondary_file = primary_file;
        split.active_pane = match split.active_pane {
            IdeSplitFocus::Primary => IdeSplitFocus::Secondary,
            IdeSplitFocus::Secondary => IdeSplitFocus::Primary,
        };
        self.ide_surface.split_mirror = None;
        self.refresh_code_outline(cx);
        cx.notify();
    }

    pub(crate) fn close_ide_split(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.ide_surface.split.take() else {
            return;
        };
        self.ide_surface.split_mirror = None;
        self.ide_surface.split_drag = None;
        for tab in split.secondary_tabs {
            if !self.code_tab_order.contains(&tab) {
                self.code_tab_order.push(tab);
            }
        }
        if !matches!(self.right_surface, RightPaneSurface::CodeFile(_))
            && let Some(fallback) = split.secondary_file.or_else(|| self.code_tab_order.last().cloned())
        {
            self.right_surface = RightPaneSurface::CodeFile(fallback);
        }
        self.ide_surface.active_file = match &self.right_surface {
            RightPaneSurface::CodeFile(p) => Some(p.clone()),
            _ => None,
        };
        self.refresh_code_outline(cx);
        cx.notify();
    }

    fn close_ide_split_tab(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let also_in_primary = self.code_tab_order.iter().any(|p| p.as_path() == path);
        if also_in_primary {
            if let Some(split) = self.ide_surface.split.as_mut() {
                split.secondary_tabs.retain(|p| p.as_path() != path);
                if split.secondary_file.as_deref() == Some(path) {
                    split.secondary_file = split.secondary_tabs.last().cloned();
                }
                if split.secondary_tabs.is_empty() {
                    self.ide_surface.split = None;
                    self.ide_surface.split_mirror = None;
                    self.ide_surface.split_drag = None;
                }
            }
            if self
                .ide_surface
                .split_mirror
                .as_ref()
                .is_some_and(|m| m.path.as_path() == path)
            {
                self.ide_surface.split_mirror = None;
            }
            self.refresh_code_outline(cx);
            cx.notify();
        } else {
            self.close_workspace_code_tab(path, window, cx);
        }
    }

    pub(super) fn sync_split_mirror_from_primary(
        &mut self,
        change_key: &(PathBuf, PathBuf),
        _editor: &Entity<gpui_kit::component::input::EditorState>,
        cx: &mut Context<Self>,
    ) {
        if self.ide_surface.syncing_split_mirror {
            return;
        }
        if self
            .ide_surface
            .split_mirror
            .as_ref()
            .is_some_and(|m| m.workspace == change_key.0 && m.path == change_key.1)
        {
            cx.notify();
        }
    }

    /// Lazily create or synchronize a secondary live `EditorState` mirror when both
    /// split panes view the exact same file, allowing independent scrolling with live edits.
    fn ensure_ide_split_mirror(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<gpui_kit::component::input::EditorState>> {
        use gpui_kit::component::input::RopeExt as _;
        let primary_editor = self.source_editor(path)?;
        let workspace = self.panel_workspace.clone();
        let primary_text = primary_editor.read(cx).value().to_string();

        if let Some(existing) = self.ide_surface.split_mirror.as_ref()
            && existing.workspace == workspace
            && existing.path == path
        {
            let mirror = existing.editor.clone();
            if !self.ide_surface.syncing_split_mirror
                && mirror.read(cx).value().as_ref() != primary_text.as_str()
            {
                self.ide_surface.syncing_split_mirror = true;
                let prev_cursor = mirror.read(cx).cursor_position();
                mirror.update(cx, |ed, cx| {
                    ed.set_value(primary_text, window, cx);
                    let max_line = ed.text().lines_len().saturating_sub(1) as u32;
                    let clamped_line = prev_cursor.line.min(max_line);
                    ed.set_cursor_position(
                        gpui_kit::component::input::Position::new(clamped_line, prev_cursor.character),
                        window,
                        cx,
                    );
                });
                self.ide_surface.syncing_split_mirror = false;
            }
            return Some(mirror);
        }

        let language = self
            .open_code_tabs
            .get(path)
            .map(|p| p.language.clone())
            .unwrap_or_else(|| crate::ide_highlight::detect_language(path));
        let word_wrap = self.prefs.ide_word_wrap;
        let show_ws = self.prefs.ide_show_whitespaces;
        let mirror = cx.new(|cx| {
            let mut input = gpui_kit::component::input::EditorState::new(window, cx)
                .line_number(true)
                .folding(true)
                .indent_guides(true)
                .searchable(true)
                .soft_wrap(word_wrap)
                .show_whitespaces(show_ws);
            crate::ide_highlight::configure_new_editor_highlighter(&mut input, &language, cx);
            input.set_value(primary_text, window, cx);
            input
        });
        let target_path = path.to_path_buf();
        let sub = cx.subscribe_in(
            &mirror,
            window,
            move |this, mirror_ed, event: &gpui_kit::component::input::InputEvent, window, cx| {
                if !matches!(event, gpui_kit::component::input::InputEvent::Change)
                    || this.ide_surface.syncing_split_mirror
                {
                    return;
                }
                let updated = mirror_ed.read(cx).value().to_string();
                if let Some(primary) = this.source_editor(&target_path)
                    && primary.read(cx).value().as_ref() != updated.as_str()
                {
                    this.ide_surface.syncing_split_mirror = true;
                    primary.update(cx, |ed, cx| ed.replace_all(updated, window, cx));
                    this.ide_surface.syncing_split_mirror = false;
                }
            },
        );
        self.ide_surface.split_mirror = Some(SplitMirrorEditor {
            workspace,
            path: path.to_path_buf(),
            editor: mirror.clone(),
            _changes: sub,
        });
        Some(mirror)
    }

    /// Clean brand wordmark in the sidebar / KDE top header slot.
    pub(crate) fn render_brand_title(&self, s: &StudioPalette) -> Div {
        div()
            .h(px(28.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .flex_none()
            .child(
                div()
                    .text_size(s.font_size(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink)
                    .child("Kwork"),
            )
            .when(self.ide_active(), |row| {
                row.child(
                    div()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(s.soft)
                        .border_1()
                        .border_color(s.line_soft)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child("KDE"),
                )
            })
    }

    /// Sculpted one-click Kwork <-> KDE mode toggle anchored in the Activity Bar directly above Settings.
    pub(crate) fn render_activity_mode_toggle(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let in_ide = self.ide_active();
        let loc = self.ui_locale;
        let next_mode = if in_ide {
            DesktopMode::Kwork
        } else {
            DesktopMode::Ide
        };
        let tip = if in_ide {
            loc.pick("切换回 Kwork 对话", "Switch to Kwork")
        } else {
            loc.pick("切换到 KDE 工作台", "Switch to KDE")
        };
        let glyph = if in_ide {
            render_switch_to_kwork_icon(ICON, s.text)
        } else {
            render_switch_to_ide_icon(ICON, s.text)
        };
        div()
            .debug_selector(|| "desktop-mode-switch".into())
            .flex_none()
            .child(
                Tactile::ghost(
                    if in_ide {
                        "ide-activity-switch-kwork"
                    } else {
                        "kwork-activity-switch-ide"
                    },
                    s,
                )
                .size(px(if in_ide { CTRL_SM_H } else { 31. }))
                .radius(R_SM)
                .flex_none()
                .justify_center()
                .tip(tip)
                .aria(tip)
                .child(glyph)
                .on_press(cx, move |this, window, cx| {
                    this.set_desktop_mode(next_mode, window, cx);
                }),
            )
    }

    /// Silky 120fps crossfade + subtle directional micro-glide when transitioning between Kwork and KDE.
    ///
    /// Keeps the exact same wrapper element hierarchy (`kwork-mode-transition-host` ->
    /// `kwork-mode-transition-body`) both during and after the transition so GPUI never
    /// invalidates child `GlobalElementId`s (preventing `arrive()` / keyed-state replay flashes
    /// at the end of the animation).
    pub(crate) fn wrap_desktop_mode_transition(
        &self,
        content: AnyElement,
        to_bg: Hsla,
        accent: Hsla,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        const MODE_TRANSITION_SECS: f32 = 0.24;
        let age = self
            .ide_surface
            .mode_transition_clock
            .time(MODE_TRANSITION_SECS, window, cx);
        let animating = age < MODE_TRANSITION_SECS;
        let (backdrop, dy, content_alpha, veil_alpha, sheen_alpha, sweep, from_bg) = if animating {
            let raw = (age / MODE_TRANSITION_SECS).clamp(0., 1.);
            let ease = standard_ease(raw);
            let dissolve = (1.0 - (1.0 - raw).powi(3)).clamp(0., 1.);
            let from_bg = self.ide_surface.mode_transition_from_bg.unwrap_or(to_bg);
            let dir = self.ide_surface.mode_transition_dir;
            let backdrop = pro_mix_color(from_bg, to_bg, ease);
            let dy = 6.0 * dir * (1.0 - ease);
            let content_alpha = (0.35 + 0.65 * ease).clamp(0., 1.);
            let veil_alpha = ((1.0 - dissolve) * 0.28).clamp(0., 1.);
            let sheen_alpha = ((1.0 - ease) * 0.55).clamp(0., 1.);
            let sweep = (0.14 + 0.86 * ease).clamp(0., 1.);
            (backdrop, dy, content_alpha, veil_alpha, sheen_alpha, sweep, from_bg)
        } else {
            (to_bg, 0., 1., 0., 0., 1., to_bg)
        };

        div()
            .id("kwork-mode-transition-host")
            .size_full()
            .relative()
            .overflow_hidden()
            .when(animating, |host| host.bg(backdrop))
            .child(
                div()
                    .id("kwork-mode-transition-body")
                    .size_full()
                    .relative()
                    .when(animating, |body| body.top(px(dy)).opacity(content_alpha))
                    .child(content),
            )
            .when(animating && veil_alpha > 0.004, |host| {
                host.child(div().absolute().inset_0().bg(from_bg.opacity(veil_alpha)))
            })
            .when(animating && sheen_alpha > 0.004, |host| {
                host.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h(px(2.))
                        .w(relative(sweep))
                        .bg(accent.opacity(sheen_alpha)),
                )
            })
            .into_any_element()
    }

    #[cfg(test)]
    pub(super) fn handle_ide_keyboard(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ev = KeyDownEvent {
            keystroke: Keystroke {
                key: key.into(),
                modifiers: Modifiers {
                    platform: cfg!(target_os = "macos"),
                    control: !cfg!(target_os = "macos"),
                    alt: false,
                    shift,
                    function: false,
                },
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        };
        self.handle_ide_keystroke(&ev, window, cx)
    }

    pub(super) fn handle_ide_keystroke(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.command_palette_open || ev.is_held {
            return false;
        }
        let editor_focused = self.focused_source_editor(window, cx);
        let debugging_active = self.debugger_is_running_here();
        let Some(action) = resolve_ide_keystroke(
            self.prefs.ide_keymap,
            &ev.keystroke,
            editor_focused,
            debugging_active,
        ) else {
            return false;
        };
        match action {
            IdeAction::QuickOpenFile | IdeAction::FindAction => {
                self.toggle_command_palette(window, cx);
            }
            IdeAction::FileStructure => {
                self.ide_surface.plugins_open = false;
                self.open_code_navigation(NavigationMode::Outline, cx);
            }
            IdeAction::GoToDefinition => {
                self.go_to_definition_active_source(window, cx);
            }
            IdeAction::FindUsages => {
                self.ide_surface.plugins_open = false;
                self.open_code_navigation(NavigationMode::References, cx);
            }
            IdeAction::RenameSymbol => {
                if self.focused_ide_file_tree(window, cx) {
                    self.open_ide_rename_entry(window, cx);
                } else {
                    self.open_symbol_rename(window, cx);
                }
            }
            IdeAction::FormatCode => {
                self.format_ide_source(window, cx);
            }
            IdeAction::FindInFiles => {
                self.ide_surface.plugins_open = false;
                self.open_ide_search(window, cx);
            }
            IdeAction::GoToLine => {
                self.open_ide_goto_line(window, cx);
            }
            IdeAction::DuplicateLine => {
                return self.duplicate_active_source_line(window, cx);
            }
            IdeAction::DeleteLine => {
                return self.delete_active_source_line(window, cx);
            }
            IdeAction::ToggleLineComment => {
                return self.toggle_active_source_comment(window, cx);
            }
            IdeAction::MoveLineUp => {
                return self.move_active_source_line(true, window, cx);
            }
            IdeAction::MoveLineDown => {
                return self.move_active_source_line(false, window, cx);
            }
            IdeAction::ToggleExplorer => {
                if self.ide_surface.show_changes
                    || self.ide_surface.search.visible
                    || self.ide_surface.navigation.mode.is_some()
                    || self.ide_surface.plugins_open
                {
                    self.open_ide_file_view(cx);
                } else {
                    self.ide_surface.sidebar_hidden = !self.ide_surface.sidebar_hidden;
                    cx.notify();
                }
            }
            IdeAction::OpenProblems => {
                self.open_ide_problems(cx);
            }
            IdeAction::ToggleTerminal => {
                self.toggle_bottom_terminal(cx);
            }
            IdeAction::OpenGitChanges => {
                if self.ide_surface.show_changes {
                    self.open_ide_file_view(cx);
                } else {
                    self.open_ide_git_view(cx);
                }
            }
            IdeAction::BuildProject => {
                self.build_selected_workspace(cx);
            }
            IdeAction::RunProject => {
                self.run_ide_project(cx);
            }
            IdeAction::DebugStartOrContinue => {
                self.debug_or_continue(cx);
            }
            IdeAction::DebugStop => {
                self.stop_ide_debug(cx);
            }
            IdeAction::DebugToggleBreakpoint => {
                if self.active_source_path().is_some() {
                    self.toggle_source_breakpoint(cx);
                }
            }
            IdeAction::DebugStepOver => {
                self.debug_step_over(cx);
            }
            IdeAction::DebugStepInto => {
                self.debug_step_into(cx);
            }
            IdeAction::DebugStepOut => {
                self.debug_step_out(cx);
            }
            IdeAction::Save => {
                if let Some(source) = self.active_source_path() {
                    self.save_workspace_source(&source, cx);
                }
            }
            IdeAction::SaveAll => {
                self.save_all_workspace_sources(cx);
            }
            IdeAction::CloseTab => {
                self.close_active_ide_tab(window, cx);
            }
            IdeAction::NewFile => {
                self.open_ide_create_entry(EntryKind::File, window, cx);
            }
            IdeAction::OpenFolder => {
                self.pick_ide_folder(window, cx);
            }
            IdeAction::OpenSettings => {
                self.toggle_settings(crate::ui_settings::SettingsTab::General, cx);
            }
            IdeAction::OpenPlugins => {
                self.toggle_ide_plugins_panel(cx);
            }
        }
        true
    }

    fn render_ide_goto_line_modal(
        &self,
        ide_theme: &crate::ide_theme::IdeThemePlugin,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.ide_surface.goto_line_open {
            return div().into_any_element();
        }
        let Some(input) = self.ide_surface.goto_line_input.clone() else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let card = div()
            .id("ide-goto-line-card")
            .w(px(340.))
            .rounded(px(R_MODAL))
            .border_1()
            .border_color(s.line_strong)
            .bg(s.card)
            .shadow(ide_theme.floating_shadow())
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick("跳转到行", "Go to Line")),
                    )
                    .child(
                        div()
                            .text_size(px(FS_TAG))
                            .text_color(s.muted)
                            .child(self.prefs.ide_keymap.hint(IdeAction::GoToLine)),
                    ),
            )
            .child(
                div()
                    .h(px(30.))
                    .px(px(9.))
                    .rounded(px(R_CTRL))
                    .border_1()
                    .border_color(s.primary.opacity(0.65))
                    .bg(s.surface)
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(input)),
            );
        div()
            .id("ide-goto-line-backdrop")
            .absolute()
            .inset_0()
            .bg(hsla(0., 0., 0., if s.dark { 0.36 } else { 0.14 }))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(74.))
            .on_mouse_down(MouseButton::Left, cx.listener(|wb, _, window, cx| {
                wb.close_ide_goto_line(window, cx);
            }))
            .child(arrive(card, "ide-goto-line-in", 0, 8., cx))
            .into_any_element()
    }

    fn close_active_ide_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ide_surface.is_secondary_split_active()
            && let Some(path) = self
                .ide_surface
                .split
                .as_ref()
                .and_then(|sp| sp.secondary_file.clone())
        {
            self.close_ide_split_tab(&path, window, cx);
            return;
        }
        if let RightPaneSurface::CodeFile(path) = self.right_surface.clone() {
            self.request_ide_close_tab(&path, window, cx);
        }
    }

    fn request_ide_close_tab(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let also_in_secondary = self
            .ide_surface
            .split
            .as_ref()
            .is_some_and(|sp| sp.secondary_tabs.iter().any(|p| p.as_path() == path));
        if also_in_secondary {
            self.code_tab_order.retain(|p| p.as_path() != path);
            if self
                .ide_surface
                .split_mirror
                .as_ref()
                .is_some_and(|m| m.path.as_path() == path)
            {
                self.ide_surface.split_mirror = None;
            }
            if self.right_surface == RightPaneSurface::CodeFile(path.to_path_buf()) {
                if let Some(next_primary) = self.code_tab_order.last().cloned() {
                    self.right_surface = RightPaneSurface::CodeFile(next_primary);
                } else if let Some(promoted) = self
                    .ide_surface
                    .promote_secondary_split_to_primary(&mut self.code_tab_order)
                {
                    self.right_surface = RightPaneSurface::CodeFile(promoted);
                }
            }
            self.ide_surface.active_file = self.active_source_path().or_else(|| {
                match &self.right_surface {
                    RightPaneSurface::CodeFile(p) => Some(p.clone()),
                    _ => None,
                }
            });
            self.refresh_code_outline(cx);
            cx.notify();
            return;
        }
        self.close_workspace_code_tab(path, window, cx);
    }

    fn close_other_ide_tabs(&mut self, keep: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let to_close: Vec<PathBuf> = self
            .code_tab_order
            .iter()
            .filter(|p| p.as_path() != keep)
            .cloned()
            .collect();
        for path in to_close {
            self.request_ide_close_tab(&path, window, cx);
        }
    }

    pub(super) fn reorder_ide_activity_bar(
        &mut self,
        from: IdeActivityItem,
        to: IdeActivityItem,
        cx: &mut Context<Self>,
    ) {
        if reorder_ide_activity_item(&mut self.prefs.ide_activity_order, from, to) {
            self.save_prefs();
            cx.notify();
        }
    }

    pub(super) fn move_ide_activity_bar_to_end(
        &mut self,
        from: IdeActivityItem,
        cx: &mut Context<Self>,
    ) {
        self.prefs.ide_activity_order =
            normalize_ide_activity_order(&self.prefs.ide_activity_order);
        if let Some(&last) = self.prefs.ide_activity_order.last()
            && last != from
            && reorder_ide_activity_item(&mut self.prefs.ide_activity_order, from, last)
        {
            self.save_prefs();
            cx.notify();
        }
    }

    pub(super) fn reset_ide_activity_bar_order(&mut self, cx: &mut Context<Self>) {
        let default = default_ide_activity_order();
        if self.prefs.ide_activity_order != default {
            self.prefs.ide_activity_order = default;
            self.save_prefs();
            self.notify_toast(
                self.ui_locale
                    .pick("已恢复活动栏默认顺序", "Reset Activity Bar order"),
                cx,
            );
            cx.notify();
        }
    }

    pub(super) fn render_ide_surface(
        &mut self,
        base_s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ide_theme = cx
            .try_global::<crate::ActiveIdeTheme>()
            .map(|g| g.0.clone())
            .unwrap_or_else(crate::ide_theme::atom_one_dark);
        let ide_palette = if let Some((ref cid, cdark, ref cpal)) = self.ide_surface.cached_palette
            && cid == &ide_theme.id
            && cdark == base_s.dark
            && (f32::from(cpal.font_size(14.)) - f32::from(base_s.font_size(14.))).abs()
                < f32::EPSILON
        {
            *cpal
        } else {
            let computed = ide_theme.studio_palette(base_s);
            self.ide_surface.cached_palette =
                Some((ide_theme.id.clone(), base_s.dark, computed));
            computed
        };
        let s = &ide_palette;
        let loc = self.ui_locale;
        let keymap = self.prefs.ide_keymap;
        let width = f32::from(window.viewport_size().width);
        let height = f32::from(window.viewport_size().height);
        let compact = width < 720.;
        let workspace = self.effective_workspace_dir();
        let problems_panel_open = self.bottom_terminal_open && self.ide_surface.problems.visible;
        let problems = if problems_panel_open {
            Some(self.ide_problems(cx))
        } else {
            None
        };
        let (problem_errors, problem_warnings, problem_total) = if let Some(ref rows) = problems {
            Self::problem_row_counts(rows)
        } else {
            self.ide_problem_counts(cx)
        };
        let project = workspace
            .file_name()
            .unwrap_or(workspace.as_os_str())
            .to_string_lossy()
            .into_owned();
        let valid = match &self.ide_surface.workspace_valid_cache {
            Some((cached_ws, ok)) if cached_ws == &workspace => *ok,
            _ => {
                let ok = workspace.is_dir();
                self.ide_surface.workspace_valid_cache = Some((workspace.clone(), ok));
                ok
            }
        };
        if valid {
            self.ensure_ide_explorer(&workspace, window, cx);
        }
        let branch = self.git_snapshot.current_branch.clone();
        let editor_file = match &self.right_surface {
            RightPaneSurface::CodeFile(path) => Some(path.clone()),
            _ => None,
        };
        let loading_file = self.ide_pending_source_path().map(|path| {
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            format!("{} {name}…", loc.pick("正在打开", "Opening"))
        });
        let nav_visible = !self.ide_surface.sidebar_hidden;
        let search_visible = self.ide_surface.search.visible;
        let navigation_visible = self.ide_surface.navigation.mode.is_some();
        let plugins_visible = self.ide_surface.plugins_open;
        let any_side_panel = search_visible || navigation_visible || plugins_visible || nav_visible;
        let explorer_w = if compact {
            (width * 0.34).clamp(130., 194.)
        } else {
            self.prefs.ide_explorer_w.clamp(190., 400.)
        };
        let pane_w = width - if any_side_panel { explorer_w + 44. } else { 44. };
        let pane_h = (height
            - 96.
            - if self.bottom_terminal_open {
                self.bottom_terminal_h.min((height - 124.).max(148.))
            } else {
                0.
            })
        .max(160.);
        let split_info = (!self.ide_surface.show_changes)
            .then(|| {
                self.ide_surface.split.as_ref().map(|sp| {
                    (
                        sp.direction,
                        sp.ratio.clamp(0.22, 0.78),
                        sp.active_pane,
                        sp.secondary_file.clone(),
                        sp.secondary_tabs.clone(),
                    )
                })
            })
            .flatten();
        let primary_pane_w = match &split_info {
            Some((IdeSplitDirection::Vertical, ratio, _, _, _)) => (pane_w * *ratio).max(200.),
            _ => pane_w,
        };
        let secondary_pane_w = match &split_info {
            Some((IdeSplitDirection::Vertical, ratio, _, _, _)) => {
                (pane_w * (1. - *ratio)).max(200.)
            }
            _ => pane_w,
        };
        let body = if self.ide_surface.show_changes {
            self.render_git_workbench_body(pane_w, s, window, cx)
        } else if let Some(path) = &editor_file {
            self.render_workspace_code_tab_body_in_pane(path, primary_pane_w, 0, None, s, window, cx)
        } else {
            self.render_ide_start(valid, &project, s, cx)
        };
        let secondary_body = if let Some((_, _, _, Some(ref sec_path), _)) = split_info {
            let mirror = if editor_file.as_ref() == Some(sec_path) {
                self.ensure_ide_split_mirror(sec_path, window, cx)
            } else {
                None
            };
            Some(self.render_workspace_code_tab_body_in_pane(
                sec_path,
                secondary_pane_w,
                1,
                mirror,
                s,
                window,
                cx,
            ))
        } else {
            None
        };

        let debugging = self.debugger_is_running_here();
        let debug_running = self.debugger_is_actively_running_here();
        let paused = self.debugger_is_paused_here();
        let building = self.is_build_task_running_here();
        let quick_open_hint = keymap.hint(IdeAction::QuickOpenFile);
        let build_hint = keymap.hint(IdeAction::BuildProject);
        let debug_hint = keymap.hint(IdeAction::DebugStartOrContinue);
        let run_hint = keymap.hint(IdeAction::RunProject);
        let stop_hint = keymap.hint(IdeAction::DebugStop);
        let step_over_hint = keymap.hint(IdeAction::DebugStepOver);
        let step_into_hint = keymap.hint(IdeAction::DebugStepInto);
        let step_out_hint = keymap.hint(IdeAction::DebugStepOut);
        let save_hint = keymap.hint(IdeAction::Save);
        let save_all_hint = keymap.hint(IdeAction::SaveAll);
        let format_hint = keymap.hint(IdeAction::FormatCode);
        let comment_hint = keymap.hint(IdeAction::ToggleLineComment);
        let find_files_hint = keymap.hint(IdeAction::FindInFiles);
        let active_source = self.active_source_path();
        let any_dirty = self.open_code_tabs.keys().any(|p| self.source_is_dirty(p));
        let active_dirty = active_source
            .as_ref()
            .is_some_and(|p| self.source_is_dirty(p));
        let has_editor = active_source
            .as_ref()
            .is_some_and(|p| self.source_editor(p).is_some() && !self.source_shows_diff(p));
        let split_dir = split_info.as_ref().map(|(d, _, _, _, _)| *d);
        let show_menus = width >= 980.;

        let toolbar = titlebar_row(window)
            .pl(px(macos_traffic_pad(window)))
            .pr(px(12.))
            .gap(px(5.))
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.tray)
            .child(self.render_brand_title(s))
            .child(div().w(px(1.)).h(px(16.)).flex_none().bg(s.line))
            .child(if compact {
                icon_button_sm(
                    "ide-choose-project",
                    ProIcon::Folder,
                    loc.pick("打开本地文件夹", "Open local folder"),
                    s,
                )
                .on_press(cx, |this, window, cx| this.pick_ide_folder(window, cx))
                .into_any_element()
            } else {
                Tactile::ghost("ide-choose-project", s)
                    .h(px(26.))
                    .px(px(7.))
                    .gap(px(5.))
                    .max_w(px(180.))
                    .aria(loc.pick("打开本地文件夹", "Open local folder"))
                    .child(pro_icon(ProIcon::Folder, 13.5, s.primary))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .child(project.clone()),
                    )
                    .child(pro_icon(ProIcon::ChevronDown, 10., s.muted))
                    .on_press(cx, |this, window, cx| this.pick_ide_folder(window, cx))
                    .into_any_element()
            })
            .when(show_menus, |bar| {
                bar.child(div().w(px(1.)).h(px(15.)).flex_none().bg(s.line_soft))
                    .child(self.render_vs_menu_bar(
                        s,
                        valid,
                        has_editor,
                        active_dirty,
                        any_dirty,
                        debugging,
                        debug_running,
                        paused,
                        cx,
                    ))
            })
            .child(div().flex_1().min_w_0())
            .child(if compact {
                icon_button_sm(
                    "ide-command-palette",
                    ProIcon::Search,
                    format!(
                        "{} · {quick_open_hint}",
                        loc.pick("搜索命令和文件", "Search commands and files")
                    ),
                    s,
                )
                .on_press(cx, |this, window, cx| {
                    this.toggle_command_palette(window, cx)
                })
                .into_any_element()
            } else {
                Tactile::soft("ide-command-palette", s)
                    .h(px(25.))
                    .w(px(if show_menus { 215. } else { 240. }))
                    .px(px(8.))
                    .gap(px(6.))
                    .radius(R_SM)
                    .outlined(s.line_soft, s.line_strong)
                    .justify_between()
                    .aria(format!(
                        "{} · {quick_open_hint}",
                        loc.pick("搜索文件与命令", "Search files and commands")
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .min_w_0()
                            .child(pro_icon(ProIcon::Search, 12., s.muted))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .text_color(s.muted)
                                    .child(loc.pick("搜索代码、文件与命令…", "Search code, files & actions…")),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(4.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(s.surface)
                            .text_size(px(10.))
                            .text_color(s.muted)
                            .child(quick_open_hint),
                    )
                    .on_press(cx, |this, window, cx| {
                        this.toggle_command_palette(window, cx)
                    })
                    .into_any_element()
            })
            .child(
                icon_button_sm(
                    "ide-title-toggle-sidebar",
                    ProIcon::SidebarLeft,
                    format!(
                        "{} · {}",
                        loc.pick("切换左侧面板", "Toggle side panel"),
                        keymap.hint(IdeAction::ToggleExplorer)
                    ),
                    s,
                )
                .lit(any_side_panel)
                .on_press(cx, |this, _, cx| {
                    if this.ide_surface.sidebar_hidden
                        && !this.ide_surface.search.visible
                        && this.ide_surface.navigation.mode.is_none()
                        && !this.ide_surface.plugins_open
                    {
                        this.ide_surface.sidebar_hidden = false;
                    } else if this.ide_surface.search.visible
                        || this.ide_surface.navigation.mode.is_some()
                        || this.ide_surface.plugins_open
                    {
                        this.ide_surface.search.hide();
                        this.ide_surface.navigation.hide();
                        this.ide_surface.plugins_open = false;
                        this.ide_surface.sidebar_hidden = true;
                    } else {
                        this.ide_surface.sidebar_hidden = true;
                    }
                    cx.notify();
                }),
            )
            .child(
                icon_button_sm(
                    "ide-title-toggle-bottom",
                    ProIcon::PanelBottom,
                    format!(
                        "{} · {}",
                        loc.pick("切换底部面板", "Toggle bottom panel"),
                        keymap.hint(IdeAction::ToggleTerminal)
                    ),
                    s,
                )
                .lit(self.bottom_terminal_open)
                .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx)),
            );

        // Visual Studio Standard Toolbar (Navigation, File/Save, Edit, Build Config, Launch Target, Debug/Run Controls)
        let save_target = active_source.clone();
        let build_cfg_label = if self.prefs.ide_build_release {
            "Release"
        } else {
            "Debug"
        };
        let build_cfg_menu = {
            let menu = Menu::IdeBuildConfig;
            let open = self.open_menu == Some(menu);
            let rows = if open {
                [
                    (false, "Debug", loc.pick("调试符号 · 适合断点单步", "Debug symbols · breakpoints")),
                    (true, "Release", loc.pick("优化构建 · 适合性能测试", "Optimized · production build")),
                ]
                .into_iter()
                .enumerate()
                .map(|(idx, (is_rel, label, desc))| {
                    menu_icon_item(("ide-cfg", idx), ProIcon::Sliders, label, s)
                        .tip(desc)
                        .when(self.prefs.ide_build_release == is_rel, |r| r.child(menu_check(s)))
                        .on_press(cx, move |this, _, cx| {
                            this.prefs.ide_build_release = is_rel;
                            this.save_prefs();
                            this.close_menu(cx);
                            cx.notify();
                        })
                        .into_any_element()
                })
                .collect()
            } else {
                Vec::new()
            };
            let trigger = Tactile::soft("ide-build-config", s)
                .h(px(23.))
                .px(px(7.))
                .gap(px(4.))
                .radius(4.)
                .outlined(s.line_soft, s.line_strong)
                .lit(open)
                .text_size(px(FS_TAG))
                .font_weight(FontWeight::MEDIUM)
                .tip(loc.pick("解决方案配置 (Debug / Release)", "Solution Configuration (Debug / Release)"))
                .child(build_cfg_label)
                .child(pro_icon(ProIcon::ChevronDown, 9.5, s.muted))
                .on_press(cx, move |this, _, cx| this.toggle_menu(menu, cx));
            if open {
                menu_host(
                    trigger,
                    self.render_menu(menu, MenuPlacement::BelowStart, 148., rows, s, cx),
                )
            } else {
                div().child(trigger)
            }
        };
        let vs_toolbar = div()
            .h(px(31.))
            .flex_none()
            .px(px(10.))
            .gap(px(3.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.stage)
            // Navigation Back / Forward
            .child(
                icon_button_sm(
                    "ide-tb-nav-back",
                    ProIcon::ArrowLeft,
                    loc.pick("向后导航 · ⌃-", "Navigate Backward · ⌃-"),
                    s,
                )
                .size(px(24.))
                .disabled(!self.can_ide_nav_back())
                .on_press(cx, |this, window, cx| this.ide_nav_back(window, cx)),
            )
            .child(
                icon_button_sm(
                    "ide-tb-nav-forward",
                    ProIcon::ArrowRight,
                    loc.pick("向前导航 · ⌃⇧-", "Navigate Forward · ⌃⇧-"),
                    s,
                )
                .size(px(24.))
                .disabled(!self.can_ide_nav_forward())
                .on_press(cx, |this, window, cx| this.ide_nav_forward(window, cx)),
            )
            .child(div().w(px(1.)).h(px(15.)).mx(px(3.)).flex_none().bg(s.line_soft))
            // File & Save Cluster
            .child(
                Tactile::ghost("ide-tb-new-file", s)
                    .size(px(24.))
                    .justify_center()
                    .disabled(!valid)
                    .tip(loc.pick("新建文件 · ⌘N", "New File · ⌘N"))
                    .child(render_vs_new_file_icon(14., s.muted))
                    .on_press(cx, |this, window, cx| {
                        this.open_ide_create_entry(EntryKind::File, window, cx)
                    }),
            )
            .child(
                Tactile::ghost("ide-tb-save", s)
                    .size(px(24.))
                    .justify_center()
                    .disabled(!active_dirty)
                    .tip(format!("{} · {save_hint}", loc.pick("保存当前文件", "Save")))
                    .child(render_vs_save_icon(
                        13.5,
                        if active_dirty { s.primary } else { s.muted },
                    ))
                    .on_press(cx, move |this, _, cx| {
                        if let Some(ref path) = save_target {
                            this.save_workspace_source(path, cx);
                        }
                    }),
            )
            .child(
                Tactile::ghost("ide-tb-save-all", s)
                    .size(px(24.))
                    .justify_center()
                    .disabled(!any_dirty)
                    .tip(format!("{} · {save_all_hint}", loc.pick("全部保存", "Save All")))
                    .child(render_vs_save_all_icon(
                        14.,
                        if any_dirty { s.primary } else { s.muted },
                    ))
                    .on_press(cx, |this, _, cx| this.save_all_workspace_sources(cx)),
            )
            .when(!compact, |bar| {
                bar.child(div().w(px(1.)).h(px(15.)).mx(px(3.)).flex_none().bg(s.line_soft))
                    // Edit Cluster: Undo, Redo, Comment, Format
                    .child(
                        Tactile::ghost("ide-tb-undo", s)
                            .size(px(24.))
                            .justify_center()
                            .disabled(!has_editor)
                            .tip(loc.pick("撤销 · ⌘Z", "Undo · ⌘Z"))
                            .child(render_vs_undo_icon(13.5, s.muted))
                            .on_press(cx, |this, window, cx| this.dispatch_editor_undo(window, cx)),
                    )
                    .child(
                        Tactile::ghost("ide-tb-redo", s)
                            .size(px(24.))
                            .justify_center()
                            .disabled(!has_editor)
                            .tip(loc.pick("重做 · ⌘⇧Z", "Redo · ⌘⇧Z"))
                            .child(render_vs_redo_icon(13.5, s.muted))
                            .on_press(cx, |this, window, cx| this.dispatch_editor_redo(window, cx)),
                    )
                    .child(
                        Tactile::ghost("ide-tb-comment", s)
                            .size(px(24.))
                            .justify_center()
                            .disabled(!has_editor)
                            .tip(format!(
                                "{} · {comment_hint}",
                                loc.pick("注释/取消注释行", "Toggle Line Comment")
                            ))
                            .child(render_vs_comment_icon(13., s.muted))
                            .on_press(cx, |this, window, cx| {
                                this.toggle_active_source_comment(window, cx);
                            }),
                    )
                    .child(
                        Tactile::ghost("ide-tb-format", s)
                            .size(px(24.))
                            .justify_center()
                            .disabled(!has_editor)
                            .tip(format!(
                                "{} · {format_hint}",
                                loc.pick("格式化文档", "Format Document")
                            ))
                            .child(pro_icon(ProIcon::Code, 13.5, s.muted))
                            .on_press(cx, |this, window, cx| this.format_ide_source(window, cx)),
                    )
            })
            .child(div().w(px(1.)).h(px(15.)).mx(px(4.)).flex_none().bg(s.line_soft))
            // Visual Studio Iconic Configuration + Launch Profile + Debug / Run / Build Cluster
            .when(!compact, |bar| bar.child(build_cfg_menu))
            .child({
                let label = loc.pick("启动配置", "Launch profiles");
                if let Some(name) = self.selected_launch_profile_name().filter(|_| !compact) {
                    Tactile::soft("ide-launch-profiles", s)
                        .h(px(23.))
                        .px(px(7.))
                        .gap(px(5.))
                        .radius(4.)
                        .max_w(px(152.))
                        .outlined(s.line_soft, s.line_strong)
                        .aria(format!("{label} · {name}"))
                        .tip(label)
                        .child(pro_icon(ProIcon::Sliders, 11.5, s.muted))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(FS_TAG))
                                .child(name.to_owned()),
                        )
                        .child(pro_icon(ProIcon::ChevronDown, 9.5, s.muted))
                        .on_press(cx, |this, window, cx| this.open_launch_profiles(window, cx))
                        .into_any_element()
                } else {
                    icon_button_sm("ide-launch-profiles", ProIcon::Sliders, label, s)
                        .size(px(24.))
                        .disabled(!valid)
                        .on_press(cx, |this, window, cx| this.open_launch_profiles(window, cx))
                        .into_any_element()
                }
            })
            .child(div().w(px(4.)).flex_none())
            // Visual Studio Debug / Run / Step Controls
            .when(!debugging, |bar| {
                let green = ide_theme.added();
                bar.child(
                    Tactile::ghost("ide-debug", s)
                        .h(px(24.))
                        .px(px(7.))
                        .gap(px(5.))
                        .radius(R_SM)
                        .flex_none()
                        .disabled(!valid)
                        .text_size(px(FS_TAG))
                        .font_weight(FontWeight::MEDIUM)
                        .ink(s.ink, s.ink)
                        .tip(format!("{} · {debug_hint}", loc.pick("启动调试", "Start Debugging")))
                        .aria(format!("{} · {debug_hint}", loc.pick("启动调试", "Start Debugging")))
                        .child(render_vs_debug_play_icon(12., green))
                        .when(!compact, |b| b.child(loc.pick("调试", "Debug")))
                        .on_press(cx, |this, _, cx| this.debug_or_continue(cx)),
                )
                .child(
                    Tactile::ghost("ide-run", s)
                        .h(px(24.))
                        .px(px(7.))
                        .gap(px(5.))
                        .radius(R_SM)
                        .flex_none()
                        .disabled(!valid)
                        .text_size(px(FS_TAG))
                        .ink(s.text, s.ink)
                        .tip(format!(
                            "{} · {run_hint}",
                            loc.pick("开始执行(不调试)", "Start Without Debugging")
                        ))
                        .aria(format!(
                            "{} · {run_hint}",
                            loc.pick("开始执行(不调试)", "Start Without Debugging")
                        ))
                        .child(render_vs_run_hollow_icon(12., green))
                        .when(!compact, |b| b.child(loc.pick("运行", "Run")))
                        .on_press(cx, |this, _, cx| this.run_ide_project(cx)),
                )
                .child(
                    Tactile::ghost("ide-build", s)
                        .h(px(24.))
                        .px(px(7.))
                        .gap(px(5.))
                        .radius(R_SM)
                        .flex_none()
                        .disabled(!valid || building)
                        .text_size(px(FS_TAG))
                        .ink(s.text, s.ink)
                        .tip(format!("{} · {build_hint}", loc.pick("生成解决方案", "Build Solution")))
                        .aria(format!("{} · {build_hint}", loc.pick("生成解决方案", "Build Solution")))
                        .child(render_vs_build_icon(12.5, s.primary))
                        .when(!compact, |b| {
                            b.child(if building {
                                loc.pick("生成中…", "Building…")
                            } else {
                                loc.pick("生成", "Build")
                            })
                        })
                        .on_press(cx, |this, _, cx| this.build_selected_workspace(cx)),
                )
            })
            .when(debugging, |bar| {
                let green = ide_theme.added();
                let red = ide_theme.deleted();
                let amber = ide_theme.modified();
                let step_col = s.primary;
                bar.child(if paused {
                    Tactile::soft("ide-debug", s)
                        .h(px(23.))
                        .px(px(8.))
                        .gap(px(5.))
                        .radius(4.)
                        .outlined(green.opacity(0.35), green.opacity(0.6))
                        .fills(green.opacity(0.14), green.opacity(0.24))
                        .text_size(px(FS_TAG))
                        .font_weight(FontWeight::MEDIUM)
                        .tip(format!("{} · {debug_hint}", loc.pick("继续", "Continue")))
                        .child(render_vs_debug_play_icon(11., green))
                        .child(loc.pick("继续", "Continue"))
                        .on_press(cx, |this, _, cx| this.debug_or_continue(cx))
                        .into_any_element()
                } else {
                    Tactile::soft("ide-debug-pause", s)
                        .h(px(23.))
                        .px(px(8.))
                        .gap(px(5.))
                        .radius(4.)
                        .outlined(amber.opacity(0.35), amber.opacity(0.6))
                        .fills(amber.opacity(0.12), amber.opacity(0.22))
                        .disabled(!debug_running)
                        .text_size(px(FS_TAG))
                        .tip(loc.pick("全部中断 / 暂停", "Break All / Pause"))
                        .child(pro_icon(ProIcon::Pause, 11.5, amber))
                        .child(loc.pick("暂停", "Pause"))
                        .on_press(cx, |this, _, cx| this.debug_pause(cx))
                        .into_any_element()
                })
                .child(
                    Tactile::ghost("ide-stop-debug", s)
                        .size(px(24.))
                        .justify_center()
                        .tip(format!("{} · {stop_hint}", loc.pick("停止调试", "Stop Debugging")))
                        .child(render_vs_stop_square_icon(12., red))
                        .on_press(cx, |this, _, cx| this.stop_ide_debug(cx)),
                )
                .child(
                    Tactile::ghost("ide-restart-debug", s)
                        .size(px(24.))
                        .justify_center()
                        .tip(loc.pick("重启调试", "Restart Debugging"))
                        .child(pro_icon(ProIcon::Refresh, 12.5, green))
                        .on_press(cx, |this, _, cx| this.restart_ide_debug(cx)),
                )
                .child(div().w(px(1.)).h(px(14.)).mx(px(2.)).flex_none().bg(s.line_soft))
                .child(
                    Tactile::ghost("ide-step-over", s)
                        .size(px(24.))
                        .justify_center()
                        .disabled(!paused)
                        .tip(format!("{} · {step_over_hint}", loc.pick("逐过程", "Step Over")))
                        .child(render_vs_step_over_icon(14., step_col))
                        .on_press(cx, |this, _, cx| this.debug_step_over(cx)),
                )
                .child(
                    Tactile::ghost("ide-step-into", s)
                        .size(px(24.))
                        .justify_center()
                        .disabled(!paused)
                        .tip(format!("{} · {step_into_hint}", loc.pick("逐语句", "Step Into")))
                        .child(render_vs_step_into_icon(14., step_col))
                        .on_press(cx, |this, _, cx| this.debug_step_into(cx)),
                )
                .child(
                    Tactile::ghost("ide-step-out", s)
                        .size(px(24.))
                        .justify_center()
                        .disabled(!paused)
                        .tip(format!("{} · {step_out_hint}", loc.pick("跳出", "Step Out")))
                        .child(render_vs_step_out_icon(14., step_col))
                        .on_press(cx, |this, _, cx| this.debug_step_out(cx)),
                )
            })
            .child(div().flex_1().min_w_0())
            .when(!compact, |bar| {
                bar.child(
                    icon_button_sm(
                        "ide-tb-find-files",
                        ProIcon::Search,
                        format!("{} · {find_files_hint}", loc.pick("在文件中查找", "Find in Files")),
                        s,
                    )
                    .size(px(24.))
                    .lit(search_visible)
                    .on_press(cx, |this, window, cx| {
                        if this.ide_surface.search.visible {
                            this.ide_surface.search.hide();
                            cx.notify();
                        } else {
                            this.open_ide_search(window, cx);
                        }
                    }),
                )
                .child(
                    Tactile::ghost("ide-tb-word-wrap", s)
                        .size(px(24.))
                        .justify_center()
                        .lit(self.prefs.ide_word_wrap)
                        .tip(loc.pick("自动换行 · ⌥Z", "Word Wrap · ⌥Z"))
                        .child(render_vs_word_wrap_icon(
                            13.5,
                            if self.prefs.ide_word_wrap { s.primary } else { s.muted },
                        ))
                        .on_press(cx, |this, window, cx| this.toggle_ide_word_wrap(window, cx)),
                )
                .child(div().w(px(1.)).h(px(14.)).mx(px(2.)).flex_none().bg(s.line_soft))
                .child(
                    Tactile::ghost("ide-tb-split-vertical", s)
                        .size(px(24.))
                        .justify_center()
                        .disabled(!has_editor && self.code_tab_order.is_empty())
                        .lit(split_dir == Some(IdeSplitDirection::Vertical))
                        .tip(loc.pick("左右分屏 · ⌘\\", "Split Right · ⌘\\"))
                        .child(render_vs_split_vertical_icon(
                            14.,
                            if split_dir == Some(IdeSplitDirection::Vertical) {
                                s.primary
                            } else {
                                s.muted
                            },
                        ))
                        .on_press(cx, |this, window, cx| {
                            if this.ide_surface.split.as_ref().map(|sp| sp.direction)
                                == Some(IdeSplitDirection::Vertical)
                            {
                                this.close_ide_split(cx);
                            } else {
                                this.split_ide_editor(IdeSplitDirection::Vertical, None, window, cx);
                            }
                        }),
                )
                .child(
                    Tactile::ghost("ide-tb-split-horizontal", s)
                        .size(px(24.))
                        .justify_center()
                        .disabled(!has_editor && self.code_tab_order.is_empty())
                        .lit(split_dir == Some(IdeSplitDirection::Horizontal))
                        .tip(loc.pick("上下分屏 · ⌘⇧\\", "Split Down · ⌘⇧\\"))
                        .child(render_vs_split_horizontal_icon(
                            14.,
                            if split_dir == Some(IdeSplitDirection::Horizontal) {
                                s.primary
                            } else {
                                s.muted
                            },
                        ))
                        .on_press(cx, |this, window, cx| {
                            if this.ide_surface.split.as_ref().map(|sp| sp.direction)
                                == Some(IdeSplitDirection::Horizontal)
                            {
                                this.close_ide_split(cx);
                            } else {
                                this.split_ide_editor(
                                    IdeSplitDirection::Horizontal,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }),
                )
            });

        let files_lit = nav_visible
            && !self.ide_surface.show_changes
            && !search_visible
            && !navigation_visible
            && !plugins_visible;
        let tests_lit = self.test_explorer_visible() && self.bottom_terminal_open;
        let terminal_lit = self.bottom_terminal_open
            && !self.ide_surface.problems.visible
            && !self.ide_surface.output_visible
            && !self.debugger_visible()
            && !self.test_explorer_visible();
        let activity_order = normalize_ide_activity_order(&self.prefs.ide_activity_order);
        let accent_color = s.primary;
        let card_color = s.card;
        let ink_color = s.ink;
        let dark_flag = s.dark;

        let mut rail = div()
            .w(px(44.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .py(px(8.))
            .bg(s.tray)
            .border_r_1()
            .border_color(s.line_soft);

        for (slot_index, item) in activity_order.into_iter().enumerate() {
            let (id_str, icon, short_label, tooltip, active, btn) = match item {
                IdeActivityItem::Files => {
                    let lbl = loc.pick("解决方案资源管理器", "Solution Explorer");
                    let tip = format!(
                        "{lbl} · {} ({})",
                        keymap.hint(IdeAction::ToggleExplorer),
                        loc.pick("拖动排序", "Drag to reorder")
                    );
                    let btn = icon_button_sm("ide-activity-files", ProIcon::Folder, tip.clone(), s)
                        .on_press(cx, |this, _, cx| {
                            if this.ide_surface.show_changes
                                || this.ide_surface.search.visible
                                || this.ide_surface.navigation.mode.is_some()
                                || this.ide_surface.plugins_open
                            {
                                this.open_ide_file_view(cx);
                            } else {
                                this.ide_surface.sidebar_hidden = !this.ide_surface.sidebar_hidden;
                                cx.notify();
                            }
                        });
                    ("files", ProIcon::Folder, lbl, tip, files_lit, btn)
                }
                IdeActivityItem::Search => {
                    let lbl = loc.pick("项目全文搜索", "Find in Files");
                    let tip = format!(
                        "{lbl} · {} ({})",
                        keymap.hint(IdeAction::FindInFiles),
                        loc.pick("拖动排序", "Drag to reorder")
                    );
                    let btn =
                        icon_button_sm("ide-activity-search", ProIcon::Search, tip.clone(), s)
                            .on_press(cx, |this, window, cx| {
                                if this.ide_surface.search.visible {
                                    this.ide_surface.search.hide();
                                    this.ide_surface.sidebar_hidden = true;
                                    cx.notify();
                                } else {
                                    this.ide_surface.plugins_open = false;
                                    this.open_ide_search(window, cx);
                                }
                            });
                    ("search", ProIcon::Search, lbl, tip, search_visible, btn)
                }
                IdeActivityItem::Outline => {
                    let lbl = loc.pick("文件结构与引用", "Structure & References");
                    let tip = format!(
                        "{lbl} · {} ({})",
                        keymap.hint(IdeAction::FileStructure),
                        loc.pick("拖动排序", "Drag to reorder")
                    );
                    let btn =
                        icon_button_sm("ide-activity-outline", ProIcon::List, tip.clone(), s)
                            .on_press(cx, |this, _, cx| {
                                if this.ide_surface.navigation.mode.is_some() {
                                    this.ide_surface.navigation.hide();
                                    this.ide_surface.sidebar_hidden = true;
                                    cx.notify();
                                } else {
                                    this.ide_surface.plugins_open = false;
                                    this.open_code_navigation(NavigationMode::Outline, cx);
                                }
                            });
                    ("outline", ProIcon::List, lbl, tip, navigation_visible, btn)
                }
                IdeActivityItem::Changes => {
                    let lbl = loc.pick("Git 更改", "Git changes");
                    let tip = format!(
                        "{lbl} · {} ({})",
                        keymap.hint(IdeAction::OpenGitChanges),
                        loc.pick("拖动排序", "Drag to reorder")
                    );
                    let btn = icon_button_sm(
                        "ide-activity-changes",
                        ProIcon::GitBranch,
                        tip.clone(),
                        s,
                    )
                    .on_press(cx, |this, _, cx| {
                        if this.ide_surface.show_changes {
                            this.open_ide_file_view(cx);
                        } else {
                            this.open_ide_git_view(cx);
                        }
                    });
                    (
                        "changes",
                        ProIcon::GitBranch,
                        lbl,
                        tip,
                        self.ide_surface.show_changes,
                        btn,
                    )
                }
                IdeActivityItem::Tests => {
                    let lbl = loc.pick("测试资源管理器", "Test Explorer");
                    let tip = format!("{lbl} ({})", loc.pick("拖动排序", "Drag to reorder"));
                    let btn = icon_button_sm("ide-activity-tests", ProIcon::Check, tip.clone(), s)
                        .on_press(cx, |this, window, cx| {
                            if this.test_explorer_visible() && this.bottom_terminal_open {
                                this.set_bottom_terminal_open(false, cx);
                            } else {
                                this.open_test_explorer(window, cx);
                            }
                        });
                    ("tests", ProIcon::Check, lbl, tip, tests_lit, btn)
                }
                IdeActivityItem::Terminal => {
                    let lbl = loc.pick("本地终端", "Local terminal");
                    let tip = format!(
                        "{lbl} · {} ({})",
                        keymap.hint(IdeAction::ToggleTerminal),
                        loc.pick("拖动排序", "Drag to reorder")
                    );
                    let btn = icon_button_sm(
                        "ide-activity-terminal",
                        ProIcon::Terminal,
                        tip.clone(),
                        s,
                    )
                    .on_press(cx, |this, _, cx| {
                        let currently_terminal = this.bottom_terminal_open
                            && !this.ide_surface.problems.visible
                            && !this.ide_surface.output_visible
                            && !this.debugger_visible()
                            && !this.test_explorer_visible();
                        if currently_terminal {
                            this.set_bottom_terminal_open(false, cx);
                        } else {
                            this.show_ide_terminal(cx);
                        }
                    });
                    ("terminal", ProIcon::Terminal, lbl, tip, terminal_lit, btn)
                }
                IdeActivityItem::Plugins => {
                    let lbl = loc.pick("插件与主题", "Plugins & Themes");
                    let tip = format!(
                        "{lbl} · {} ({})",
                        keymap.hint(IdeAction::OpenPlugins),
                        loc.pick("拖动排序", "Drag to reorder")
                    );
                    let btn = icon_button_sm(
                        "ide-activity-plugins",
                        ProIcon::Sparkles,
                        tip.clone(),
                        s,
                    )
                    .on_press(cx, |this, _, cx| this.toggle_ide_plugins_panel(cx));
                    ("plugins", ProIcon::Sparkles, lbl, tip, plugins_visible, btn)
                }
            };
            let _ = tooltip;
            let drag_payload = ActivityBarDrag {
                item,
                index: slot_index,
                icon,
                label: short_label,
                accent: accent_color,
                card: card_color,
                ink: ink_color,
                dark: dark_flag,
            };
            let slot = div()
                .id(SharedString::from(format!("ide-activity-slot-{id_str}")))
                .w_full()
                .relative()
                .flex()
                .justify_center()
                .py(px(1.))
                .when(active, |slot| {
                    slot.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(5.))
                            .bottom(px(5.))
                            .w(px(2.5))
                            .rounded_r(px(2.))
                            .bg(accent_color),
                    )
                })
                .on_drag(drag_payload, |d, _, _, cx| cx.new(|_| ActivityBarGhost(*d)))
                .drag_over::<ActivityBarDrag>(move |style, dragged, _, _| {
                    if dragged.item == item {
                        return style.opacity(0.42);
                    }
                    let base = style.bg(accent_color.opacity(0.12));
                    if dragged.index < slot_index {
                        base.border_b_2().border_color(accent_color)
                    } else {
                        base.border_t_2().border_color(accent_color)
                    }
                })
                .on_drop(cx.listener(move |this, dragged: &ActivityBarDrag, _, cx| {
                    this.reorder_ide_activity_bar(dragged.item, item, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.reset_ide_activity_bar_order(cx);
                    }),
                )
                .child(btn.lit(active));
            rail = rail.child(slot);
        }

        let rail = rail
            .child(
                div()
                    .id("ide-activity-tail-drop")
                    .w_full()
                    .flex_1()
                    .drag_over::<ActivityBarDrag>(move |style, _, _, _| {
                        style.border_t_2().border_color(accent_color)
                    })
                    .on_drop(cx.listener(|this, dragged: &ActivityBarDrag, _, cx| {
                        this.move_ide_activity_bar_to_end(dragged.item, cx);
                    })),
            )
            .child(div().w(px(20.)).h(px(1.)).flex_none().bg(s.line_soft))
            .child(self.render_activity_mode_toggle(s, cx))
            .child(
                icon_button_sm(
                    "ide-activity-settings",
                    ProIcon::Settings,
                    loc.pick("设置 · ⌘,", "Settings · ⌘,"),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.toggle_settings(crate::ui_settings::SettingsTab::General, cx)
                }),
            );

        let explorer = if plugins_visible {
            Some(self.render_ide_plugins_panel(explorer_w, s, cx))
        } else if search_visible {
            Some(self.render_ide_search(&workspace, explorer_w, s, cx))
        } else if navigation_visible {
            Some(self.render_code_navigation(explorer_w, s, cx))
        } else {
            nav_visible
                .then(|| self.render_ide_explorer(&workspace, &project, valid, explorer_w, s, cx))
        };

        let mut tabs_strip = div()
            .id("ide-editor-tabs")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_end()
            .gap(px(1.))
            .px(px(4.))
            .overflow_x_scroll();
        let icon_pack = self.prefs.ide_icon_pack;
        let primary_focused = split_info
            .as_ref()
            .is_none_or(|(_, _, focus, _, _)| *focus == IdeSplitFocus::Primary);
        for (index, path) in self.code_tab_order.iter().enumerate() {
            let active = !self.ide_surface.show_changes && editor_file.as_ref() == Some(path);
            let dirty = self.source_is_dirty(path);
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            let (tab_icon, tab_icon_col) = icon_pack.file_icon(path, false, false, s.muted);
            let (open, close, mid_close, ctx_path) =
                (path.clone(), path.clone(), path.clone(), path.clone());
            tabs_strip = tabs_strip.child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .h(px(32.))
                    .items_center()
                    .gap(px(1.))
                    .rounded_t(px(6.))
                    .px(px(2.))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.request_ide_close_tab(&mid_close, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.ide_surface.tab_menu_target = Some(ctx_path.clone());
                            this.ide_surface.tab_menu_secondary = false;
                            this.open_context_menu_at(
                                Menu::IdeTabActions(index),
                                ev.position,
                                window,
                                cx,
                            );
                        }),
                    )
                    .when(active, |tab| {
                        tab.bg(s.surface)
                            .border_t_1()
                            .border_l_1()
                            .border_r_1()
                            .border_color(s.line_soft)
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(px(4.))
                                    .right(px(4.))
                                    .h(px(2.))
                                    .rounded_b(px(2.))
                                    .bg(if primary_focused { s.primary } else { s.muted }),
                            )
                    })
                    .child(
                        if active {
                            Tactile::inline(("ide-editor-tab", index), s)
                        } else {
                            Tactile::ghost(("ide-editor-tab", index), s)
                        }
                        .h(px(28.))
                        .pl(px(8.))
                        .pr(px(4.))
                        .gap(px(6.))
                        .max_w(px(210.))
                        .ink(if active { s.ink } else { s.muted }, s.ink)
                        .aria(path.display().to_string())
                        .child(pro_icon(tab_icon, 13., tab_icon_col))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(FS_META))
                                .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                                .child(name.clone()),
                        )
                        .when(dirty, |tab| {
                            tab.child(
                                div()
                                    .flex_none()
                                    .size(px(5.5))
                                    .rounded_full()
                                    .bg(ide_theme.modified()),
                            )
                        })
                        .on_press(cx, move |this, window, cx| {
                            this.ide_surface.show_changes = false;
                            this.focus_ide_split_slot(0, cx);
                            this.open_workspace_code_tab(open.clone(), cx);
                            this.focus_source_editor(&open, window, cx);
                        }),
                    )
                    .child(
                        Tactile::ghost(("ide-close-tab", index), s)
                            .size(px(18.))
                            .mr(px(4.))
                            .radius(4.)
                            .flex_none()
                            .justify_center()
                            .tip(format!("{} {name}", loc.pick("关闭", "Close")))
                            .aria(format!("{} {name}", loc.pick("关闭", "Close")))
                            .child(pro_icon(ProIcon::Close, 10.5, s.muted))
                            .on_press(cx, move |this, window, cx| {
                                this.request_ide_close_tab(&close, window, cx)
                            }),
                    ),
            );
        }
        if self.ide_surface.show_changes {
            tabs_strip = tabs_strip.child(
                div()
                    .px(px(10.))
                    .pb(px(7.))
                    .text_size(px(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(loc.pick("Git 更改", "Git changes")),
            );
        }
        let mut tabs = div()
            .w_full()
            .h(px(35.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(if split_info.is_some() && primary_focused {
                s.primary.opacity(0.42)
            } else {
                s.line_soft
            })
            .bg(s.stage)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.focus_ide_split_slot(0, cx)),
            )
            .child(tabs_strip);
        if !self.ide_surface.show_changes && !self.code_tab_order.is_empty() {
            let keep_active = editor_file.clone();
            tabs = tabs.child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        Tactile::ghost("ide-tab-split-right", s)
                            .size(px(24.))
                            .justify_center()
                            .lit(split_dir == Some(IdeSplitDirection::Vertical))
                            .tip(loc.pick("向右拆分编辑器 · ⌘\\", "Split Editor Right · ⌘\\"))
                            .aria(loc.pick("向右拆分编辑器", "Split Editor Right"))
                            .child(render_vs_split_vertical_icon(
                                13.5,
                                if split_dir == Some(IdeSplitDirection::Vertical) {
                                    s.primary
                                } else {
                                    s.muted
                                },
                            ))
                            .on_press(cx, |this, window, cx| {
                                if this.ide_surface.split.as_ref().map(|sp| sp.direction)
                                    == Some(IdeSplitDirection::Vertical)
                                {
                                    this.close_ide_split(cx);
                                } else {
                                    this.split_ide_editor(IdeSplitDirection::Vertical, None, window, cx);
                                }
                            }),
                    )
                    .child(
                        Tactile::ghost("ide-tab-split-down", s)
                            .size(px(24.))
                            .justify_center()
                            .lit(split_dir == Some(IdeSplitDirection::Horizontal))
                            .tip(loc.pick("向下拆分编辑器 · ⌘⇧\\", "Split Editor Down · ⌘⇧\\"))
                            .aria(loc.pick("向下拆分编辑器", "Split Editor Down"))
                            .child(render_vs_split_horizontal_icon(
                                13.5,
                                if split_dir == Some(IdeSplitDirection::Horizontal) {
                                    s.primary
                                } else {
                                    s.muted
                                },
                            ))
                            .on_press(cx, |this, window, cx| {
                                if this.ide_surface.split.as_ref().map(|sp| sp.direction)
                                    == Some(IdeSplitDirection::Horizontal)
                                {
                                    this.close_ide_split(cx);
                                } else {
                                    this.split_ide_editor(
                                        IdeSplitDirection::Horizontal,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                            }),
                    )
                    .when(any_dirty, |bar| {
                        bar.child(
                            icon_button_sm(
                                "ide-save-all-tabs",
                                ProIcon::Check,
                                format!(
                                    "{} · {}",
                                    loc.pick("全部保存", "Save all"),
                                    keymap.hint(IdeAction::SaveAll)
                                ),
                                s,
                            )
                            .on_press(cx, |this, _, cx| this.save_all_workspace_sources(cx)),
                        )
                    })
                    .when_some(
                        keep_active.filter(|_| self.code_tab_order.len() > 1),
                        |bar, keep| {
                            bar.child(
                                icon_button_sm(
                                    "ide-close-other-tabs",
                                    ProIcon::Close,
                                    loc.pick("关闭其他标签页", "Close other tabs"),
                                    s,
                                )
                                .on_press(cx, move |this, window, cx| {
                                    this.close_other_ide_tabs(&keep, window, cx)
                                }),
                            )
                        },
                    ),
            );
        }

        let primary_column = div()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .when(
                self.ide_surface.show_changes || !self.code_tab_order.is_empty(),
                |column| column.child(tabs),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(body));

        let editor_stage: AnyElement = if let (
            Some((dir, ratio, focus, sec_file, sec_tabs)),
            Some(sec_body),
        ) = (split_info, secondary_body)
        {
            let sec_focused = focus == IdeSplitFocus::Secondary;
            let mut sec_strip = div()
                .id("ide-split-editor-tabs")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_end()
                .gap(px(1.))
                .px(px(4.))
                .overflow_x_scroll();
            for (sec_idx, sec_path) in sec_tabs.iter().enumerate() {
                let sec_active = sec_file.as_ref() == Some(sec_path);
                let sec_dirty = self.source_is_dirty(sec_path);
                let sec_name = sec_path
                    .file_name()
                    .unwrap_or(sec_path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let (sec_icon, sec_icon_col) =
                    icon_pack.file_icon(sec_path, false, false, s.muted);
                let (open_s, close_s, mid_close_s, ctx_s) = (
                    sec_path.clone(),
                    sec_path.clone(),
                    sec_path.clone(),
                    sec_path.clone(),
                );
                sec_strip = sec_strip.child(
                    div()
                        .relative()
                        .flex()
                        .flex_none()
                        .h(px(32.))
                        .items_center()
                        .gap(px(1.))
                        .rounded_t(px(6.))
                        .px(px(2.))
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_ide_split_tab(&mid_close_s, window, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.ide_surface.tab_menu_target = Some(ctx_s.clone());
                                this.ide_surface.tab_menu_secondary = true;
                                this.open_context_menu_at(
                                    Menu::IdeTabActions(10_000 + sec_idx),
                                    ev.position,
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .when(sec_active, |tab| {
                            tab.bg(s.surface)
                                .border_t_1()
                                .border_l_1()
                                .border_r_1()
                                .border_color(s.line_soft)
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left(px(4.))
                                        .right(px(4.))
                                        .h(px(2.))
                                        .rounded_b(px(2.))
                                        .bg(if sec_focused { s.primary } else { s.muted }),
                                )
                        })
                        .child(
                            if sec_active {
                                Tactile::inline(("ide-split-tab", sec_idx), s)
                            } else {
                                Tactile::ghost(("ide-split-tab", sec_idx), s)
                            }
                            .h(px(28.))
                            .pl(px(8.))
                            .pr(px(4.))
                            .gap(px(6.))
                            .max_w(px(200.))
                            .ink(if sec_active { s.ink } else { s.muted }, s.ink)
                            .aria(sec_path.display().to_string())
                            .child(pro_icon(sec_icon, 13., sec_icon_col))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .when(sec_active, |d| d.font_weight(FontWeight::MEDIUM))
                                    .child(sec_name.clone()),
                            )
                            .when(sec_dirty, |tab| {
                                tab.child(
                                    div()
                                        .flex_none()
                                        .size(px(5.5))
                                        .rounded_full()
                                        .bg(ide_theme.modified()),
                                )
                            })
                            .on_press(cx, move |this, window, cx| {
                                this.focus_ide_split_slot(1, cx);
                                if let Some(sp) = this.ide_surface.split.as_mut() {
                                    sp.secondary_file = Some(open_s.clone());
                                }
                                this.ide_surface.active_file = Some(open_s.clone());
                                this.focus_source_editor(&open_s, window, cx);
                                this.refresh_code_outline(cx);
                                cx.notify();
                            }),
                        )
                        .child(
                            Tactile::ghost(("ide-split-close-tab", sec_idx), s)
                                .size(px(18.))
                                .mr(px(4.))
                                .radius(4.)
                                .flex_none()
                                .justify_center()
                                .tip(format!("{} {sec_name}", loc.pick("关闭", "Close")))
                                .aria(format!("{} {sec_name}", loc.pick("关闭", "Close")))
                                .child(pro_icon(ProIcon::Close, 10.5, s.muted))
                                .on_press(cx, move |this, window, cx| {
                                    this.close_ide_split_tab(&close_s, window, cx)
                                }),
                        ),
                );
            }
            let sec_header = div()
                .w_full()
                .h(px(35.))
                .flex_none()
                .flex()
                .items_center()
                .border_b_1()
                .border_color(if sec_focused {
                    s.primary.opacity(0.42)
                } else {
                    s.line_soft
                })
                .bg(s.stage)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.focus_ide_split_slot(1, cx)),
                )
                .child(sec_strip)
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            Tactile::ghost("ide-split-toggle-dir", s)
                                .size(px(24.))
                                .justify_center()
                                .tip(loc.pick(
                                    "切换分屏方向 (左右 ↔ 上下)",
                                    "Toggle Split Orientation",
                                ))
                                .aria(loc.pick("切换分屏方向", "Toggle Split Orientation"))
                                .child(match dir {
                                    IdeSplitDirection::Vertical => {
                                        render_vs_split_horizontal_icon(13.5, s.muted)
                                    }
                                    IdeSplitDirection::Horizontal => {
                                        render_vs_split_vertical_icon(13.5, s.muted)
                                    }
                                })
                                .on_press(cx, |this, _, cx| this.toggle_ide_split_direction(cx)),
                        )
                        .child(
                            Tactile::ghost("ide-split-swap", s)
                                .size(px(24.))
                                .justify_center()
                                .tip(loc.pick("交换两个分屏窗格", "Swap Split Panes"))
                                .aria(loc.pick("交换两个分屏窗格", "Swap Split Panes"))
                                .child(pro_icon(ProIcon::Refresh, 12.5, s.muted))
                                .on_press(cx, |this, _, cx| this.swap_ide_split_panes(cx)),
                        )
                        .child(
                            icon_button_sm(
                                "ide-split-close-pane",
                                ProIcon::Close,
                                loc.pick("关闭分屏", "Close Split"),
                                s,
                            )
                            .on_press(cx, |this, _, cx| this.close_ide_split(cx)),
                        ),
                );
            let secondary_column = div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(sec_header)
                .child(div().flex_1().min_h_0().overflow_hidden().child(sec_body));

            match dir {
                IdeSplitDirection::Vertical => {
                    let span = pane_w.max(320.);
                    let first_w = (span * ratio).clamp(180., (span - 180.).max(180.));
                    let grip = div()
                        .id("ide-split-resize-grip")
                        .w(px(4.))
                        .h_full()
                        .flex_none()
                        .bg(s.line_soft)
                        .cursor(CursorStyle::ResizeLeftRight)
                        .hover(|d| d.bg(s.primary.opacity(0.65)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                if ev.click_count >= 2 {
                                    if let Some(sp) = this.ide_surface.split.as_mut() {
                                        sp.ratio = 0.5;
                                        cx.notify();
                                    }
                                } else {
                                    this.ide_surface.split_drag =
                                        Some((f32::from(ev.position.x), ratio, span));
                                }
                                cx.stop_propagation();
                            }),
                        );
                    div()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .overflow_hidden()
                        .child(primary_column.w(px(first_w)).flex_none().h_full())
                        .child(grip)
                        .child(secondary_column.h_full())
                        .into_any_element()
                }
                IdeSplitDirection::Horizontal => {
                    let span = pane_h.max(240.);
                    let first_h = (span * ratio).clamp(110., (span - 110.).max(110.));
                    let grip = div()
                        .id("ide-split-resize-grip")
                        .h(px(4.))
                        .w_full()
                        .flex_none()
                        .bg(s.line_soft)
                        .cursor(CursorStyle::ResizeUpDown)
                        .hover(|d| d.bg(s.primary.opacity(0.65)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                if ev.click_count >= 2 {
                                    if let Some(sp) = this.ide_surface.split.as_mut() {
                                        sp.ratio = 0.5;
                                        cx.notify();
                                    }
                                } else {
                                    this.ide_surface.split_drag =
                                        Some((f32::from(ev.position.y), ratio, span));
                                }
                                cx.stop_propagation();
                            }),
                        );
                    div()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(primary_column.h(px(first_h)).flex_none().w_full())
                        .child(grip)
                        .child(secondary_column.w_full())
                        .into_any_element()
                }
            }
        } else {
            primary_column.flex_1().into_any_element()
        };

        let mut main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(editor_stage);
        if self.bottom_terminal_open {
            let problems_active = self.ide_surface.problems.visible;
            let tests_active = !problems_active && self.test_explorer_visible();
            let debug_active = !problems_active && !tests_active && self.debugger_visible();
            let output_active = !problems_active
                && !tests_active
                && !debug_active
                && self.ide_surface.output_visible;
            let terminal_active =
                !problems_active && !tests_active && !debug_active && !output_active;
            let problem_count = problem_total;
            let dock_tab = |id_name: &'static str,
                            active: bool,
                            label: String,
                            on_click: Box<dyn Fn(&mut KarWorkbench, &mut Window, &mut Context<KarWorkbench>)>,
                            cx: &mut Context<Self>| {
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .h_full()
                    .child(
                        Tactile::ghost(id_name, s)
                            .h(px(24.))
                            .px(px(8.))
                            .radius(R_SM)
                            .lit(active)
                            .ink(if active { s.ink } else { s.muted }, s.ink)
                            .text_size(px(FS_TAG))
                            .when(active, |t| t.font_weight(FontWeight::SEMIBOLD))
                            .child(label)
                            .on_press(cx, move |this, window, cx| on_click(this, window, cx)),
                    )
                    .when(active, |wrap| {
                        wrap.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(6.))
                                .right(px(6.))
                                .h(px(2.))
                                .rounded_t(px(2.))
                                .bg(s.primary),
                        )
                    })
            };
            let dock_header = div()
                .h(px(30.))
                .px(px(8.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .border_b_1()
                .border_color(s.line_soft)
                .bg(s.tray)
                .child(dock_tab(
                    "ide-dock-tab-problems",
                    problems_active,
                    if problem_count > 0 {
                        format!("{} ({problem_count})", loc.pick("错误列表", "Error List"))
                    } else {
                        loc.pick("错误列表", "Error List").to_owned()
                    },
                    Box::new(|this, _, cx| this.open_ide_problems(cx)),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-output",
                    output_active,
                    if building {
                        loc.pick("输出 ●", "Output ●").to_owned()
                    } else {
                        loc.pick("输出", "Output").to_owned()
                    },
                    Box::new(|this, _, cx| this.show_ide_output(cx)),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-terminal",
                    terminal_active,
                    loc.pick("终端", "Terminal").to_owned(),
                    Box::new(|this, _, cx| this.show_ide_terminal(cx)),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-debug",
                    debug_active,
                    loc.pick("调试", "Debug").to_owned(),
                    Box::new(|this, _, cx| this.show_ide_debugger(cx)),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-tests",
                    tests_active,
                    loc.pick("测试资源管理器", "Test Explorer").to_owned(),
                    Box::new(|this, window, cx| this.open_test_explorer(window, cx)),
                    cx,
                ))
                .child(div().flex_1())
                .child(
                    icon_button_sm(
                        "ide-dock-close",
                        ProIcon::Close,
                        loc.pick("收起底部面板", "Hide bottom dock"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx)),
                );
            let drawer = if let Some(ref problem_rows) = problems {
                self.render_ide_problems(problem_rows, s, cx)
            } else {
                self.render_bottom_terminal_drawer(s, window, cx)
            };
            let drawer_height = self.bottom_terminal_h.min((height - 124.).max(148.));
            let dock_grip = div()
                .id("ide-dock-resize-grip")
                .w_full()
                .h(px(4.))
                .flex_none()
                .cursor(CursorStyle::ResizeUpDown)
                .hover(|d| d.bg(s.primary.opacity(0.45)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.ide_surface.dock_drag =
                            Some((f32::from(ev.position.y), this.bottom_terminal_h));
                        cx.stop_propagation();
                    }),
                );
            main = main.child(
                div()
                    .h(px(drawer_height))
                    .flex_none()
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(s.line_soft)
                    .bg(s.stage)
                    .flex()
                    .flex_col()
                    .child(dock_grip)
                    .child(dock_header)
                    .child(div().flex_1().min_h_0().overflow_hidden().child(drawer)),
            );
        }

        let cursor_pos = self.active_source_cursor_1based(cx);
        let selection_len = self.active_source_selection_len(cx);
        let active_eol = self.active_source_line_ending();
        let active_lang = self.active_source_language().map(str::to_owned);
        let active_mono = mono_font(cx);
        let status_bg = if debugging {
            pro_mix_color(s.tray, ide_theme.modified(), if s.dark { 0.16 } else { 0.14 })
        } else if building {
            pro_mix_color(s.tray, s.primary, if s.dark { 0.14 } else { 0.12 })
        } else {
            s.tray
        };

        let status_lang_menu = active_lang.filter(|_| !compact).map(|lang| {
            let menu = Menu::IdeStatusLanguage;
            let open = self.open_menu == Some(menu);
            let rows = if open {
                const LANGUAGES: &[&str] = &[
                    "Rust",
                    "TypeScript",
                    "TSX",
                    "JavaScript",
                    "Python",
                    "Go",
                    "C++",
                    "C#",
                    "Swift",
                    "Java",
                    "Markdown",
                    "JSON",
                    "YAML",
                    "TOML",
                    "HTML",
                    "CSS",
                    "SQL",
                    "Shell",
                    "XML",
                    "Dockerfile",
                    "K",
                    "Text",
                ];
                LANGUAGES
                    .iter()
                    .enumerate()
                    .map(|(ix, &name)| {
                        let is_cur = lang.eq_ignore_ascii_case(name);
                        menu_icon_item(("ide-lang-opt", ix), ProIcon::Code, name, s)
                            .when(is_cur, |r| r.child(menu_check(s)))
                            .on_press(cx, move |this, _, cx| {
                                this.close_menu(cx);
                                this.set_active_source_language(name, cx);
                            })
                            .into_any_element()
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let trigger = Tactile::ghost("ide-status-lang", s)
                .h(px(20.))
                .px(px(6.))
                .radius(4.)
                .lit(open)
                .text_size(px(FS_TAG))
                .ink(s.text, s.ink)
                .tip_above(loc.pick("切换当前文件语法高亮语言", "Select syntax highlighting language"))
                .child(lang)
                .on_press(cx, move |this, _, cx| this.toggle_menu(menu, cx));
            if open {
                menu_host(
                    trigger,
                    self.render_menu(menu, MenuPlacement::AboveEnd, 184., rows, s, cx),
                )
            } else {
                div().child(trigger)
            }
        });

        let status_keymap_menu = (!compact).then(|| {
            let menu = Menu::IdeStatusKeymap;
            let open = self.open_menu == Some(menu);
            let rows = if open {
                let mut items: Vec<AnyElement> = crate::ide_keymap::IdeKeymapPreset::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(ix, preset)| {
                        menu_icon_item(("ide-km-opt", ix), ProIcon::Sliders, preset.label(loc), s)
                            .when(preset == keymap, |r| r.child(menu_check(s)))
                            .on_press(cx, move |this, _, cx| {
                                this.close_menu(cx);
                                this.select_ide_keymap_plugin(preset, cx);
                            })
                            .into_any_element()
                    })
                    .collect();
                items.push(menu_divider(s).into_any_element());
                items.push(
                    menu_icon_item(
                        "ide-km-open-plugins",
                        ProIcon::Sparkles,
                        loc.pick("打开全部插件与扩展…", "Open Plugins & Extensions…"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| {
                        this.close_menu(cx);
                        this.ide_surface.plugins_open = true;
                        this.ide_surface.search.hide();
                        this.ide_surface.navigation.hide();
                        this.ide_surface.sidebar_hidden = false;
                        cx.notify();
                    })
                    .into_any_element(),
                );
                items
            } else {
                Vec::new()
            };
            let trigger = Tactile::ghost("ide-status-keymap", s)
                .h(px(20.))
                .px(px(6.))
                .radius(4.)
                .lit(open)
                .text_size(px(FS_TAG))
                .ink(s.muted, s.ink)
                .tip_above(loc.pick("快速切换 KDE 快捷键方案", "Quick switch KDE keymap"))
                .child(keymap.short_badge())
                .on_press(cx, move |this, _, cx| this.toggle_menu(menu, cx));
            if open {
                menu_host(
                    trigger,
                    self.render_menu(menu, MenuPlacement::AboveEnd, 214., rows, s, cx),
                )
            } else {
                div().child(trigger)
            }
        });

        let status_theme_menu = (!compact).then(|| {
            let menu = Menu::IdeStatusTheme;
            let open = self.open_menu == Some(menu);
            let rows = if open {
                let active_id = self.prefs.ide_theme_id.clone();
                let mut items: Vec<AnyElement> = self
                    .ide_themes_cached()
                    .into_iter()
                    .enumerate()
                    .map(|(ix, theme)| {
                        let selected = theme.id.eq_ignore_ascii_case(&active_id);
                        let tid = theme.id.clone();
                        let accent_dot = theme.accent();
                        menu_icon_item(("ide-th-opt", ix), ProIcon::Sparkles, theme.name, s)
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(accent_dot)
                                    .flex_none(),
                            )
                            .when(selected, |r| r.child(menu_check(s)))
                            .on_press(cx, move |this, _, cx| {
                                this.close_menu(cx);
                                this.select_ide_theme_plugin(tid.clone(), cx);
                            })
                            .into_any_element()
                    })
                    .collect();
                items.push(menu_divider(s).into_any_element());
                items.push(
                    menu_icon_item(
                        "ide-th-open-plugins",
                        ProIcon::Sliders,
                        loc.pick("字体、字号与扩展设置…", "Fonts, Size & Extensions…"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| {
                        this.close_menu(cx);
                        this.ide_surface.plugins_open = true;
                        this.ide_surface.search.hide();
                        this.ide_surface.navigation.hide();
                        this.ide_surface.sidebar_hidden = false;
                        cx.notify();
                    })
                    .into_any_element(),
                );
                items
            } else {
                Vec::new()
            };
            let trigger = Tactile::ghost("ide-status-theme", s)
                .h(px(20.))
                .px(px(6.))
                .radius(4.)
                .lit(open)
                .text_size(px(FS_TAG))
                .ink(s.muted, s.ink)
                .tip_above(loc.pick("快速切换 KDE 主题与字体", "Quick switch KDE theme & font"))
                .child(format!("{} · {}", ide_theme.name, active_mono))
                .on_press(cx, move |this, _, cx| this.toggle_menu(menu, cx));
            if open {
                menu_host(
                    trigger,
                    self.render_menu(menu, MenuPlacement::AboveEnd, 224., rows, s, cx),
                )
            } else {
                div().child(trigger)
            }
        });

        let status = div()
            .flex_none()
            .h(px(26.))
            .px(px(10.))
            .gap(px(4.))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(if debugging {
                ide_theme.modified().opacity(0.35)
            } else {
                s.line_soft
            })
            .bg(status_bg)
            .text_size(px(FS_TAG))
            .text_color(s.muted)
            .child(
                Tactile::ghost("ide-status-state", s)
                    .h(px(20.))
                    .px(px(5.))
                    .gap(px(5.))
                    .radius(4.)
                    .text_size(px(FS_TAG))
                    .ink(
                        if debugging {
                            ide_theme.modified()
                        } else if building {
                            s.primary
                        } else {
                            s.text
                        },
                        s.ink,
                    )
                    .tip_above(if debugging {
                        loc.pick("切换调试面板", "Toggle Debug panel")
                    } else {
                        loc.pick("切换构建输出面板", "Toggle Output panel")
                    })
                    .child(
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(if debugging {
                                ide_theme.modified()
                            } else if building {
                                s.primary
                            } else {
                                ide_theme.added()
                            }),
                    )
                    .child(if debugging {
                        if paused {
                            loc.pick("已中断", "Paused")
                        } else {
                            loc.pick("调试中", "Debugging")
                        }
                    } else if building {
                        loc.pick("正在生成…", "Building…")
                    } else {
                        loc.pick("就绪", "Ready")
                    })
                    .on_press(cx, move |this, _, cx| {
                        if debugging {
                            if this.bottom_terminal_open && this.debugger_visible() {
                                this.set_bottom_terminal_open(false, cx);
                            } else {
                                this.show_ide_debugger(cx);
                            }
                        } else if this.bottom_terminal_open && this.ide_surface.output_visible {
                            this.set_bottom_terminal_open(false, cx);
                        } else {
                            this.show_ide_output(cx);
                        }
                    }),
            )
            .when_some(branch, |bar, branch| {
                bar.child(
                    Tactile::ghost("ide-status-branch", s)
                        .h(px(20.))
                        .px(px(5.))
                        .gap(px(4.))
                        .radius(4.)
                        .lit(self.ide_surface.show_changes)
                        .text_size(px(FS_TAG))
                        .ink(s.muted, s.ink)
                        .tip_above(loc.pick("切换 Git 更改视图", "Toggle Git Changes"))
                        .child(pro_icon(ProIcon::GitBranch, 11., s.muted))
                        .child(branch)
                        .on_press(cx, |this, _, cx| {
                            if this.ide_surface.show_changes {
                                this.open_ide_file_view(cx);
                            } else {
                                this.open_ide_git_view(cx);
                            }
                        }),
                )
            })
            .child(self.render_problem_status(problem_errors, problem_warnings, s, cx))
            .child(div().flex_1().min_w_0())
            .when_some(loading_file, |bar, label| {
                bar.child(div().min_w_0().truncate().child(label))
            })
            .when_some(cursor_pos, |bar, (ln, col)| {
                let pos_text = if selection_len > 0 {
                    format!("Ln {ln}, Col {col} ({selection_len} sel)")
                } else {
                    format!("Ln {ln}, Col {col}")
                };
                bar.child(
                    Tactile::ghost("ide-status-cursor", s)
                        .h(px(20.))
                        .px(px(6.))
                        .radius(4.)
                        .lit(self.ide_surface.goto_line_open)
                        .font_features(tnum_features())
                        .text_size(px(FS_TAG))
                        .ink(s.muted, s.ink)
                        .tip_above(format!(
                            "{} · {}",
                            loc.pick("跳转到行", "Go to Line"),
                            keymap.hint(IdeAction::GoToLine)
                        ))
                        .child(pos_text)
                        .on_press(cx, |this, window, cx| {
                            if this.ide_surface.goto_line_open {
                                this.close_ide_goto_line(window, cx);
                            } else {
                                this.open_ide_goto_line(window, cx);
                            }
                        }),
                )
            })
            .when_some(active_eol.filter(|_| !compact), |bar, eol| {
                bar.child(div().px(px(3.)).child("UTF-8")).child(
                    Tactile::ghost("ide-status-eol", s)
                        .h(px(20.))
                        .min_w(px(32.))
                        .px(px(5.))
                        .radius(4.)
                        .justify_center()
                        .text_size(px(FS_TAG))
                        .ink(s.muted, s.ink)
                        .tip_above(loc.pick("切换行尾序列 (LF ↔ CRLF)", "Toggle line endings (LF ↔ CRLF)"))
                        .child(eol)
                        .on_press(cx, |this, _, cx| this.toggle_active_source_eol(cx)),
                )
            })
            .when(!compact && has_editor, |bar| {
                let wrap_on = self.prefs.ide_word_wrap;
                bar.child(
                    Tactile::ghost("ide-status-wrap", s)
                        .h(px(20.))
                        .min_w(px(48.))
                        .px(px(6.))
                        .radius(4.)
                        .justify_center()
                        .lit(wrap_on)
                        .text_size(px(FS_TAG))
                        .ink(if wrap_on { s.primary } else { s.muted }, s.ink)
                        .tip_above(loc.pick("切换自动换行 · ⌥Z", "Toggle Word Wrap · ⌥Z"))
                        .child(if wrap_on {
                            loc.pick("换行", "Wrap")
                        } else {
                            loc.pick("不换行", "No Wrap")
                        })
                        .on_press(cx, |this, window, cx| this.toggle_ide_word_wrap(window, cx)),
                )
            })
            .children(status_lang_menu)
            .children(status_keymap_menu)
            .children(status_theme_menu)
            .child(
                Tactile::ghost("ide-toggle-panel", s)
                    .size(px(22.))
                    .radius(4.)
                    .justify_center()
                    .lit(self.bottom_terminal_open)
                    .tip_above(loc.pick("显示或隐藏底部面板", "Show or hide bottom panel"))
                    .aria(loc.pick("显示或隐藏底部面板", "Show or hide bottom panel"))
                    .child(pro_icon(
                        ProIcon::PanelBottom,
                        13.,
                        if self.bottom_terminal_open { s.ink } else { s.muted },
                    ))
                    .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx)),
            );

        let palette = self.render_command_palette_modal(s, window, cx);
        let goto_line = self.render_ide_goto_line_modal(&ide_theme, s, cx);
        let rename = self.render_symbol_rename(width, height, s, cx);
        let create_entry = self.render_ide_create_entry(width, s, cx);
        let file_actions = self.render_ide_file_actions(s, cx);
        let tab_actions = self.render_ide_tab_actions(s, cx);
        let settings = self.render_settings_modal(s, window, cx);
        let toast = render_toast(self.toast.as_ref(), s, window, cx);
        let explorer_grip = (!compact && explorer.is_some()).then(|| {
            div()
                .id("ide-explorer-resize-grip")
                .w(px(4.))
                .h_full()
                .flex_none()
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(|d| d.bg(s.primary.opacity(0.45)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.ide_surface.explorer_drag =
                            Some((f32::from(ev.position.x), this.prefs.ide_explorer_w));
                        cx.stop_propagation();
                    }),
                )
        });
        let resizing = self.ide_surface.explorer_drag.is_some()
            || self.ide_surface.dock_drag.is_some()
            || self.ide_surface.split_drag.is_some();
        div()
            .id("kwork-ide-root")
            .size_full()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(s.surface)
            .font_family(ui_font(cx))
            .text_color(s.ink)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let ks = &ev.keystroke;
                let cmd = if cfg!(target_os = "macos") {
                    ks.modifiers.platform
                } else {
                    ks.modifiers.control
                };
                // Intercept IDE shell shortcuts before gpui-base's Input context consumes `⌘⇧F` as Replace
                // or `⌘⌫` as DeleteToBeginningOfLine (IDEA keymap binds `⌘⌫` to Delete Line).
                if cmd && ks.modifiers.shift && !ks.modifiers.alt && ks.key.eq_ignore_ascii_case("f")
                {
                    this.open_ide_search(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                } else if cmd
                    && !ks.modifiers.shift
                    && !ks.modifiers.alt
                    && ks.key == "backspace"
                    && this.prefs.ide_keymap == crate::ide_keymap::IdeKeymapPreset::IntelliJIdea
                    && this.focused_source_editor(window, cx)
                {
                    this.delete_active_source_line(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                } else if ks.modifiers.alt
                    && !cmd
                    && !ks.modifiers.control
                    && !ks.modifiers.shift
                    && ks.key.eq_ignore_ascii_case("z")
                {
                    this.toggle_ide_word_wrap(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                } else if cmd && !ks.modifiers.alt && ks.key == "\\" {
                    let dir = if ks.modifiers.shift {
                        IdeSplitDirection::Horizontal
                    } else {
                        IdeSplitDirection::Vertical
                    };
                    if this.ide_surface.split.as_ref().map(|sp| sp.direction) == Some(dir) {
                        this.close_ide_split(cx);
                    } else {
                        this.split_ide_editor(dir, None, window, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                } else if ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform && ks.key == "-" {
                    if ks.modifiers.shift {
                        this.ide_nav_forward(window, cx);
                    } else {
                        this.ide_nav_back(window, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(Self::handle_global_key))
            .when(resizing, |root| {
                root.on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if let Some((start_x, start_w)) = this.ide_surface.explorer_drag {
                        let delta = f32::from(ev.position.x) - start_x;
                        this.prefs.ide_explorer_w = (start_w + delta).clamp(190., 420.);
                        cx.notify();
                    } else if let Some((start_y, start_h)) = this.ide_surface.dock_drag {
                        let delta = start_y - f32::from(ev.position.y);
                        this.bottom_terminal_h = (start_h + delta).clamp(150., 560.);
                        this.prefs.bottom_terminal_h = this.bottom_terminal_h;
                        cx.notify();
                    } else if let Some((start_coord, start_ratio, span)) = this.ide_surface.split_drag
                        && let Some(split) = this.ide_surface.split.as_mut()
                    {
                        let current = match split.direction {
                            IdeSplitDirection::Vertical => f32::from(ev.position.x),
                            IdeSplitDirection::Horizontal => f32::from(ev.position.y),
                        };
                        let delta_ratio = (current - start_coord) / span.max(1.);
                        split.ratio = (start_ratio + delta_ratio).clamp(0.22, 0.78);
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let split_ended = this.ide_surface.split_drag.take().is_some();
                        if this.ide_surface.explorer_drag.take().is_some()
                            || this.ide_surface.dock_drag.take().is_some()
                        {
                            this.save_prefs();
                            cx.notify();
                        } else if split_ended {
                            cx.notify();
                        }
                    }),
                )
            })
            .child(toolbar)
            .child(vs_toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(rail)
                    .children(explorer)
                    .children(explorer_grip)
                    .child(main),
            )
            .child(status)
            .when_some(kantor_ui::overlay::menu_shield(window), |root, shield| {
                root.child(shield)
            })
            .child(palette)
            .child(goto_line)
            .child(rename)
            .child(create_entry)
            .child(file_actions)
            .child(tab_actions)
            .child(settings)
            .child(self.branch_dialog.clone())
            .child(self.quick_edit_dialog.clone())
            .child(toast)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_vs_menu_bar(
        &self,
        s: &StudioPalette,
        valid: bool,
        has_editor: bool,
        active_dirty: bool,
        any_dirty: bool,
        debugging: bool,
        debug_running: bool,
        paused: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let km = self.prefs.ide_keymap;
        let open_menu = self.open_menu;
        let menu_btn = |id: &'static str,
                        label: &'static str,
                        menu: Menu,
                        rows: Vec<AnyElement>,
                        width: f32,
                        cx: &mut Context<Self>| {
            let open = open_menu == Some(menu);
            let trigger = Tactile::ghost(id, s)
                .h(px(24.))
                .px(px(7.))
                .radius(4.)
                .lit(open)
                .text_size(px(FS_META))
                .ink(if open { s.ink } else { s.text }, s.ink)
                .child(label)
                .on_press(cx, move |this, _, cx| this.toggle_menu(menu, cx));
            if open {
                menu_host(
                    trigger,
                    self.render_menu(menu, MenuPlacement::BelowStart, width, rows, s, cx),
                )
            } else {
                div().child(trigger)
            }
        };

        // 1. File (文件)
        let file_rows = if open_menu == Some(Menu::IdeMenuFile) {
            let active_path = self.active_source_path();
            let save_path = active_path.clone();
            let close_path = active_path;
            vec![
            menu_icon_item("vs-m-new-file", ProIcon::PageDoc, loc.pick("新建文件", "New File"), s)
                .disabled(!valid)
                .child(menu_hint(km.hint(IdeAction::NewFile), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_ide_create_entry(EntryKind::File, window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-new-folder", ProIcon::FolderPlus, loc.pick("新建文件夹", "New Folder"), s)
                .disabled(!valid)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_ide_create_entry(EntryKind::Directory, window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-open-folder", ProIcon::FolderOpen, loc.pick("打开文件夹…", "Open Folder…"), s)
                .child(menu_hint(km.hint(IdeAction::OpenFolder), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.pick_ide_folder(window, cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-save", ProIcon::Check, loc.pick("保存", "Save"), s)
                .disabled(!active_dirty)
                .child(menu_hint(km.hint(IdeAction::Save), s))
                .on_press(cx, move |this, _, cx| {
                    this.close_menu(cx);
                    if let Some(ref p) = save_path {
                        this.save_workspace_source(p, cx);
                    }
                })
                .into_any_element(),
            menu_icon_item("vs-m-save-all", ProIcon::Check, loc.pick("全部保存", "Save All"), s)
                .disabled(!any_dirty)
                .child(menu_hint(km.hint(IdeAction::SaveAll), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.save_all_workspace_sources(cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-close-tab", ProIcon::Close, loc.pick("关闭当前标签页", "Close Tab"), s)
                .disabled(close_path.is_none())
                .child(menu_hint(km.hint(IdeAction::CloseTab), s))
                .on_press(cx, move |this, window, cx| {
                    this.close_menu(cx);
                    this.close_active_ide_tab(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-close-all", ProIcon::Close, loc.pick("关闭全部标签页", "Close All Tabs"), s)
                .disabled(self.code_tab_order.is_empty() && self.ide_surface.split.is_none())
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.close_all_ide_tabs(window, cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-back-kwork", ProIcon::Thread, loc.pick("切换回 Kwork 对话", "Switch to Kwork"), s)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.set_desktop_mode(DesktopMode::Kwork, window, cx);
                })
                .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        // 2. Edit (编辑)
        let edit_rows = if open_menu == Some(Menu::IdeMenuEdit) {
            vec![
            menu_icon_item("vs-m-undo", ProIcon::ArrowLeft, loc.pick("撤销", "Undo"), s)
                .disabled(!has_editor)
                .child(menu_hint("⌘Z", s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.dispatch_editor_undo(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-redo", ProIcon::ArrowRight, loc.pick("重做", "Redo"), s)
                .disabled(!has_editor)
                .child(menu_hint("⌘⇧Z", s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.dispatch_editor_redo(window, cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-find-file", ProIcon::Search, loc.pick("在当前文件中查找", "Find in File"), s)
                .disabled(!has_editor)
                .child(menu_hint("⌘F", s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.dispatch_editor_find(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-replace-file", ProIcon::Search, loc.pick("在当前文件中替换", "Replace in File"), s)
                .disabled(!has_editor)
                .child(menu_hint("⌘R", s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.dispatch_editor_replace(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-find-files", ProIcon::Search, loc.pick("在文件中查找", "Find in Files"), s)
                .child(menu_hint(km.hint(IdeAction::FindInFiles), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_ide_search(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-goto-line", ProIcon::List, loc.pick("转到行…", "Go to Line…"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::GoToLine), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_ide_goto_line(window, cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-dup-line", ProIcon::Copy, loc.pick("复制当前行", "Duplicate Line"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::DuplicateLine), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.duplicate_active_source_line(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-del-line", ProIcon::Trash, loc.pick("删除当前行", "Delete Line"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::DeleteLine), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.delete_active_source_line(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-comment", ProIcon::Code, loc.pick("切换行注释", "Toggle Line Comment"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ToggleLineComment), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.toggle_active_source_comment(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-format", ProIcon::Sparkles, loc.pick("格式化文档", "Format Document"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::FormatCode), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.format_ide_source(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-rename", ProIcon::Note, loc.pick("重命名符号", "Rename Symbol"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::RenameSymbol), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_symbol_rename(window, cx);
                })
                .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        // 3. View (视图)
        let view_rows = if open_menu == Some(Menu::IdeMenuView) {
            vec![
            menu_icon_item("vs-m-explorer", ProIcon::Folder, loc.pick("解决方案资源管理器", "Solution Explorer"), s)
                .child(menu_hint(km.hint(IdeAction::ToggleExplorer), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_ide_file_view(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-outline", ProIcon::List, loc.pick("类视图 / 文件结构", "Structure & Outline"), s)
                .child(menu_hint(km.hint(IdeAction::FileStructure), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_code_navigation(NavigationMode::Outline, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-git", ProIcon::GitBranch, loc.pick("Git 更改", "Git Changes"), s)
                .child(menu_hint(km.hint(IdeAction::OpenGitChanges), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_ide_git_view(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-plugins", ProIcon::Sparkles, loc.pick("扩展与主题插件", "Extensions & Themes"), s)
                .child(menu_hint(km.hint(IdeAction::OpenPlugins), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.toggle_ide_plugins_panel(cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-errors", ProIcon::AlertTriangle, loc.pick("错误列表", "Error List"), s)
                .child(menu_hint(km.hint(IdeAction::OpenProblems), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_ide_problems(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-output", ProIcon::Bolt, loc.pick("输出", "Output"), s)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.show_ide_output(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-terminal", ProIcon::Terminal, loc.pick("终端", "Terminal"), s)
                .child(menu_hint(km.hint(IdeAction::ToggleTerminal), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.show_ide_terminal(cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-wrap", ProIcon::Code, loc.pick("自动换行", "Word Wrap"), s)
                .child(menu_hint("⌥Z", s))
                .when(self.prefs.ide_word_wrap, |r| r.child(menu_check(s)))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.toggle_ide_word_wrap(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-ws", ProIcon::Eye, loc.pick("显示空白字符", "View Whitespace"), s)
                .when(self.prefs.ide_show_whitespaces, |r| r.child(menu_check(s)))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.toggle_ide_show_whitespaces(window, cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item(
                "vs-m-split-right",
                ProIcon::SidebarRight,
                loc.pick("向右拆分编辑器 (左右分屏)", "Split Editor Right"),
                s,
            )
            .disabled(!has_editor && self.code_tab_order.is_empty())
            .child(menu_hint("⌘\\", s))
            .on_press(cx, |this, window, cx| {
                this.close_menu(cx);
                this.split_ide_editor(IdeSplitDirection::Vertical, None, window, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "vs-m-split-down",
                ProIcon::PanelBottom,
                loc.pick("向下拆分编辑器 (上下分屏)", "Split Editor Down"),
                s,
            )
            .disabled(!has_editor && self.code_tab_order.is_empty())
            .child(menu_hint("⌘⇧\\", s))
            .on_press(cx, |this, window, cx| {
                this.close_menu(cx);
                this.split_ide_editor(IdeSplitDirection::Horizontal, None, window, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "vs-m-split-toggle",
                ProIcon::Refresh,
                loc.pick("切换分屏方向 (左右 ↔ 上下)", "Toggle Split Orientation"),
                s,
            )
            .disabled(!self.ide_split_active())
            .on_press(cx, |this, _, cx| {
                this.close_menu(cx);
                this.toggle_ide_split_direction(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "vs-m-split-close",
                ProIcon::Close,
                loc.pick("关闭分屏", "Close Split"),
                s,
            )
            .disabled(!self.ide_split_active())
            .on_press(cx, |this, _, cx| {
                this.close_menu(cx);
                this.close_ide_split(cx);
            })
            .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        // 4. Build (生成)
        let build_rows = if open_menu == Some(Menu::IdeMenuBuild) {
            vec![
            menu_icon_item("vs-m-build", ProIcon::Bolt, loc.pick("生成解决方案", "Build Solution"), s)
                .disabled(!valid)
                .child(menu_hint(km.hint(IdeAction::BuildProject), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.build_selected_workspace(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-check", ProIcon::Check, loc.pick("快速语法检查 (Check)", "Check Workspace"), s)
                .disabled(!valid)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.start_cargo_task(CargoTask::Check, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-clean", ProIcon::Trash, loc.pick("清理解决方案 (Clean)", "Clean Solution"), s)
                .disabled(!valid)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.clean_selected_workspace(cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-cfg-debug", ProIcon::Sliders, loc.pick("配置: Debug", "Configuration: Debug"), s)
                .when(!self.prefs.ide_build_release, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.prefs.ide_build_release = false;
                    this.save_prefs();
                    this.close_menu(cx);
                    cx.notify();
                })
                .into_any_element(),
            menu_icon_item("vs-m-cfg-release", ProIcon::Sliders, loc.pick("配置: Release", "Configuration: Release"), s)
                .when(self.prefs.ide_build_release, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.prefs.ide_build_release = true;
                    this.save_prefs();
                    this.close_menu(cx);
                    cx.notify();
                })
                .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        // 5. Debug (调试)
        let debug_rows = if open_menu == Some(Menu::IdeMenuDebug) {
            vec![
            menu_icon_item(
                "vs-m-dbg-start",
                ProIcon::Play,
                if paused {
                    loc.pick("继续调试", "Continue")
                } else {
                    loc.pick("启动调试", "Start Debugging")
                },
                s,
            )
            .disabled(!valid)
            .child(menu_hint(km.hint(IdeAction::DebugStartOrContinue), s))
            .on_press(cx, |this, _, cx| {
                this.close_menu(cx);
                this.debug_or_continue(cx);
            })
            .into_any_element(),
            menu_icon_item("vs-m-dbg-run", ProIcon::Play, loc.pick("开始执行(不调试)", "Start Without Debugging"), s)
                .disabled(!valid)
                .child(menu_hint(km.hint(IdeAction::RunProject), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.run_ide_project(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-dbg-pause", ProIcon::Pause, loc.pick("暂停 / 全部中断", "Break All"), s)
                .disabled(!debug_running)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.debug_pause(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-dbg-stop", ProIcon::Close, loc.pick("停止调试", "Stop Debugging"), s)
                .disabled(!debugging)
                .child(menu_hint(km.hint(IdeAction::DebugStop), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.stop_ide_debug(cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-step-over", ProIcon::ArrowRight, loc.pick("逐过程 (Step Over)", "Step Over"), s)
                .disabled(!paused)
                .child(menu_hint(km.hint(IdeAction::DebugStepOver), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.debug_step_over(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-step-into", ProIcon::ArrowDown, loc.pick("逐语句 (Step Into)", "Step Into"), s)
                .disabled(!paused)
                .child(menu_hint(km.hint(IdeAction::DebugStepInto), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.debug_step_into(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-step-out", ProIcon::ArrowUp, loc.pick("跳出 (Step Out)", "Step Out"), s)
                .disabled(!paused)
                .child(menu_hint(km.hint(IdeAction::DebugStepOut), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.debug_step_out(cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-bp-toggle", ProIcon::Activity, loc.pick("切换断点", "Toggle Breakpoint"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::DebugToggleBreakpoint), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.toggle_source_breakpoint(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-bp-clear", ProIcon::Trash, loc.pick("删除所有断点", "Delete All Breakpoints"), s)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.clear_workspace_breakpoints(cx);
                })
                .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        // 6. Test (测试)
        let test_rows = if open_menu == Some(Menu::IdeMenuTest) {
            vec![
            menu_icon_item("vs-m-test-open", ProIcon::Check, loc.pick("测试资源管理器", "Test Explorer"), s)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_test_explorer(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-test-discover", ProIcon::Refresh, loc.pick("发现所有测试", "Discover Tests"), s)
                .disabled(!valid)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.discover_ide_tests(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-test-run-all", ProIcon::Play, loc.pick("运行所有测试", "Run All Tests"), s)
                .disabled(!valid)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.run_all_ide_tests(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-test-rerun-fail", ProIcon::Refresh, loc.pick("重跑失败的测试", "Rerun Failed Tests"), s)
                .disabled(!valid)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.rerun_failed_ide_tests(window, cx);
                })
                .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        div()
            .flex()
            .items_center()
            .gap(px(1.))
            .child(menu_btn("vs-menu-file", loc.pick("文件", "File"), Menu::IdeMenuFile, file_rows, 224., cx))
            .child(menu_btn("vs-menu-edit", loc.pick("编辑", "Edit"), Menu::IdeMenuEdit, edit_rows, 232., cx))
            .child(menu_btn("vs-menu-view", loc.pick("视图", "View"), Menu::IdeMenuView, view_rows, 226., cx))
            .child(menu_btn("vs-menu-build", loc.pick("生成", "Build"), Menu::IdeMenuBuild, build_rows, 224., cx))
            .child(menu_btn("vs-menu-debug", loc.pick("调试", "Debug"), Menu::IdeMenuDebug, debug_rows, 236., cx))
            .child(menu_btn("vs-menu-test", loc.pick("测试", "Test"), Menu::IdeMenuTest, test_rows, 210., cx))
    }

    fn render_ide_tab_actions(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(menu @ Menu::IdeTabActions(_)) = self.open_menu else {
            return div().into_any_element();
        };
        let Some(path) = self.ide_surface.tab_menu_target.clone() else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let rel = path.display().to_string();
        let rows = if self.ide_surface.tab_menu_secondary {
            let (p_close, p_reveal) = (path.clone(), path);
            vec![
                menu_icon_item("tab-ctx-sec-close", ProIcon::Close, loc.pick("关闭此分屏标签页", "Close Split Tab"), s)
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.close_ide_split_tab(&p_close, window, cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-sec-dir", ProIcon::Refresh, loc.pick("切换分屏方向 (左右 ↔ 上下)", "Toggle Split Orientation"), s)
                    .on_press(cx, |this, _, cx| {
                        this.close_menu(cx);
                        this.toggle_ide_split_direction(cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-sec-swap", ProIcon::Refresh, loc.pick("交换两个分屏窗格", "Swap Split Panes"), s)
                    .on_press(cx, |this, _, cx| {
                        this.close_menu(cx);
                        this.swap_ide_split_panes(cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-sec-close-split", ProIcon::Close, loc.pick("关闭分屏", "Close Split"), s)
                    .on_press(cx, |this, _, cx| {
                        this.close_menu(cx);
                        this.close_ide_split(cx);
                    })
                    .into_any_element(),
                menu_divider(s).into_any_element(),
                menu_icon_item("tab-ctx-copy", ProIcon::Copy, loc.pick("复制相对路径", "Copy Relative Path"), s)
                    .on_press(cx, move |this, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(rel.clone()));
                        this.close_menu(cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-reveal", ProIcon::Eye, loc.pick("在解决方案资源管理器中定位", "Reveal in Solution Explorer"), s)
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.open_ide_file_view(cx);
                        this.reveal_restored_ide_file(&p_reveal, window, cx);
                    })
                    .into_any_element(),
            ]
        } else {
            let (p_close, p_others, p_right, p_split_v, p_split_h, p_reveal) = (
                path.clone(),
                path.clone(),
                path.clone(),
                path.clone(),
                path.clone(),
                path,
            );
            vec![
                menu_icon_item("tab-ctx-split-v", ProIcon::SidebarRight, loc.pick("在右侧分屏打开", "Split Right"), s)
                    .child(menu_hint("⌘\\", s))
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.split_ide_editor(IdeSplitDirection::Vertical, Some(p_split_v.clone()), window, cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-split-h", ProIcon::PanelBottom, loc.pick("在下方分屏打开", "Split Down"), s)
                    .child(menu_hint("⌘⇧\\", s))
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.split_ide_editor(IdeSplitDirection::Horizontal, Some(p_split_h.clone()), window, cx);
                    })
                    .into_any_element(),
                menu_divider(s).into_any_element(),
                menu_icon_item("tab-ctx-close", ProIcon::Close, loc.pick("关闭", "Close"), s)
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.request_ide_close_tab(&p_close, window, cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-others", ProIcon::Close, loc.pick("关闭其他标签页", "Close Others"), s)
                    .disabled(self.code_tab_order.len() <= 1)
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.close_other_ide_tabs(&p_others, window, cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-right", ProIcon::ArrowRight, loc.pick("关闭右侧标签页", "Close Tabs to the Right"), s)
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.close_ide_tabs_to_right(&p_right, window, cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-all", ProIcon::Close, loc.pick("关闭全部标签页", "Close All Tabs"), s)
                    .on_press(cx, |this, window, cx| {
                        this.close_menu(cx);
                        this.close_all_ide_tabs(window, cx);
                    })
                    .into_any_element(),
                menu_divider(s).into_any_element(),
                menu_icon_item("tab-ctx-copy", ProIcon::Copy, loc.pick("复制相对路径", "Copy Relative Path"), s)
                    .on_press(cx, move |this, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(rel.clone()));
                        this.close_menu(cx);
                    })
                    .into_any_element(),
                menu_icon_item("tab-ctx-reveal", ProIcon::Eye, loc.pick("在解决方案资源管理器中定位", "Reveal in Solution Explorer"), s)
                    .on_press(cx, move |this, window, cx| {
                        this.close_menu(cx);
                        this.open_ide_file_view(cx);
                        this.reveal_restored_ide_file(&p_reveal, window, cx);
                    })
                    .into_any_element(),
            ]
        };
        self.render_menu_at_cursor(menu, MenuPlacement::BelowStart, 224., rows, s, cx)
    }

    fn render_ide_start(
        &self,
        valid: bool,
        project: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let keymap = self.prefs.ide_keymap;
        let title = if valid {
            project.to_owned()
        } else {
            loc.pick("KDE 工作台 · 打开本地项目", "KDE Workbench · Open a local project").to_owned()
        };
        let quick_open = format!(
            "{}   {}",
            loc.pick("查找文件", "Find a file"),
            keymap.hint(IdeAction::QuickOpenFile)
        );
        let search_files = format!(
            "{}   {}",
            loc.pick("项目搜索", "Find in files"),
            keymap.hint(IdeAction::FindInFiles)
        );
        let plugins_lbl = format!(
            "{}   {}",
            loc.pick("插件与主题", "Plugins & Themes"),
            keymap.hint(IdeAction::OpenPlugins)
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(36.))
            .px(px(20.))
            .gap(px(14.))
            .child(
                div()
                    .size(px(56.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(s.line_soft)
                    .bg(s.card)
                    .child(pro_icon(ProIcon::Code, 26., s.primary)),
            )
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(format!(
                        "{} · {} · {} · {}",
                        loc.pick("KDE 工作台", "KDE Workbench"),
                        cx.try_global::<crate::ActiveIdeTheme>()
                            .map(|g| g.0.name.clone())
                            .unwrap_or_else(|| "Atom One Dark".into()),
                        keymap.short_badge(),
                        mono_font(cx)
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(7.))
                    .when(valid, |row| {
                        row.child(
                            primary_button_sm("ide-start-find", quick_open, s)
                                .on_press(cx, |this, window, cx| {
                                    this.toggle_command_palette(window, cx)
                                }),
                        )
                        .child(
                            soft_button_sm("ide-start-search", search_files, s)
                                .on_press(cx, |this, window, cx| {
                                    this.ide_surface.plugins_open = false;
                                    this.open_ide_search(window, cx);
                                }),
                        )
                    })
                    .child(
                        soft_button_sm("ide-start-plugins", plugins_lbl, s)
                            .on_press(cx, |this, _, cx| this.toggle_ide_plugins_panel(cx)),
                    )
                    .child(
                        soft_button_sm(
                            "ide-start-open",
                            loc.pick("打开文件夹…", "Open folder…"),
                            s,
                        )
                        .on_press(cx, |this, window, cx| this.pick_ide_folder(window, cx)),
                    ),
            )
            .child(
                div()
                    .mt(px(8.))
                    .w(px(460.))
                    .max_w_full()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(s.line_soft)
                    .bg(s.stage)
                    .px(px(14.))
                    .py(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.muted)
                            .child(format!(
                                "{} · {}",
                                loc.pick("快捷键速查", "Keymap Quick Reference"),
                                keymap.label(loc)
                            )),
                    )
                    .children(
                        [
                            (loc.pick("快速打开文件", "Quick Open File"), keymap.hint(IdeAction::QuickOpenFile)),
                            (loc.pick("项目全文搜索", "Find in Files"), keymap.hint(IdeAction::FindInFiles)),
                            (loc.pick("跳转到定义 / 重命名", "Go to Definition / Rename"), keymap.hint(IdeAction::GoToDefinition)),
                            (loc.pick("格式化文档", "Format Document"), keymap.hint(IdeAction::FormatCode)),
                            (loc.pick("生成解决方案", "Build Solution"), keymap.hint(IdeAction::BuildProject)),
                            (loc.pick("启动调试 / 逐过程 / 逐语句", "Debug / Step Over / Step Into"), keymap.hint(IdeAction::DebugStartOrContinue)),
                        ]
                        .into_iter()
                        .map(|(name, chord)| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(FS_TAG))
                                .child(div().text_color(s.text).child(name))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(s.surface)
                                        .border_1()
                                        .border_color(s.line_soft)
                                        .font_family(mono_font(cx))
                                        .text_color(s.primary)
                                        .child(chord),
                                )
                        }),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{studio_hub::workspace_preview, workbench::WorkbenchConfig};

    #[::core::prelude::v1::test]
    fn switching_modes_uses_an_independent_local_folder_and_preserves_unsaved_source() {
        let temp = tempfile::tempdir().unwrap();
        let chat_root = temp.path().join("chat");
        let ide_root = temp.path().join("development");
        std::fs::create_dir(&chat_root).unwrap();
        std::fs::create_dir(&ide_root).unwrap();
        let chat_root = chat_root.canonicalize().unwrap();
        let ide_root = ide_root.canonicalize().unwrap();
        let path = PathBuf::from("main.k");
        std::fs::write(ide_root.join(&path), "fn main() {}").unwrap();
        let config = WorkbenchConfig {
            workspace_dir: chat_root.clone(),
            chat_dir: temp.path().join("chats"),
            docs_dir: temp.path().join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.prefs.ide_workspace = Some(ide_root.clone());
                wb.main_stage_view = MainStageView::AgentSpace;
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert_eq!(wb.effective_workspace_dir(), ide_root);
                assert!(!wb.can_prompt_from_palette());
                assert!(
                    !wb.filtered_palette_items()
                        .iter()
                        .any(|item| item.id == "windows_build")
                );
                let mut preview =
                    workspace_preview(&ide_root, path.clone(), "fn main() {}".into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(&path, preview, wb.desktop_mode, window, cx);
                assert_eq!(wb.active_source_path(), Some(path.clone()));
                wb.source_editor(&path).unwrap().update(cx, |editor, cx| {
                    editor.replace_all("fn main() { print(42) }", window, cx);
                });
            })
        });
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert!(wb.source_is_dirty(&path));
                wb.set_desktop_mode(DesktopMode::Kwork, window, cx);
                assert_eq!(wb.effective_workspace_dir(), chat_root);
                assert_eq!(wb.main_stage_view, MainStageView::AgentSpace);
                assert!(wb.source_editor(&path).is_none());
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert_eq!(wb.active_source_path(), Some(path.clone()));
                assert!(wb.source_is_dirty(&path));
            })
        });
    }

    #[cfg(all(unix, debug_assertions))]
    #[::core::prelude::v1::test]
    fn mode_picker_keeps_both_interactive_shells_alive() {
        use crate::prefs::SidebarMode;
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let chat_root = root.join("chat-project");
        let ide_root = root.join("ide-project");
        std::fs::create_dir(&chat_root).unwrap();
        std::fs::create_dir(&ide_root).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: chat_root.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) = app.add_window_view(|window, cx| {
            let mut wb = KarWorkbench::new(config, window, cx);
            wb.set_sidebar_mode(SidebarMode::Expanded, cx);
            wb.prefs.ide_workspace = Some(ide_root.clone());
            wb
        });
        let kwork_shell = window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.ensure_interactive_pty(cx);
                let shell = wb.active_pty.clone().unwrap();
                shell
                    .send_line("KWORK_SWITCH_PROBE=conversation-shell")
                    .unwrap();
                wb.open_test_explorer(window, cx);
                shell
            })
        });
        window.run_until_parked();
        let mode_toggle = window.debug_bounds("desktop-mode-switch").unwrap();
        window.simulate_click(mode_toggle.center(), Modifiers::default());
        let ide_shell = window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                assert!(wb.ide_active());
                assert_eq!(wb.effective_workspace_dir(), ide_root);
                assert!(!wb.test_explorer_visible());
                assert!(wb.active_pty.is_none());
                wb.ensure_interactive_pty(cx);
                let shell = wb.active_pty.clone().unwrap();
                assert!(!Arc::ptr_eq(&shell, &kwork_shell));
                shell.send_line("KWORK_SWITCH_PROBE=editor-shell").unwrap();
                shell
            })
        });
        window.run_until_parked();
        let mode_toggle = window.debug_bounds("desktop-mode-switch").unwrap();
        window.simulate_click(mode_toggle.center(), Modifiers::default());
        let command = "printf '%s' \"$KWORK_SWITCH_PROBE\" > switch-proof.txt";
        window.update(|_, cx| {
            let wb = view.read(cx);
            assert!(!wb.ide_active());
            assert_eq!(wb.effective_workspace_dir(), chat_root);
            assert!(wb.test_explorer_visible());
            let restored = wb.active_pty.as_ref().unwrap();
            assert!(Arc::ptr_eq(restored, &kwork_shell));
            restored.send_line(command).unwrap();
        });
        window.run_until_parked();
        let mode_toggle = window.debug_bounds("desktop-mode-switch").unwrap();
        window.simulate_click(mode_toggle.center(), Modifiers::default());
        window.update(|_, cx| {
            let wb = view.read(cx);
            assert!(wb.ide_active());
            let restored = wb.active_pty.as_ref().unwrap();
            assert!(Arc::ptr_eq(restored, &ide_shell));
            restored.send_line(command).unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        for (project, expected) in [
            (chat_root, "conversation-shell"),
            (ide_root, "editor-shell"),
        ] {
            loop {
                let output = std::fs::read_to_string(project.join("switch-proof.txt")).ok();
                if output.as_deref() == Some(expected) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "The shell state did not survive. Got {output:?}"
                );
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn adversarial_ide_defaults_themes_keymap_fira_code_and_editor_actions() {
        use crate::{
            ide_keymap::IdeKeymapPreset,
            ide_plugins::IdeIconPack,
            ide_theme::DEFAULT_IDE_THEME_ID,
            prefs::DesktopPreferences,
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ide_root = root.join("vs-studio");
        std::fs::create_dir(&ide_root).unwrap();
        let path = PathBuf::from("src/app.rs");
        std::fs::create_dir_all(ide_root.join("src")).unwrap();
        let initial = "fn 主函数() {\n    let 火箭 = \"🚀\";\n}\n";
        std::fs::write(ide_root.join(&path), initial).unwrap();
        let second = PathBuf::from("src/extra.rs");
        std::fs::write(ide_root.join(&second), "pub const N: usize = 1;\n").unwrap();

        let chat_dir = root.join("chats");
        let config = WorkbenchConfig {
            workspace_dir: root.clone(),
            chat_dir: chat_dir.clone(),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                // 1. Verify exact requested defaults: Atom One Dark, IDEA keymap, Fira Code, Atom Material icons.
                assert_eq!(wb.prefs.ide_theme_id, DEFAULT_IDE_THEME_ID);
                assert_eq!(wb.prefs.ide_keymap, IdeKeymapPreset::IntelliJIdea);
                assert_eq!(wb.prefs.ide_icon_pack, IdeIconPack::AtomMaterial);
                assert_eq!(cx.global::<crate::ActiveIdeTheme>().0.id, "atom-one-dark");
                assert_eq!(crate::ui_primitives::mono_font(cx).as_ref(), "Fira Code");

                // 2. Enter IDE mode from Light Kwork and verify ZERO light-mode bleed onto Atom One Dark!
                wb.prefs.ide_workspace = Some(ide_root.clone());
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                let atom = crate::ide_theme::atom_one_dark();
                let gpui_theme = gpui_kit::component::Theme::global(cx);
                assert!(gpui_theme.is_dark(), "IDE Atom One Dark must switch GPUI Kit Theme to dark mode");
                assert_eq!(gpui_theme.highlight_theme.name, "Atom One Dark");
                assert_eq!(gpui_theme.colors.border, atom.indent_guide(), "indent guides must use subtle dark tone, never light white");
                assert_eq!(gpui_theme.colors.muted_foreground, atom.muted(), "line numbers must use legible dark-theme muted ink");
                assert_eq!(gpui_theme.colors.caret, atom.caret_color());
                assert_eq!(gpui_theme.colors.background, atom.editor_bg());
                assert_eq!(crate::ui_primitives::mono_font(cx).as_ref(), "Fira Code");

                let mut preview = workspace_preview(&ide_root, path.clone(), initial.into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(&path, preview, DesktopMode::Ide, window, cx);
                let mut preview2 = workspace_preview(
                    &ide_root,
                    second.clone(),
                    "pub const N: usize = 1;\n".into(),
                    false,
                );
                preview2.editable = true;
                wb.workspace_file_loaded(&second, preview2, DesktopMode::Ide, window, cx);
                wb.open_workspace_code_tab(second.clone(), cx);
                wb.open_workspace_code_tab(path.clone(), cx);

                // Navigate Back / Forward across tabs (Visual Studio ⌃- / ⌃⇧-).
                assert!(wb.can_ide_nav_back());
                wb.ide_nav_back(window, cx);
                assert_eq!(wb.active_source_path().as_deref(), Some(second.as_path()));
                assert!(wb.can_ide_nav_forward());
                wb.ide_nav_forward(window, cx);
                assert_eq!(wb.active_source_path().as_deref(), Some(path.as_path()));

                // Word Wrap & Show Whitespace toggles + Output vs Terminal dock tabs.
                assert!(!wb.prefs.ide_word_wrap);
                wb.toggle_ide_word_wrap(window, cx);
                assert!(wb.prefs.ide_word_wrap);
                wb.toggle_ide_show_whitespaces(window, cx);
                assert!(wb.prefs.ide_show_whitespaces);
                wb.show_ide_output(cx);
                assert!(wb.ide_surface.output_visible && wb.bottom_terminal_open);
                wb.show_ide_terminal(cx);
                assert!(!wb.ide_surface.output_visible && wb.bottom_terminal_open);
                assert_eq!(wb.active_source_line_ending(), Some("LF"));

                // Jump to line 2 with adversarial & valid inputs.
                assert!(!wb.jump_active_source_to_line("", window, cx));
                assert!(!wb.jump_active_source_to_line("0", window, cx));
                assert!(!wb.jump_active_source_to_line("-5", window, cx));
                assert!(!wb.jump_active_source_to_line("abc:🚀", window, cx));
                assert!(wb.jump_active_source_to_line("2:5", window, cx));
                assert_eq!(wb.active_source_cursor_1based(cx).map(|(l, _)| l), Some(2));

                // Toggle comment on line 2 (Rust `//`), then toggle back.
                assert!(wb.toggle_active_source_comment(window, cx));
                let commented = wb.source_editor(&path).unwrap().read(cx).value().to_string();
                assert!(commented.contains("    // let 火箭 = \"🚀\";"));
                assert!(wb.toggle_active_source_comment(window, cx));
                let uncommented = wb.source_editor(&path).unwrap().read(cx).value().to_string();
                assert_eq!(uncommented, initial);

                // Duplicate line 2 (IDEA Cmd+D), then delete the duplicate (IDEA Cmd+Backspace).
                assert!(wb.duplicate_active_source_line(window, cx));
                let duped = wb.source_editor(&path).unwrap().read(cx).value().to_string();
                assert_eq!(duped.matches("let 火箭").count(), 2);
                assert!(wb.delete_active_source_line(window, cx));
                assert_eq!(
                    wb.source_editor(&path).unwrap().read(cx).value().to_string(),
                    initial
                );

                // Move line up/down and clamp safely at boundaries.
                assert!(wb.jump_active_source_to_line("1:1", window, cx));
                assert!(!wb.move_active_source_line(true, window, cx));
                assert!(wb.move_active_source_line(false, window, cx));
                assert!(wb.move_active_source_line(true, window, cx));

                // 3. Exercise user-replaceable plugins: theme swap, keymap swap, icon pack swap, custom template, close other tabs.
                wb.toggle_ide_plugins_panel(cx);
                assert!(wb.ide_surface.plugins_open);
                wb.select_ide_theme_plugin("visual-studio-dark".into(), cx);
                assert_eq!(
                    cx.global::<crate::ActiveIdeTheme>().0.id,
                    "visual-studio-dark"
                );
                wb.select_ide_keymap_plugin(IdeKeymapPreset::VisualStudio, cx);
                wb.select_ide_icon_pack(IdeIconPack::VisualStudio, cx);
                wb.toggle_ide_extension("ui.git_decorations", cx);
                wb.close_other_ide_tabs(&path, window, cx);
                assert_eq!(wb.code_tab_order, vec![path.clone()]);

                // 4. Activity Bar drag-to-reorder & move-to-end & persistence.
                assert_eq!(wb.prefs.ide_activity_order, IdeActivityItem::DEFAULT_ORDER);
                wb.reorder_ide_activity_bar(IdeActivityItem::Plugins, IdeActivityItem::Files, cx);
                assert_eq!(wb.prefs.ide_activity_order[0], IdeActivityItem::Plugins);
                assert_eq!(wb.prefs.ide_activity_order[1], IdeActivityItem::Files);
                wb.move_ide_activity_bar_to_end(IdeActivityItem::Search, cx);
                assert_eq!(
                    wb.prefs.ide_activity_order.last().copied(),
                    Some(IdeActivityItem::Search)
                );
                wb.prefs.save(&chat_dir);

                // 5. Return to Kwork Light mode and verify clean theme restoration (zero dark IDE bleed back into Kwork).
                wb.set_desktop_mode(DesktopMode::Kwork, window, cx);
                assert!(
                    !gpui_kit::component::Theme::global(cx).is_dark(),
                    "Returning to Kwork Light mode must restore light GPUI Kit theme"
                );
            })
        });

        let reloaded = DesktopPreferences::load(&chat_dir);
        assert_eq!(reloaded.ide_theme_id, "visual-studio-dark");
        assert_eq!(reloaded.ide_keymap, IdeKeymapPreset::VisualStudio);
        assert_eq!(reloaded.ide_icon_pack, IdeIconPack::VisualStudio);
        assert!(reloaded.ide_disabled_plugins.contains("ui.git_decorations"));
        assert_eq!(reloaded.ide_activity_order[0], IdeActivityItem::Plugins);
        assert_eq!(
            reloaded.ide_activity_order.last().copied(),
            Some(IdeActivityItem::Search)
        );
        // Normalization handles duplicates and missing entries safely.
        let normalized = normalize_ide_activity_order(&[
            IdeActivityItem::Terminal,
            IdeActivityItem::Terminal,
        ]);
        assert_eq!(normalized.len(), IdeActivityItem::DEFAULT_ORDER.len());
        assert_eq!(normalized[0], IdeActivityItem::Terminal);
    }

    #[::core::prelude::v1::test]
    fn visual_studio_toolbar_menus_undo_redo_and_dock_tabs_work() {
        use crate::studio_hub::workspace_preview;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ide_root = root.join("vs-interactive");
        std::fs::create_dir(&ide_root).unwrap();
        let f1 = PathBuf::from("a.rs");
        let f2 = PathBuf::from("b.rs");
        let f3 = PathBuf::from("c.rs");
        for (p, body) in [
            (&f1, "fn alpha() {}\n"),
            (&f2, "fn beta() {}\n"),
            (&f3, "fn gamma() {}\n"),
        ] {
            std::fs::write(ide_root.join(p), body).unwrap();
        }
        let config = WorkbenchConfig {
            workspace_dir: ide_root.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.prefs.ide_workspace = Some(ide_root.clone());
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                for (p, body) in [
                    (&f1, "fn alpha() {}\n"),
                    (&f2, "fn beta() {}\n"),
                    (&f3, "fn gamma() {}\n"),
                ] {
                    let mut preview = workspace_preview(&ide_root, p.clone(), body.into(), false);
                    preview.editable = true;
                    wb.workspace_file_loaded(p, preview, DesktopMode::Ide, window, cx);
                }
                wb.open_workspace_code_tab(f1.clone(), cx);
                wb.focus_source_editor(&f1, window, cx);
            })
        });
        // Let GPUI mount & render `Editor` into the window dispatch tree (just like live UI).
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                // 1. Real Undo / Redo via toolbar dispatch helper on live rendered editor.
                wb.toggle_active_source_comment(window, cx);
                assert!(
                    wb.source_editor(&f1)
                        .unwrap()
                        .read(cx)
                        .value()
                        .starts_with("// fn alpha")
                );
                wb.dispatch_editor_undo(window, cx);
            })
        });
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert_eq!(
                    wb.source_editor(&f1).unwrap().read(cx).value().as_ref(),
                    "fn alpha() {}\n",
                    "Toolbar Undo must revert the edit via deferred action dispatch"
                );
                wb.dispatch_editor_redo(window, cx);
            })
        });
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert!(
                    wb.source_editor(&f1)
                        .unwrap()
                        .read(cx)
                        .value()
                        .starts_with("// fn alpha"),
                    "Toolbar Redo must re-apply the undone edit"
                );
                // Undo back to disk content so the dirty flag clears and tabs close cleanly.
                wb.dispatch_editor_undo(window, cx);
            })
        });
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert!(
                    !wb.source_is_dirty(&f1),
                    "Undoing back to disk content must clear the dirty flag"
                );

                // 2. Verify all 6 Visual Studio menus open and Escape closes any of them.
                for menu in [
                    Menu::IdeMenuFile,
                    Menu::IdeMenuEdit,
                    Menu::IdeMenuView,
                    Menu::IdeMenuBuild,
                    Menu::IdeMenuDebug,
                    Menu::IdeMenuTest,
                    Menu::IdeBuildConfig,
                ] {
                    wb.toggle_menu(menu, cx);
                    assert_eq!(wb.open_menu, Some(menu));
                    wb.close_menu(cx);
                    assert!(wb.open_menu.is_none());
                }

                // 3. Verify all 5 Visual Studio bottom dock tabs switch cleanly and exclusively.
                wb.open_ide_problems(cx);
                assert!(wb.ide_surface.problems.visible && !wb.ide_surface.output_visible);
                wb.show_ide_output(cx);
                assert!(wb.ide_surface.output_visible && !wb.ide_surface.problems.visible);
                wb.show_ide_terminal(cx);
                assert!(
                    wb.bottom_terminal_open
                        && !wb.ide_surface.output_visible
                        && !wb.ide_surface.problems.visible
                        && !wb.debugger_visible()
                        && !wb.test_explorer_visible()
                );
                wb.show_ide_debugger(cx);
                assert!(wb.debugger_visible() && !wb.ide_surface.output_visible);
                wb.open_test_explorer(window, cx);
                assert!(wb.test_explorer_visible() && !wb.debugger_visible());

                // 4. Verify tab right-click close-to-right and close-all actions.
                wb.close_ide_tabs_to_right(&f2, window, cx);
                assert_eq!(wb.code_tab_order, vec![f1.clone(), f2.clone()]);
                wb.close_all_ide_tabs(window, cx);
                assert!(wb.code_tab_order.is_empty());
            })
        });
    }

    #[::core::prelude::v1::test]
    fn kde_split_editor_vertical_horizontal_same_file_mirror_and_tab_routing_work() {
        use crate::studio_hub::workspace_preview;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let ws = root.join("kde-split");
        let f1 = PathBuf::from("src/a.rs");
        let f2 = PathBuf::from("src/b.py");
        let f3 = PathBuf::from("src/c.tsx");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(ws.join(&f1), "fn alpha() -> i32 { 1 }\n").unwrap();
        std::fs::write(ws.join(&f2), "def beta():\n    return 2\n").unwrap();
        std::fs::write(ws.join(&f3), "export const Gamma = () => <div />;\n").unwrap();

        let config = WorkbenchConfig {
            workspace_dir: ws.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.prefs.ide_workspace = Some(ws.clone());
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                for (path, content) in [
                    (&f1, "fn alpha() -> i32 { 1 }\n"),
                    (&f2, "def beta():\n    return 2\n"),
                    (&f3, "export const Gamma = () => <div />;\n"),
                ] {
                    let mut preview = workspace_preview(&ws, path.clone(), content.into(), false);
                    preview.editable = true;
                    wb.workspace_file_loaded(path, preview, DesktopMode::Ide, window, cx);
                }
                wb.open_workspace_code_tab(f1.clone(), cx);
            })
        });
        window.run_until_parked();

        // 1. Split Right (Vertical): primary keeps a.rs, secondary opens b.py.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.split_ide_editor(IdeSplitDirection::Vertical, None, window, cx);
                assert!(wb.ide_split_active());
                let split = wb.ide_surface.split.as_ref().unwrap();
                assert_eq!(split.direction, IdeSplitDirection::Vertical);
                assert_eq!(split.active_pane, IdeSplitFocus::Secondary);
                assert_eq!(split.secondary_file.as_ref(), Some(&f2));
                assert_eq!(wb.right_surface, RightPaneSurface::CodeFile(f1.clone()));
                assert_eq!(wb.active_source_path().as_ref(), Some(&f2));

                // Opening c.tsx while Secondary pane is active routes into Secondary without clobbering Primary!
                wb.open_workspace_code_tab(f3.clone(), cx);
                let split = wb.ide_surface.split.as_ref().unwrap();
                assert_eq!(split.secondary_file.as_ref(), Some(&f3));
                assert_eq!(split.secondary_tabs, vec![f2.clone(), f3.clone()]);
                assert_eq!(wb.right_surface, RightPaneSurface::CodeFile(f1.clone()));

                // 2. Toggle Vertical <-> Horizontal split direction & Swap Panes.
                wb.toggle_ide_split_direction(cx);
                assert_eq!(
                    wb.ide_surface.split.as_ref().unwrap().direction,
                    IdeSplitDirection::Horizontal
                );
                wb.swap_ide_split_panes(cx);
                assert_eq!(wb.right_surface, RightPaneSurface::CodeFile(f3.clone()));
                assert_eq!(
                    wb.ide_surface.split.as_ref().unwrap().secondary_file.as_ref(),
                    Some(&f1)
                );

                // 3. Same-file split mirror sync (both panes view f1 -> mirror editor stays live-synced!).
                wb.focus_ide_split_slot(0, cx);
                wb.open_workspace_code_tab(f1.clone(), cx);
                wb.split_ide_editor(IdeSplitDirection::Vertical, Some(f1.clone()), window, cx);
            })
        });
        window.run_until_parked();

        // Edit the mirror editor and verify Primary receives the live synced text!
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                let mirror = wb.ensure_ide_split_mirror(&f1, window, cx).expect("mirror editor");
                mirror.update(cx, |ed, cx| {
                    ed.replace_all("fn alpha() -> i32 { 99 }\n", window, cx);
                });
            })
        });
        window.run_until_parked();
        window.update(|_window, cx| {
            view.update(cx, |wb, cx| {
                assert_eq!(
                    wb.source_editor(&f1).unwrap().read(cx).value().as_ref(),
                    "fn alpha() -> i32 { 99 }\n",
                    "Edits inside same-file split mirror must sync live into the primary document"
                );
                assert!(wb.source_is_dirty(&f1));

                // 4. Close split cleanly merges secondary tabs back to primary with zero lost tabs.
                wb.close_ide_split(cx);
                assert!(!wb.ide_split_active());
                assert!(wb.code_tab_order.contains(&f1));
                assert!(wb.code_tab_order.contains(&f2));
                assert!(wb.code_tab_order.contains(&f3));
            })
        });
    }

    #[::core::prelude::v1::test]
    fn kde_full_smoke_test_end_to_end() {
        use crate::{
            ide_keymap::IdeKeymapPreset,
            ide_language::LanguageEvent,
            studio_hub::workspace_preview,
            workbench::build_tasks::{BuildOutput, BuildTaskDiagnostics, SourceLocation},
        };
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let ws1 = root.join("proj-one");
        let ws2 = root.join("proj-two");
        let f_rs = PathBuf::from("src/app.rs");
        let f_swift = PathBuf::from("src/view.swift");
        let f_tsx = PathBuf::from("src/App.tsx");
        let f_docker = PathBuf::from("Dockerfile");
        let f_nested = PathBuf::from("sub/模块.rs");
        std::fs::create_dir_all(ws1.join("src")).unwrap();
        std::fs::create_dir_all(ws1.join("sub")).unwrap();
        std::fs::create_dir_all(ws2.join("src")).unwrap();
        std::fs::write(ws1.join(&f_rs), "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n").unwrap();
        std::fs::write(ws1.join(&f_swift), "import Foundation\n// 中文注释 🚀\nlet title = \"KDE\"\n").unwrap();
        std::fs::write(ws1.join(&f_tsx), "export const App = () => <div>KDE</div>;\n").unwrap();
        std::fs::write(ws1.join(&f_docker), "FROM rust:1.85-alpine\nWORKDIR /app\n").unwrap();
        std::fs::write(ws1.join(&f_nested), "// 子目录文件\nfn sub_fn() {}\n").unwrap();
        std::fs::write(ws2.join("src/lib.rs"), "pub fn two() -> u8 { 2 }\n").unwrap();

        let config = WorkbenchConfig {
            workspace_dir: ws1.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        // 1. Switch Kwork <-> KDE, themes, keymaps, open multi-language files (Tree-Sitter + Syntect + UTF-8).
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.prefs.ide_workspace = Some(ws1.clone());
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert!(wb.ide_active());
                wb.select_ide_theme_plugin("github-light".into(), cx);
                wb.select_ide_theme_plugin("atom-one-dark".into(), cx);
                wb.select_ide_keymap_plugin(IdeKeymapPreset::VsCode, cx);
                wb.select_ide_keymap_plugin(IdeKeymapPreset::IntelliJIdea, cx);

                for (path, content) in [
                    (&f_rs, "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n"),
                    (&f_swift, "import Foundation\n// 中文注释 🚀\nlet title = \"KDE\"\n"),
                    (&f_tsx, "export const App = () => <div>KDE</div>;\n"),
                    (&f_docker, "FROM rust:1.85-alpine\nWORKDIR /app\n"),
                    (&f_nested, "// 子目录文件\nfn sub_fn() {}\n"),
                ] {
                    let mut preview = workspace_preview(&ws1, path.clone(), content.into(), false);
                    preview.editable = true;
                    wb.workspace_file_loaded(path, preview, DesktopMode::Ide, window, cx);
                }
                assert_eq!(wb.open_code_tabs.get(&f_swift).unwrap().language, "Swift");
                assert_eq!(wb.open_code_tabs.get(&f_docker).unwrap().language, "Dockerfile");
                assert_eq!(wb.open_code_tabs.get(&f_tsx).unwrap().language, "TSX");
                wb.open_workspace_code_tab(f_rs.clone(), cx);
            })
        });
        window.run_until_parked();

        // 2. Deleting a directory cleans up ALL nested open tabs, split tabs, source_documents & nav_history.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.split_ide_editor(IdeSplitDirection::Vertical, Some(f_nested.clone()), window, cx);
                assert!(wb.open_code_tabs.contains_key(&f_nested));
                assert!(wb.source_editor(&f_nested).is_some());

                wb.close_deleted_workspace_paths(Path::new("sub"), cx);
                assert!(
                    !wb.open_code_tabs.contains_key(&f_nested),
                    "Deleting folder `sub` must close nested open tabs"
                );
                assert!(
                    wb.source_editor(&f_nested).is_none(),
                    "Deleting folder `sub` must drop nested source_documents"
                );
                assert!(
                    !wb.ide_surface.nav_history.contains(&f_nested),
                    "Deleting folder `sub` must prune deleted files from nav_history"
                );
                assert!(
                    !wb.ide_split_active(),
                    "Closing last secondary tab via folder deletion must close empty split"
                );
            })
        });
        window.run_until_parked();

        // 3. Split editor focus routing: ⌘W closes ONLY Secondary, line edits & Go to Line & open_source_at target Mirror,
        //    and closing Primary of a same-file split promotes Secondary without losing dirty edits.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_workspace_code_tab(f_rs.clone(), cx);
                wb.split_ide_editor(IdeSplitDirection::Vertical, Some(f_swift.clone()), window, cx);
                assert_eq!(wb.active_source_path().as_ref(), Some(&f_swift));

                // CloseTab (⌘W) while Secondary is focused closes ONLY Secondary `f_swift`, leaving Primary `f_rs` open.
                wb.close_active_ide_tab(window, cx);
                assert!(!wb.ide_split_active());
                assert_eq!(wb.right_surface, RightPaneSurface::CodeFile(f_rs.clone()));

                // Same-file split: Primary = f_rs, Secondary = f_rs (Mirror focused).
                wb.split_ide_editor(IdeSplitDirection::Vertical, Some(f_rs.clone()), window, cx);
                let mirror = wb.ensure_ide_split_mirror(&f_rs, window, cx).expect("mirror");

                // Go to Line (⌘L) & open_source_at target the focused Mirror, not Primary!
                assert!(wb.jump_active_source_to_line("3", window, cx));
                assert_eq!(mirror.read(cx).cursor_position().line, 2);

                wb.open_source_at(
                    SourceLocation {
                        path: f_rs.clone(),
                        line: 1,
                        column: 4,
                        utf16_column: false,
                    },
                    window,
                    cx,
                );
                assert_eq!(mirror.read(cx).cursor_position().line, 1);

                // Toggle comment (⌘/) on Secondary Mirror edits Mirror AND live-syncs to Primary!
                assert!(wb.toggle_active_source_comment(window, cx));
            })
        });
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                let primary_text = wb.source_editor(&f_rs).unwrap().read(cx).value().to_string();
                assert!(
                    primary_text.contains("// let x = 1;") || primary_text.contains("//     let x = 1;"),
                    "Line comment edit in Secondary Mirror must sync to Primary, got:\n{primary_text}"
                );
                assert!(wb.source_is_dirty(&f_rs));

                // Closing Primary tab of dirty same-file split must keep file alive via Secondary promotion without discarding edits!
                wb.code_tab_order.retain(|p| p == &f_rs);
                wb.request_ide_close_tab(&f_rs, window, cx);
                assert!(!wb.ide_split_active(), "Secondary should promote cleanly into Primary");
                assert_eq!(wb.right_surface, RightPaneSurface::CodeFile(f_rs.clone()));
                assert!(wb.source_is_dirty(&f_rs), "Dirty edits must survive closing duplicate split tab");

                // Secondary-only tab must NOT leak when Close All Tabs runs!
                wb.split_ide_editor(IdeSplitDirection::Vertical, Some(f_tsx.clone()), window, cx);
                wb.code_tab_order.retain(|p| p != &f_tsx); // make f_tsx Secondary-only
                wb.close_all_ide_tabs(window, cx);
                // f_tsx was clean so it must be completely closed from open_code_tabs & source_documents!
                assert!(!wb.open_code_tabs.contains_key(&f_tsx));
                assert!(wb.source_editor(&f_tsx).is_none());
            })
        });
        window.run_until_parked();

        // 4. Deduplicated Problem Counts parity (closed status bar == open Error List) + 5-tab Dock + all 6 menus render cleanly.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                let diag_path = PathBuf::from("diag.k");
                let diag_src = "fn main() { let b = missing_thing(); }\n";
                std::fs::write(ws1.join(&diag_path), diag_src).unwrap();
                let mut preview = workspace_preview(&ws1, diag_path.clone(), diag_src.into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(&diag_path, preview, DesktopMode::Ide, window, cx);

                let message = "unknown function: missing_thing";
                let record = serde_json::json!({
                    "severity": "error", "message": message, "file": "diag.k", "line": 1, "col": 21,
                    "text": format!("diag.k:1: error: {message}\n{diag_src}"),
                })
                .to_string();
                let run_id = wb.register_terminal_run(ws1.clone(), "k check diag.k".into(), cx);
                wb.build_task_diagnostics
                    .insert(run_id, BuildTaskDiagnostics::new(BuildOutput::K));
                let _ = wb.build_task_output(run_id, "[\n".into());
                let _ = wb.build_task_output(run_id, record + ",\n");

                let items = vec![lsp_types::Diagnostic {
                    message: message.into(),
                    severity: Some(lsp_types::DiagnosticSeverity::ERROR),
                    range: lsp_types::Range::new(
                        lsp_types::Position::new(0, 20),
                        lsp_types::Position::new(0, 33),
                    ),
                    ..Default::default()
                }];
                wb.on_language(
                    LanguageEvent::Diagnostics {
                        workspace: ws1.clone(),
                        path: diag_path.clone(),
                        text: Arc::from(diag_src),
                        items,
                    },
                    cx,
                );
                let open_counts = KarWorkbench::problem_row_counts(&wb.ide_problems(cx));
                let closed_counts = wb.ide_problem_counts(cx);
                assert_eq!(
                    closed_counts,
                    (1, 0, 1),
                    "Overlapping LSP + Build diagnostics must deduplicate to 1 in status bar fast path"
                );
                assert_eq!(
                    closed_counts, open_counts,
                    "Status bar problem count must exactly match open Error List count"
                );

                // Status bar double-click toggles: Errors open/close, EOL LF<->CRLF, Language switch,
                // Word Wrap lazy sync, and Status popup menus open/close.
                wb.open_ide_problems_filtered(Some(true), cx);
                assert!(wb.bottom_terminal_open && wb.ide_surface.problems.visible);
                wb.open_ide_problems_filtered(Some(true), cx);
                assert!(!wb.bottom_terminal_open, "2nd click on Error status button must close drawer");

                wb.open_workspace_code_tab(diag_path.clone(), cx);
                assert_eq!(wb.active_source_line_ending(), Some("LF"));
                wb.toggle_active_source_eol(cx);
                assert_eq!(wb.active_source_line_ending(), Some("CRLF"));
                assert!(wb.source_is_dirty(&diag_path));
                wb.toggle_active_source_eol(cx);
                assert_eq!(wb.active_source_line_ending(), Some("LF"));

                wb.set_active_source_language("Markdown", cx);
                assert_eq!(wb.active_source_language(), Some("Markdown"));
                wb.set_active_source_language("K", cx);
                assert_eq!(wb.active_source_language(), Some("K"));

                let wrap_before = wb.prefs.ide_word_wrap;
                wb.toggle_ide_word_wrap(window, cx);
                assert_eq!(wb.prefs.ide_word_wrap, !wrap_before);
                wb.toggle_ide_word_wrap(window, cx);
                assert_eq!(wb.prefs.ide_word_wrap, wrap_before);

                // Cycle all 6 VS menus + Build Config + Status Bar popups + Secondary Tab context menu without panics.
                for menu in [
                    Menu::IdeMenuFile,
                    Menu::IdeMenuEdit,
                    Menu::IdeMenuView,
                    Menu::IdeMenuBuild,
                    Menu::IdeMenuDebug,
                    Menu::IdeMenuTest,
                    Menu::IdeBuildConfig,
                    Menu::IdeStatusLanguage,
                    Menu::IdeStatusKeymap,
                    Menu::IdeStatusTheme,
                ] {
                    wb.toggle_menu(menu, cx);
                    assert_eq!(wb.open_menu, Some(menu));
                    wb.toggle_menu(menu, cx);
                    assert_eq!(wb.open_menu, None, "2nd click on status/menu trigger must close it");
                }
                wb.ide_surface.tab_menu_target = Some(f_rs.clone());
                wb.ide_surface.tab_menu_secondary = true;
                wb.open_menu = Some(Menu::IdeTabActions(10_000));
                wb.close_menu(cx);

                // Activity bar drag-reorder & reset.
                wb.reorder_ide_activity_bar(IdeActivityItem::Changes, IdeActivityItem::Files, cx);
                assert_eq!(wb.prefs.ide_activity_order[0], IdeActivityItem::Changes);
                wb.reset_ide_activity_bar_order(cx);
                assert_eq!(wb.prefs.ide_activity_order, default_ide_activity_order());

                // Switch folder -> split, caches, nav_history & menu targets reset cleanly.
                wb.open_ide_folder(ws2.clone(), window, cx);
                assert_eq!(wb.prefs.ide_workspace.as_ref(), Some(&ws2));
                assert!(!wb.ide_split_active());
                assert!(wb.ide_surface.nav_history.is_empty());
                assert!(wb.ide_surface.tab_menu_target.is_none());

                // Round-trip KDE -> Kwork -> KDE cleanly.
                wb.set_desktop_mode(DesktopMode::Kwork, window, cx);
                assert!(!wb.ide_active());
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert!(wb.ide_active());
            })
        });
        window.run_until_parked();
    }
}
