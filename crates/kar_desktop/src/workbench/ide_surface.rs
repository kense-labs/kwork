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

use super::{KarWorkbench, MainStageView, Menu, RightPaneSurface, SourceLocation};
use crate::{
    ide_files::EntryKind,
    ide_keymap::{IdeAction, resolve_ide_keystroke_with_custom},
    ide_layout::{DockZone, IdeLayoutPreset, IdeToolWindowId},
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

#[derive(Clone)]
struct IdeTabDrag {
    path: PathBuf,
    label: SharedString,
    bg: Hsla,
    ink: Hsla,
    border: Hsla,
}

struct IdeTabDragPreview(IdeTabDrag);

impl Render for IdeTabDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .bg(self.0.bg)
            .border_1()
            .border_color(self.0.border)
            .text_size(px(FS_META))
            .text_color(self.0.ink)
            .shadow_md()
            .child(self.0.label.clone())
    }
}

#[derive(Clone)]
struct IdeToolWindowDrag {
    tool: IdeToolWindowId,
    label: SharedString,
    bg: Hsla,
    ink: Hsla,
    accent: Hsla,
}

struct IdeToolWindowDragPreview(IdeToolWindowDrag);

impl Render for IdeToolWindowDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(7.))
            .bg(self.0.bg)
            .border_1()
            .border_color(self.0.accent)
            .shadow_md()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(pro_icon(ProIcon::Grid, 12., self.0.accent))
            .child(
                div()
                    .text_size(px(FS_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.0.ink)
                    .child(self.0.label.clone()),
            )
    }
}

/// Detached floating OS window hosting any live KDE tool window (`Error List`, `Debug`,
/// `Profiler`, `Project & Packages`, `Output`, `Explorer`, etc.) synced with the main workbench.
struct DetachedToolWindow {
    workbench: WeakEntity<KarWorkbench>,
    tool: IdeToolWindowId,
    _sub: Option<Subscription>,
}

impl DetachedToolWindow {
    fn new(
        workbench: Entity<KarWorkbench>,
        tool: IdeToolWindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.observe(&workbench, |_, _, cx| cx.notify());
        Self {
            workbench: workbench.downgrade(),
            tool,
            _sub: Some(sub),
        }
    }
}

impl Render for DetachedToolWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = StudioPalette::get(cx);
        let Some(wb_entity) = self.workbench.upgrade() else {
            return div()
                .size_full()
                .bg(s.surface)
                .p(px(16.))
                .text_color(s.muted)
                .child("Main IDE window closed.")
                .into_any_element();
        };
        let tool = self.tool;
        let width = f32::from(window.viewport_size().width).max(320.);
        let loc = wb_entity.read(cx).ui_locale;
        let title = tool.label(loc);
        let content = wb_entity.update(cx, |wb, cx| {
            wb.render_ide_tool_window_body(tool, width, &s, window, cx)
        });
        let wb_dock_l = wb_entity.clone();
        let wb_dock_r = wb_entity.clone();
        let wb_dock_b = wb_entity.clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(s.stage)
            .font_family(ui_font(cx))
            .text_color(s.ink)
            .child(
                div()
                    .h(px(34.))
                    .px(px(10.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .bg(s.tray)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(FS_META))
                            .child(format!("Kwork KDE · {title}")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("detached-dock-left")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(s.soft)
                                    .cursor_pointer()
                                    .text_size(px(11.))
                                    .text_color(s.muted)
                                    .child(loc.pick("停靠左侧", "Dock Left"))
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        wb_dock_l.update(cx, |wb, cx| {
                                            wb.move_ide_tool_window(tool, DockZone::Left, cx);
                                        });
                                        window.remove_window();
                                    }),
                            )
                            .child(
                                div()
                                    .id("detached-dock-right")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(s.soft)
                                    .cursor_pointer()
                                    .text_size(px(11.))
                                    .text_color(s.muted)
                                    .child(loc.pick("停靠右侧", "Dock Right"))
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        wb_dock_r.update(cx, |wb, cx| {
                                            wb.move_ide_tool_window(tool, DockZone::Right, cx);
                                        });
                                        window.remove_window();
                                    }),
                            )
                            .child(
                                div()
                                    .id("detached-dock-bottom")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(s.soft)
                                    .cursor_pointer()
                                    .text_size(px(11.))
                                    .text_color(s.muted)
                                    .child(loc.pick("停靠底部", "Dock Bottom"))
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        wb_dock_b.update(cx, |wb, cx| {
                                            wb.move_ide_tool_window(tool, DockZone::Bottom, cx);
                                        });
                                        window.remove_window();
                                    }),
                            ),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(content))
            .into_any_element()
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
    pub(super) workspace: PathBuf,
    pub(super) path: PathBuf,
    pub(super) editor: Entity<gpui_kit::component::input::EditorState>,
    last_synced_gen: u64,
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
    pub(super) bottom_extra_panel: Option<IdeToolWindowId>,
    pub(super) nav_history: Vec<PathBuf>,
    pub(super) nav_positions: Vec<Option<(usize, usize)>>,
    pub(super) nav_index: usize,
    pub(super) tab_menu_target: Option<PathBuf>,
    pub(super) tab_menu_secondary: bool,
    pub(super) goto_line_open: bool,
    pub(super) goto_line_input: Option<Entity<Editor>>,
    pub(super) explorer_drag: Option<(f32, f32)>,
    pub(super) right_dock_drag: Option<(f32, f32)>,
    pub(super) dock_drag: Option<(f32, f32)>,
    pub(super) dragging_tool: Option<IdeToolWindowId>,
    pub(super) dragging_tab: Option<PathBuf>,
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
        self.ide_surface.dragging_tool = None;
        self.ide_surface.dragging_tab = None;
        self.ide_surface.explorer_drag = None;
        self.ide_surface.right_dock_drag = None;
        self.ide_surface.dock_drag = None;
        self.ide_surface.split_drag = None;
        self.change_sig_open = false;
        self.macro_expansion_modal = None;
        self.workspace_symbol_modal_open = false;
        self.workspace_symbol_task = None;
        self.visual_designer.clear();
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
            self.close_all_overlays(cx);
            self.ide_surface.explorer_drag = None;
            self.ide_surface.right_dock_drag = None;
            self.ide_surface.dock_drag = None;
            self.ide_surface.split_drag = None;
            self.ide_surface.tab_menu_target = None;
            self.ide_surface.tab_menu_secondary = false;
            self.ide_surface.dragging_tool = None;
            self.ide_surface.dragging_tab = None;
            self.change_sig_open = false;
            self.change_sig_decl_path = None;
            self.change_sig_original = None;
            self.macro_expansion_modal = None;
            self.workspace_symbol_modal_open = false;
            self.workspace_symbol_lsp_results.clear();
            self.workspace_symbol_cached.clear();
            self.workspace_symbol_task = None;
            self.resolved_conflict_files.clear();
            self.pending_stage_after_save.clear();
            self.pending_quick_fix_path = None;
            self.visual_designer.clear();
            self.commit_graph.clear();
            self.commit_graph_workspace = None;
            self.commit_graph_loading = false;
            self.commit_graph_task = None;
            self.coverage_report = None;
            self.database.workspace = None;
            self.database.discovered_dbs.clear();
            self.database.selected_db = None;
            self.database.tables.clear();
            self.database.last_result = None;
            self.database.schema_error = None;
            self.ide_surface.nav_history.clear();
            self.ide_surface.nav_positions.clear();
            self.ide_surface.nav_index = 0;
            self.sync_workspace_panels(window, cx);
            self.activate_ide_editor();
            self.restore_ide_session(window, cx);
            self.refresh_ide_search(cx);
            self.refresh_workspace_index(cx);
            self.refresh_project_properties(cx);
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
        self.close_all_overlays(cx);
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
                    wb.close_ide_goto_line(window, cx);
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
        self.ide_surface.bottom_extra_panel = None;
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
        self.ide_surface.bottom_extra_panel = None;
        self.hide_test_explorer();
        self.show_terminal_instead_of_debugger();
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(super) fn record_ide_nav(&mut self, path: &Path) {
        self.record_ide_nav_with_pos(path, None);
    }

    pub(super) fn record_ide_nav_with_pos(&mut self, path: &Path, pos: Option<(usize, usize)>) {
        let hist = &mut self.ide_surface.nav_history;
        let positions = &mut self.ide_surface.nav_positions;
        while positions.len() < hist.len() {
            positions.push(None);
        }
        if let Some(current) = hist.get(self.ide_surface.nav_index)
            && current.as_path() == path
        {
            if let Some(existing) = positions.get_mut(self.ide_surface.nav_index) {
                if pos.is_none() || *existing == pos {
                    return;
                }
                if existing.is_none() {
                    *existing = pos;
                    return;
                }
            }
        }
        if !hist.is_empty() && self.ide_surface.nav_index + 1 < hist.len() {
            hist.truncate(self.ide_surface.nav_index + 1);
            positions.truncate(self.ide_surface.nav_index + 1);
        }
        hist.push(path.to_path_buf());
        positions.push(pos);
        if hist.len() > 64 {
            hist.remove(0);
            if !positions.is_empty() {
                positions.remove(0);
            }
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
        let idx = self.ide_surface.nav_index;
        if let Some(path) = self.ide_surface.nav_history.get(idx).cloned() {
            let saved_pos = self.ide_surface.nav_positions.get(idx).copied().flatten();
            self.ide_surface.show_changes = false;
            if let Some((line, col)) = saved_pos {
                self.open_source_at(
                    SourceLocation {
                        path,
                        line,
                        column: col,
                        utf16_column: false,
                    },
                    window,
                    cx,
                );
            } else {
                self.open_workspace_code_tab(path.clone(), cx);
                self.focus_source_editor(&path, window, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn ide_nav_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_ide_nav_forward() {
            return;
        }
        self.ide_surface.nav_index += 1;
        let idx = self.ide_surface.nav_index;
        if let Some(path) = self.ide_surface.nav_history.get(idx).cloned() {
            let saved_pos = self.ide_surface.nav_positions.get(idx).copied().flatten();
            self.ide_surface.show_changes = false;
            if let Some((line, col)) = saved_pos {
                self.open_source_at(
                    SourceLocation {
                        path,
                        line,
                        column: col,
                        utf16_column: false,
                    },
                    window,
                    cx,
                );
            } else {
                self.open_workspace_code_tab(path.clone(), cx);
                self.focus_source_editor(&path, window, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn reorder_code_tab(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        if from == to {
            return;
        }
        let Some(from_idx) = self.code_tab_order.iter().position(|p| p == from) else {
            return;
        };
        let Some(to_idx) = self.code_tab_order.iter().position(|p| p == to) else {
            return;
        };
        let item = self.code_tab_order.remove(from_idx);
        let insert_idx = if from_idx < to_idx {
            to_idx.saturating_sub(1)
        } else {
            to_idx
        };
        self.code_tab_order.insert(insert_idx, item);
        self.checkpoint_ide_session(cx);
        cx.notify();
    }

    pub(crate) fn apply_ide_layout_preset(
        &mut self,
        preset: IdeLayoutPreset,
        cx: &mut Context<Self>,
    ) {
        let layout = crate::ide_layout::IdeDockLayout::from_preset(preset);
        self.ide_surface.sidebar_hidden = !layout.left_open;
        if !layout.left_open {
            self.ide_surface.search.hide();
            self.ide_surface.navigation.hide();
            self.ide_surface.plugins_open = false;
        } else {
            self.ide_surface.search.hide();
            self.ide_surface.navigation.hide();
            self.ide_surface.plugins_open = layout.left_active == Some(IdeToolWindowId::Plugins);
            if layout.left_active == Some(IdeToolWindowId::Navigation) {
                self.ide_surface.navigation.mode = Some(NavigationMode::Outline);
            }
        }
        self.set_bottom_terminal_open(layout.bottom_open, cx);
        self.prefs.ide_dock_layout = layout;
        self.save_prefs();
        let loc = self.ui_locale;
        self.notify_toast(
            format!(
                "{} · {}",
                loc.pick("已切换布局预设", "Layout preset applied"),
                preset.label(loc)
            ),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn toggle_ide_right_dock(&mut self, cx: &mut Context<Self>) {
        self.prefs.ide_dock_layout.right_open = !self.prefs.ide_dock_layout.right_open;
        if self.prefs.ide_dock_layout.right_open
            && self.prefs.ide_dock_layout.right_active.is_none()
        {
            self.prefs.ide_dock_layout.right_active = self
                .prefs
                .ide_dock_layout
                .right_panels
                .first()
                .copied();
        }
        self.save_prefs();
        cx.notify();
    }

    pub(crate) fn move_ide_tool_window(
        &mut self,
        id: IdeToolWindowId,
        target: DockZone,
        cx: &mut Context<Self>,
    ) {
        self.prefs.ide_dock_layout.move_panel(id, target);
        match target {
            DockZone::Left => {
                self.ide_surface.sidebar_hidden = false;
                self.ide_surface.search.hide();
                self.ide_surface.navigation.hide();
                self.ide_surface.plugins_open = id == IdeToolWindowId::Plugins;
                if id == IdeToolWindowId::Navigation {
                    self.ide_surface.navigation.mode = Some(NavigationMode::Outline);
                } else if id == IdeToolWindowId::ProjectProperties {
                    self.refresh_project_properties(cx);
                } else if id == IdeToolWindowId::Database {
                    self.refresh_database_explorer_async(cx);
                }
            }
            DockZone::Right => {
                self.prefs.ide_dock_layout.right_open = true;
                self.prefs.ide_dock_layout.right_active = Some(id);
                if id == IdeToolWindowId::ProjectProperties {
                    self.refresh_project_properties(cx);
                } else if id == IdeToolWindowId::Database {
                    self.refresh_database_explorer_async(cx);
                }
            }
            DockZone::Bottom => {
                self.set_bottom_terminal_open(true, cx);
                self.activate_bottom_tool_window(id, cx);
            }
        }
        self.save_prefs();
        let loc = self.ui_locale;
        self.notify_toast(
            format!("{} → {}", id.label(loc), target.label(loc)),
            cx,
        );
        cx.notify();
    }

    fn activate_bottom_tool_window(&mut self, id: IdeToolWindowId, cx: &mut Context<Self>) {
        self.ide_surface.bottom_extra_panel = None;
        match id {
            IdeToolWindowId::Problems => self.open_ide_problems(cx),
            IdeToolWindowId::Output => self.show_ide_output(cx),
            IdeToolWindowId::Terminal => self.show_ide_terminal(cx),
            IdeToolWindowId::Debug => self.show_ide_debugger(cx),
            IdeToolWindowId::Tests => {
                self.ide_surface.problems.visible = false;
                self.ide_surface.output_visible = false;
                self.show_terminal_instead_of_debugger();
                self.ide_surface.bottom_extra_panel = Some(IdeToolWindowId::Tests);
                self.set_bottom_terminal_open(true, cx);
            }
            other => {
                self.ide_surface.problems.visible = false;
                self.ide_surface.output_visible = false;
                self.hide_test_explorer();
                self.show_terminal_instead_of_debugger();
                self.ide_surface.bottom_extra_panel = Some(other);
                if other == IdeToolWindowId::ProjectProperties {
                    self.refresh_project_properties(cx);
                } else if other == IdeToolWindowId::Database {
                    self.refresh_database_explorer_async(cx);
                }
                self.set_bottom_terminal_open(true, cx);
            }
        }
        self.prefs.ide_dock_layout.bottom_active = Some(id);
    }

    pub(crate) fn focus_ide_tool_window(
        &mut self,
        id: IdeToolWindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zone = self.prefs.ide_dock_layout.focus_panel(id);
        match zone {
            DockZone::Left => {
                self.ide_surface.sidebar_hidden = false;
                match id {
                    IdeToolWindowId::Explorer => self.open_ide_file_view(cx),
                    IdeToolWindowId::Search => self.open_ide_search(window, cx),
                    IdeToolWindowId::Navigation => {
                        self.open_code_navigation(NavigationMode::Outline, cx)
                    }
                    IdeToolWindowId::Plugins => {
                        self.ide_surface.plugins_open = true;
                        self.ide_surface.search.hide();
                        self.ide_surface.navigation.hide();
                    }
                    IdeToolWindowId::Database => {
                        self.ide_surface.search.hide();
                        self.ide_surface.navigation.hide();
                        self.ide_surface.plugins_open = false;
                        self.refresh_database_explorer_async(cx);
                    }
                    IdeToolWindowId::ProjectProperties => {
                        self.ide_surface.search.hide();
                        self.ide_surface.navigation.hide();
                        self.ide_surface.plugins_open = false;
                        self.refresh_project_properties(cx);
                    }
                    _ => {
                        self.ide_surface.search.hide();
                        self.ide_surface.navigation.hide();
                        self.ide_surface.plugins_open = false;
                    }
                }
            }
            DockZone::Right => {
                self.prefs.ide_dock_layout.right_open = true;
                self.prefs.ide_dock_layout.right_active = Some(id);
                if id == IdeToolWindowId::ProjectProperties {
                    self.refresh_project_properties(cx);
                } else if id == IdeToolWindowId::Database {
                    self.refresh_database_explorer_async(cx);
                }
            }
            DockZone::Bottom => {
                if id == IdeToolWindowId::Tests {
                    self.open_test_explorer(window, cx);
                } else {
                    self.activate_bottom_tool_window(id, cx);
                }
            }
        }
        self.save_prefs();
        cx.notify();
    }

    pub(crate) fn open_detached_tool_window(
        &mut self,
        id: IdeToolWindowId,
        cx: &mut Context<Self>,
    ) {
        if id == IdeToolWindowId::ProjectProperties {
            self.refresh_project_properties(cx);
        } else if id == IdeToolWindowId::Database {
            self.refresh_database_explorer_async(cx);
        }
        let wb_entity = cx.entity();
        let title = format!("Kwork KDE · {}", id.label(self.ui_locale));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(580.), px(640.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: false,
                ..Default::default()
            }),
            ..Default::default()
        };
        if let Err(err) = gpui_kit::open_window(options, cx, move |_, cx| {
            cx.new(|cx| DetachedToolWindow::new(wb_entity, id, cx))
        }) {
            self.notify_warning(format!("Could not open floating window: {err:#}"), cx);
        }
    }

    pub(crate) fn open_new_ide_window(&mut self, cx: &mut Context<Self>) {
        let mut cfg = self.config.clone();
        cfg.workspace_dir = self.panel_workspace.clone();
        cfg.resume_last_chat = false;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(820.)),
                cx,
            ))),
            ..Default::default()
        };
        if let Err(err) = gpui_kit::open_window(options, cx, move |w, cx| {
            cx.new(|cx| {
                let mut wb = KarWorkbench::new(cfg, w, cx);
                wb.set_desktop_mode(DesktopMode::Ide, w, cx);
                wb
            })
        }) {
            self.notify_warning(format!("Could not open secondary IDE window: {err:#}"), cx);
        }
    }

    /// Unified renderer for ANY KDE tool window inside Left Dock, Right Dock, Bottom Dock, or a Floating Window.
    pub(crate) fn render_ide_tool_window_body(
        &mut self,
        id: IdeToolWindowId,
        width: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workspace = self.effective_workspace_dir();
        let valid = match &self.ide_surface.workspace_valid_cache {
            Some((cached_ws, ok)) if cached_ws == &workspace => *ok,
            _ => {
                let ok = workspace.is_dir();
                self.ide_surface.workspace_valid_cache = Some((workspace.clone(), ok));
                ok
            }
        };
        let project = workspace
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| workspace.display().to_string());
        match id {
            IdeToolWindowId::Explorer => {
                self.render_ide_explorer(&workspace, &project, valid, width, s, cx)
            }
            IdeToolWindowId::Search => {
                self.ensure_ide_search_ready(window, cx);
                self.render_ide_search(&workspace, width, s, cx)
            }
            IdeToolWindowId::Navigation => self.render_code_navigation(width, s, cx),
            IdeToolWindowId::Changes => self.render_git_workbench_body(width, s, window, cx),
            IdeToolWindowId::Problems => {
                let rows = self.ide_problems(cx);
                self.render_ide_problems(&rows, s, cx)
            }
            IdeToolWindowId::Output => {
                let prev_out = self.ide_surface.output_visible;
                let prev_prob = self.ide_surface.problems.visible;
                let prev_dbg = self.debugger.visible_in;
                self.ide_surface.output_visible = true;
                self.ide_surface.problems.visible = false;
                self.debugger.visible_in = None;
                let el = self.render_bottom_terminal_drawer(s, window, cx);
                self.ide_surface.output_visible = prev_out;
                self.ide_surface.problems.visible = prev_prob;
                self.debugger.visible_in = prev_dbg;
                el
            }
            IdeToolWindowId::Terminal => {
                let prev_out = self.ide_surface.output_visible;
                let prev_prob = self.ide_surface.problems.visible;
                let prev_dbg = self.debugger.visible_in;
                self.ide_surface.output_visible = false;
                self.ide_surface.problems.visible = false;
                self.debugger.visible_in = None;
                let el = self.render_bottom_terminal_drawer(s, window, cx);
                self.ide_surface.output_visible = prev_out;
                self.ide_surface.problems.visible = prev_prob;
                self.debugger.visible_in = prev_dbg;
                el
            }
            IdeToolWindowId::Debug => self.render_debugger(s, cx),
            IdeToolWindowId::Tests => {
                self.ensure_test_explorer_view(window, cx);
                self.render_test_explorer(s, cx)
            }
            IdeToolWindowId::Profiler => self.render_profiler_panel(s, cx),
            IdeToolWindowId::ProjectProperties => {
                if self.project_props.workspace.as_deref() != Some(workspace.as_path()) {
                    self.refresh_project_properties(cx);
                }
                self.render_project_properties_panel(s, cx)
            }
            IdeToolWindowId::Database => {
                if self.database.workspace.as_deref() != Some(workspace.as_path()) {
                    self.refresh_database_explorer_async(cx);
                }
                self.render_database_panel(s, window, cx)
            }
            IdeToolWindowId::VisualDesigner => self.render_visual_designer_panel(s, window, cx),
            IdeToolWindowId::Plugins => self.render_ide_plugins_panel(width, s, cx),
        }
    }

    /// Visual Studio-style Change Signature refactoring modal (`⌘F6`):
    /// Parses the function signature under the cursor, lets the user rename & reorder/add/remove
    /// parameters, and rewrites both the declaration and cross-file call sites across the workspace.
    pub(crate) fn open_change_signature_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let Some(rel_path) = self.active_source_path() else {
            self.notify_warning(loc.pick("请先打开源文件", "Open a source file first"), cx);
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text, offset) = editor.read_with(cx, |ed, _| (ed.value().to_string(), ed.cursor()));
        let Some(sig) = crate::ide_refactor::parse_function_signature(&text, offset) else {
            self.notify_warning(
                loc.pick(
                    "请将光标置于函数声明行上再执行「更改签名」",
                    "Place cursor on a function declaration line to run Change Signature",
                ),
                cx,
            );
            return;
        };
        self.close_all_overlays(cx);

        if self.change_sig_name_input.is_none() {
            let name_ed = cx.new(|cx| {
                let mut e = Editor::new("Function Name", InputMode::Single, window, cx);
                e.set_placeholder(loc.pick("函数名称", "Function name"));
                e.font_size = FS_UI;
                e
            });
            cx.subscribe_in(&name_ed, window, |wb, _, ev: &EditEvent, window, cx| match ev {
                EditEvent::Submitted => wb.apply_change_signature_modal(window, cx),
                EditEvent::Escape => wb.close_change_signature_modal(window, cx),
                _ => {}
            })
            .detach();
            self.change_sig_name_input = Some(name_ed);
        }
        if self.change_sig_params_input.is_none() {
            let params_ed = cx.new(|cx| {
                let mut e = Editor::new("Parameters", InputMode::Single, window, cx);
                e.set_placeholder(loc.pick(
                    "逗号分隔参数列表（可重排、增删，如 b: i32, a: i32）",
                    "Comma-separated parameters (reorder/add/remove, e.g. b: i32, a: i32)",
                ));
                e.font_size = FS_UI;
                e
            });
            cx.subscribe_in(&params_ed, window, |wb, _, ev: &EditEvent, window, cx| match ev {
                EditEvent::Submitted => wb.apply_change_signature_modal(window, cx),
                EditEvent::Escape => wb.close_change_signature_modal(window, cx),
                _ => {}
            })
            .detach();
            self.change_sig_params_input = Some(params_ed);
        }

        let joined_params = sig.params.join(", ");
        if let Some(ref name_ed) = self.change_sig_name_input {
            let sig_name = sig.name.clone();
            name_ed.update(cx, |e, cx| {
                e.set_value(&sig_name, window, cx);
                e.focus(window, cx);
                e.select_all(window, cx);
            });
        }
        if let Some(ref params_ed) = self.change_sig_params_input {
            params_ed.update(cx, |e, cx| {
                e.set_value(&joined_params, window, cx);
            });
        }
        self.change_sig_decl_path = Some(rel_path);
        self.change_sig_original = Some(sig);
        self.change_sig_open = true;
        cx.notify();
    }

    pub(crate) fn close_change_signature_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_sig_open = false;
        if let Some(path) = self.active_source_path() {
            self.focus_source_editor(&path, window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn apply_change_signature_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let (Some(decl_path), Some(orig_sig)) = (
            self.change_sig_decl_path.clone(),
            self.change_sig_original.clone(),
        ) else {
            self.change_sig_open = false;
            return;
        };
        let new_name = self
            .change_sig_name_input
            .as_ref()
            .map(|e| e.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| orig_sig.name.clone());
        let raw_params = self
            .change_sig_params_input
            .as_ref()
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let new_params: Vec<String> = if raw_params.trim().is_empty() {
            Vec::new()
        } else {
            raw_params
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect()
        };

        // Map each new parameter back to its original slot index by identifier name.
        let param_ident = |p: &str| -> String {
            p.split(':')
                .next()
                .unwrap_or(p)
                .trim()
                .trim_start_matches("mut ")
                .trim_start_matches('&')
                .split_whitespace()
                .last()
                .unwrap_or("")
                .to_string()
        };
        let orig_idents: Vec<String> = orig_sig.params.iter().map(|p| param_ident(p)).collect();
        let param_mapping: Vec<Option<usize>> = new_params
            .iter()
            .map(|np| {
                let id = param_ident(np);
                orig_idents.iter().position(|oi| !id.is_empty() && oi == &id)
            })
            .collect();

        // Collect all workspace files (preferring live open editor buffers).
        let ws = self.effective_workspace_dir();
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (key, doc) in &self.source_documents {
            if key.0 == ws {
                files.push((key.1.clone(), doc.editor.read(cx).value().to_string()));
                seen.insert(key.1.clone());
            }
        }
        for rel in &self.workspace_index.files {
            if seen.contains(rel) {
                continue;
            }
            let abs = ws.join(rel);
            if std::fs::metadata(&abs).is_ok_and(|m| m.len() > 512 * 1024) {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(&abs)
                && (rel == &decl_path || content.contains(&orig_sig.name))
            {
                files.push((rel.clone(), content));
                seen.insert(rel.clone());
            }
        }
        if !seen.contains(&decl_path)
            && let Ok(content) = std::fs::read_to_string(ws.join(&decl_path))
        {
            files.push((decl_path.clone(), content));
        }

        let diffs = crate::ide_refactor::apply_change_signature(
            &decl_path,
            &orig_sig,
            &new_name,
            &new_params,
            &param_mapping,
            &files,
        );
        self.close_change_signature_modal(window, cx);

        if diffs.is_empty() {
            self.notify_toast(
                loc.pick("函数签名未发生变化", "Function signature unchanged"),
                cx,
            );
            cx.notify();
            return;
        }
        let changed_files = diffs.len();
        for (rel, _, after) in diffs {
            if let Some(ed) = self.source_editor(&rel) {
                ed.update(cx, |e, cx| e.replace_all(&after, window, cx));
            } else {
                let _ = std::fs::write(ws.join(&rel), &after);
            }
        }
        self.refresh_workspace_index(cx);
        self.notify_toast(
            format!(
                "{}: `{new_name}({})` ({changed_files} {})",
                loc.pick("已更改函数签名", "Changed signature"),
                new_params.join(", "),
                loc.pick("个文件已同步", "files updated")
            ),
            cx,
        );
        cx.notify();
    }

    fn render_change_signature_modal(
        &self,
        ide_theme: &crate::ide_theme::IdeThemePlugin,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.change_sig_open {
            return div().into_any_element();
        }
        let (Some(name_ed), Some(params_ed)) = (
            self.change_sig_name_input.clone(),
            self.change_sig_params_input.clone(),
        ) else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let preview_name = name_ed.read(cx).value().trim().to_string();
        let preview_params = params_ed.read(cx).value().trim().to_string();
        let preview_sig = format!("fn {preview_name}({preview_params})");

        let card = div()
            .id("ide-change-sig-card")
            .w(px(460.))
            .max_w(relative(0.9))
            .overflow_hidden()
            .rounded(px(R_MODAL))
            .border_1()
            .border_color(s.line_strong)
            .bg(s.card)
            .shadow(ide_theme.floating_shadow())
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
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
                            .text_size(px(FS_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick("更改函数签名 (Change Signature)", "Change Signature")),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(FS_TAG))
                            .text_color(s.muted)
                            .child("⌘F6"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(FS_TAG))
                            .text_color(s.muted)
                            .child(loc.pick("函数名", "Function Name")),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(R_CTRL))
                            .border_1()
                            .border_color(s.line_soft)
                            .bg(s.surface)
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w_0().h_full().child(name_ed)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(FS_TAG))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "参数列表（支持重排、新增或删除，自动重写跨文件调用点）",
                                "Parameters (reorder, add, or remove — cross-file call sites auto-rewrite)",
                            )),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(R_CTRL))
                            .border_1()
                            .border_color(s.line_soft)
                            .bg(s.surface)
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w_0().h_full().child(params_ed)),
                    ),
            )
            .child(
                div()
                    .max_h(px(64.))
                    .overflow_hidden()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(R_SM))
                    .bg(s.soft)
                    .font_family(mono_font(cx))
                    .text_size(px(FS_META))
                    .text_color(s.primary)
                    .truncate()
                    .child(preview_sig),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        soft_button_sm("ide-change-sig-cancel", loc.pick("取消", "Cancel"), s)
                            .on_press(cx, |wb, window, cx| {
                                wb.close_change_signature_modal(window, cx)
                            }),
                    )
                    .child(
                        primary_button_sm(
                            "ide-change-sig-apply",
                            loc.pick("应用并同步调用点", "Refactor Signature"),
                            s,
                        )
                        .on_press(cx, |wb, window, cx| {
                            wb.apply_change_signature_modal(window, cx)
                        }),
                    ),
            )
            .into_any_element();

        self.render_modal(
            "ide-change-sig-backdrop",
            true,
            88.,
            card,
            Self::close_change_signature_modal,
            cx,
        )
    }

    pub(crate) fn close_macro_expansion_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.macro_expansion_modal = None;
        if let Some(path) = self.active_source_path() {
            self.focus_source_editor(&path, window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn render_macro_expansion_modal(
        &self,
        ide_theme: &crate::ide_theme::IdeThemePlugin,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((title, expanded)) = self.macro_expansion_modal.clone() else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let copy_text = expanded.clone();
        let card = div()
            .id("ide-macro-expand-card")
            .w(px(580.))
            .max_w(relative(0.9))
            .max_h(px(460.))
            .overflow_hidden()
            .rounded(px(R_MODAL))
            .border_1()
            .border_color(s.line_strong)
            .bg(s.card)
            .shadow(ide_theme.floating_shadow())
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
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
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(pro_icon(ProIcon::Code, 14., s.primary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(format!(
                                        "{} · {}",
                                        loc.pick("宏递归展开检查器", "Macro Expansion Inspector"),
                                        title
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(FS_TAG))
                            .text_color(s.muted)
                            .child("⌥⌘E · Esc"),
                    ),
            )
            .child(
                div()
                    .id("ide-macro-expand-scroll")
                    .flex_1()
                    .min_h(px(120.))
                    .max_h(px(330.))
                    .overflow_y_scroll()
                    .p(px(10.))
                    .rounded(px(R_SM))
                    .bg(s.surface)
                    .border_1()
                    .border_color(s.line_soft)
                    .font_family(mono_font(cx))
                    .text_size(px(11.5))
                    .text_color(s.ink)
                    .child(expanded),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        soft_button_sm("ide-macro-copy", loc.pick("复制展开代码", "Copy Expansion"), s)
                            .on_press(cx, move |wb, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                wb.notify_toast(
                                    wb.ui_locale
                                        .pick("已复制宏展开代码", "Copied macro expansion"),
                                    cx,
                                );
                            }),
                    )
                    .child(
                        primary_button_sm("ide-macro-close", loc.pick("关闭", "Close"), s)
                            .on_press(cx, |wb, window, cx| {
                                wb.close_macro_expansion_modal(window, cx);
                            }),
                    ),
            )
            .into_any_element();

        self.render_modal(
            "ide-macro-expand-backdrop",
            true,
            78.,
            card,
            Self::close_macro_expansion_modal,
            cx,
        )
    }

    /// Open the Go to Workspace Symbol modal (`Cmd+T`) backed by `WorkspaceIndex` + live LSP `workspace/symbol`.
    pub(crate) fn open_workspace_symbols_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ide_active() {
            return;
        }
        self.close_all_overlays(cx);
        let loc = self.ui_locale;
        if self.workspace_symbol_editor.is_none() {
            let input = cx.new(|cx| {
                let mut ed = Editor::new(
                    loc.pick("跳转到工作区符号", "Go to Symbol in Workspace"),
                    InputMode::Combobox,
                    window,
                    cx,
                );
                ed.set_placeholder(loc.pick(
                    "输入结构体、类、函数或方法名模糊搜索…",
                    "Type a struct, class, function, or method name…",
                ));
                ed.font_size = FS_UI;
                ed
            });
            cx.subscribe_in(&input, window, |this, ed, ev: &EditEvent, window, cx| match *ev {
                EditEvent::Changed => {
                    this.workspace_symbol_query = ed.read(cx).value().to_string();
                    this.workspace_symbol_selected = 0;
                    this.workspace_symbol_reveal = true;
                    this.refresh_workspace_symbol_cache();
                    this.query_lsp_workspace_symbols(cx);
                    cx.notify();
                }
                EditEvent::Navigate(down) => {
                    this.refresh_workspace_symbol_cache();
                    let count = this.workspace_symbol_cached.len();
                    if count > 0 {
                        if down {
                            this.workspace_symbol_selected =
                                (this.workspace_symbol_selected + 1) % count;
                        } else {
                            this.workspace_symbol_selected =
                                (this.workspace_symbol_selected + count - 1) % count;
                        }
                        this.workspace_symbol_reveal = true;
                        cx.notify();
                    }
                }
                EditEvent::Submitted => {
                    this.refresh_workspace_symbol_cache();
                    let len = this.workspace_symbol_cached.len();
                    if len > 0 {
                        let idx = this.workspace_symbol_selected.min(len - 1);
                        if let Some((sym, from_lsp)) = this.workspace_symbol_cached.get(idx).cloned() {
                            this.close_workspace_symbols_modal(window, cx);
                            this.open_source_at(
                                SourceLocation {
                                    path: sym.rel_path,
                                    line: sym.line,
                                    column: sym.column,
                                    utf16_column: from_lsp,
                                },
                                window,
                                cx,
                            );
                        }
                    }
                }
                EditEvent::Escape => this.close_workspace_symbols_modal(window, cx),
                _ => {}
            })
            .detach();
            self.workspace_symbol_editor = Some(input);
        }
        self.workspace_symbol_modal_open = true;
        self.workspace_symbol_query.clear();
        self.workspace_symbol_selected = 0;
        self.workspace_symbol_reveal = true;
        self.workspace_symbol_lsp_results.clear();
        self.workspace_symbol_task = None;
        self.refresh_workspace_symbol_cache();
        if let Some(ed) = self.workspace_symbol_editor.clone() {
            ed.update(cx, |e, cx| {
                e.set_value("", window, cx);
                e.focus(window, cx);
            });
        }
        if self.workspace_index.files.is_empty() {
            self.refresh_workspace_index(cx);
        }
        cx.notify();
    }

    pub(crate) fn close_workspace_symbols_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace_symbol_modal_open = false;
        self.workspace_symbol_task = None;
        if let Some(path) = self.active_source_path() {
            self.focus_source_editor(&path, window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn query_lsp_workspace_symbols(&mut self, cx: &mut Context<Self>) {
        let query = self.workspace_symbol_query.trim().to_string();
        let Some(client) = self
            .any_ready_language_client()
            .filter(|c| c.workspace_symbol)
        else {
            self.workspace_symbol_task = None;
            return;
        };
        if query.is_empty() {
            self.workspace_symbol_task = None;
            self.workspace_symbol_lsp_results.clear();
            self.refresh_workspace_symbol_cache();
            return;
        }
        let root = self.panel_workspace.clone();
        self.workspace_symbol_task = Some(cx.spawn(async move |this, cx| {
            let items: Vec<crate::ide_index::WorkspaceSymbol> = cx
                .background_spawn(async move {
                    let val = client
                        .request_workspace("workspace/symbol", serde_json::json!({"query": query}))
                        .await
                        .ok()?;
                    let syms: Vec<lsp_types::SymbolInformation> =
                        serde_json::from_value(val).ok()?;
                    Some(
                        syms.into_iter()
                            .take(40)
                            .filter_map(|si| {
                                let url = url::Url::parse(si.location.uri.as_str()).ok()?;
                                let abs = url.to_file_path().ok()?;
                                let rel = abs.strip_prefix(&root).ok()?.to_path_buf();
                                let kind = match si.kind {
                                    lsp_types::SymbolKind::STRUCT => {
                                        crate::ide_index::IndexedSymbolKind::Struct
                                    }
                                    lsp_types::SymbolKind::CLASS => {
                                        crate::ide_index::IndexedSymbolKind::Class
                                    }
                                    lsp_types::SymbolKind::INTERFACE => {
                                        crate::ide_index::IndexedSymbolKind::Interface
                                    }
                                    lsp_types::SymbolKind::ENUM => {
                                        crate::ide_index::IndexedSymbolKind::Enum
                                    }
                                    lsp_types::SymbolKind::METHOD => {
                                        crate::ide_index::IndexedSymbolKind::Method
                                    }
                                    lsp_types::SymbolKind::MODULE => {
                                        crate::ide_index::IndexedSymbolKind::Module
                                    }
                                    lsp_types::SymbolKind::CONSTANT => {
                                        crate::ide_index::IndexedSymbolKind::Constant
                                    }
                                    _ => crate::ide_index::IndexedSymbolKind::Function,
                                };
                                Some(crate::ide_index::WorkspaceSymbol {
                                    name: si.name.clone(),
                                    kind,
                                    container: si.container_name,
                                    rel_path: rel,
                                    line: si.location.range.start.line as usize,
                                    column: si.location.range.start.character as usize,
                                    end_line: si.location.range.end.line as usize,
                                    signature: si.name,
                                    supertypes: Vec::new(),
                                })
                            })
                            .collect(),
                    )
                })
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |wb, cx| {
                wb.workspace_symbol_lsp_results = items;
                wb.refresh_workspace_symbol_cache();
                cx.notify();
            });
        }));
    }

    #[cfg(test)]
    fn merged_workspace_symbols(&self) -> Vec<crate::ide_index::WorkspaceSymbol> {
        let mut out = self
            .workspace_index
            .search_symbols(&self.workspace_symbol_query, 50);
        let mut seen: std::collections::HashSet<(String, PathBuf, usize)> = out
            .iter()
            .map(|s| (s.name.clone(), s.rel_path.clone(), s.line))
            .collect();
        for lsp_sym in &self.workspace_symbol_lsp_results {
            if seen.insert((lsp_sym.name.clone(), lsp_sym.rel_path.clone(), lsp_sym.line)) {
                out.push(lsp_sym.clone());
            }
        }
        out.truncate(60);
        out
    }

    fn refresh_workspace_symbol_cache(&mut self) {
        let key = (
            self.workspace_symbol_query.clone(),
            self.workspace_index.revision,
            self.workspace_symbol_lsp_results.len(),
        );
        if self.workspace_symbol_cache_key == key && !self.workspace_symbol_cached.is_empty() {
            return;
        }
        let local = self
            .workspace_index
            .search_symbols(&self.workspace_symbol_query, 50);
        let mut out: Vec<(crate::ide_index::WorkspaceSymbol, bool)> =
            local.into_iter().map(|s| (s, false)).collect();
        let mut seen: std::collections::HashSet<(String, PathBuf, usize)> = out
            .iter()
            .map(|(s, _)| (s.name.clone(), s.rel_path.clone(), s.line))
            .collect();
        for lsp_sym in &self.workspace_symbol_lsp_results {
            if seen.insert((lsp_sym.name.clone(), lsp_sym.rel_path.clone(), lsp_sym.line)) {
                out.push((lsp_sym.clone(), true));
            }
        }
        out.truncate(60);
        self.workspace_symbol_cached = out;
        self.workspace_symbol_cache_key = key;
    }

    fn render_workspace_symbols_modal(
        &mut self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.workspace_symbol_modal_open {
            return div().into_any_element();
        }
        self.refresh_workspace_symbol_cache();
        let loc = self.ui_locale;
        let items = self.workspace_symbol_cached.clone();
        let selected = self
            .workspace_symbol_selected
            .min(items.len().saturating_sub(1));
        if std::mem::take(&mut self.workspace_symbol_reveal) && !items.is_empty() {
            self.workspace_symbol_scroll.scroll_to_item(selected);
        }
        let mut list = div()
            .id("kde-workspace-symbols-list")
            .track_scroll(&self.workspace_symbol_scroll)
            .max_h(px(340.))
            .overflow_y_scroll()
            .overflow_x_hidden()
            .flex()
            .flex_col()
            .gap(px(2.));
        if items.is_empty() {
            list = list.child(
                div()
                    .p(px(12.))
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("未找到匹配的工作区符号", "No matching workspace symbols")),
            );
        } else {
            for (idx, (sym, from_lsp)) in items.into_iter().enumerate() {
                let path = sym.rel_path.clone();
                let line = sym.line;
                let col = sym.column;
                let location_label = format!("{}:{}", sym.rel_path.display(), sym.line + 1);
                let container = sym.container.clone();
                list = list.child(
                    Tactile::ghost(("ws-sym-row", idx), s)
                        .w_full()
                        .h(px(28.))
                        .flex_none()
                        .px(px(8.))
                        .justify_between()
                        .gap(px(8.))
                        .lit(idx == selected)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_none()
                                        .px(px(4.))
                                        .py(px(1.))
                                        .rounded(px(3.))
                                        .bg(s.soft)
                                        .font_family(mono_font(cx))
                                        .text_size(px(10.))
                                        .text_color(s.pro.accent_info)
                                        .child(sym.kind.short_badge()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(mono_font(cx))
                                        .text_size(px(FS_META))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(sym.name),
                                )
                                .when_some(container, |r, c| {
                                    r.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(s.muted)
                                            .child(format!("in {c}")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .max_w(px(200.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(s.muted)
                                .child(location_label),
                        )
                        .on_press(cx, move |wb, window, cx| {
                            wb.close_workspace_symbols_modal(window, cx);
                            wb.open_source_at(
                                SourceLocation {
                                    path: path.clone(),
                                    line,
                                    column: col,
                                    utf16_column: from_lsp,
                                },
                                window,
                                cx,
                            );
                        }),
                );
            }
        }
        let card = div()
            .id("kde-ws-sym-card")
            .w(px(580.))
            .max_w(relative(0.9))
            .overflow_hidden()
            .rounded(px(R_MODAL))
            .bg(s.surface)
            .border_1()
            .border_color(s.line_strong)
            .shadow_lg()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(FS_META))
                            .text_color(s.ink)
                            .child(format!(
                                "{} ({} {})",
                                loc.pick("跳转到工作区符号", "Go to Symbol in Workspace"),
                                self.workspace_index.symbols.len(),
                                loc.pick("已索引", "indexed")
                            )),
                    )
                    .child(
                        icon_button_sm("ws-sym-close", ProIcon::Close, "Close", s)
                            .on_press(cx, |wb, window, cx| {
                                wb.close_workspace_symbols_modal(window, cx)
                            }),
                    ),
            )
            .when_some(self.workspace_symbol_editor.as_ref(), |col, ed| {
                col.child(
                    div()
                        .flex_none()
                        .h(px(30.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line_strong)
                        .flex()
                        .items_center()
                        .child(div().flex_1().min_w_0().h_full().child(ed.clone())),
                )
            })
            .child(list)
            .into_any_element();

        self.render_modal(
            "kde-ws-sym-backdrop",
            true,
            72.,
            card,
            Self::close_workspace_symbols_modal,
            cx,
        )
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
        // Never tear down split state BEFORE closing tabs — if the user cancels a dirty prompt,
        // secondary-only dirty tabs must remain visible and reachable in their tab bar!
        let mut to_close = self.code_tab_order.clone();
        if let Some(split) = self.ide_surface.split.as_ref() {
            for path in &split.secondary_tabs {
                if !to_close.contains(path) {
                    to_close.push(path.clone());
                }
            }
        }
        // Close clean tabs immediately; dirty tabs prompt safely without orphaning split panes.
        let mut clean = Vec::new();
        let mut dirty = Vec::new();
        for path in to_close {
            if self.source_is_dirty(&path) {
                dirty.push(path);
            } else {
                clean.push(path);
            }
        }
        for path in clean {
            self.close_workspace_code_tab(&path, window, cx);
        }
        if let Some(first_dirty) = dirty.into_iter().next() {
            self.close_workspace_code_tab(&first_dirty, window, cx);
        }
    }

    pub(crate) fn ide_split_active(&self) -> bool {
        self.ide_surface.split.is_some()
    }

    pub(crate) fn is_secondary_split_active(&self) -> bool {
        self.ide_surface.is_secondary_split_active()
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
            self.ide_surface.active_file = self.active_source_path().or_else(|| {
                match &self.right_surface {
                    RightPaneSurface::CodeFile(p) => Some(p.clone()),
                    _ => None,
                }
            });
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
        let workspace = self.panel_workspace.clone();
        let key = (workspace.clone(), path.to_path_buf());
        let (primary_editor, primary_gen) = self
            .source_documents
            .get(&key)
            .map(|d| (d.editor.clone(), d.edit_generation))?;

        if let Some(existing) = self.ide_surface.split_mirror.as_mut()
            && existing.workspace == workspace
            && existing.path == path
        {
            let mirror = existing.editor.clone();
            if !self.ide_surface.syncing_split_mirror && existing.last_synced_gen != primary_gen {
                let primary_text = primary_editor.read(cx).value().to_string();
                existing.last_synced_gen = primary_gen;
                if mirror.read(cx).value().as_ref() != primary_text.as_str() {
                    self.ide_surface.syncing_split_mirror = true;
                    let (prev_cursor, prev_scroll) =
                        mirror.read_with(cx, |ed, _| (ed.cursor_position(), ed.scroll_offset()));
                    mirror.update(cx, |ed, cx| {
                        ed.set_value(primary_text, window, cx);
                        let max_line = ed.text().lines_len().saturating_sub(1) as u32;
                        let clamped_line = prev_cursor.line.min(max_line);
                        let line_utf16_len = ed
                            .text()
                            .slice_line(clamped_line as usize)
                            .to_string()
                            .trim_end_matches(['\r', '\n'])
                            .chars()
                            .map(char::len_utf16)
                            .sum::<usize>() as u32;
                        ed.set_cursor_position(
                            gpui_kit::component::input::Position::new(
                                clamped_line,
                                prev_cursor.character.min(line_utf16_len),
                            ),
                            window,
                            cx,
                        );
                        ed.set_scroll_offset(prev_scroll, cx);
                    });
                    self.ide_surface.syncing_split_mirror = false;
                }
            }
            return Some(mirror);
        }

        let primary_text = primary_editor.read(cx).value().to_string();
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
                    let (prev_cursor, prev_scroll) =
                        primary.read_with(cx, |ed, _| (ed.cursor_position(), ed.scroll_offset()));
                    primary.update(cx, |ed, cx| {
                        ed.replace_all(updated, window, cx);
                        let max_line = ed.text().lines_len().saturating_sub(1) as u32;
                        let clamped_line = prev_cursor.line.min(max_line);
                        let line_utf16_len = ed
                            .text()
                            .slice_line(clamped_line as usize)
                            .to_string()
                            .trim_end_matches(['\r', '\n'])
                            .chars()
                            .map(char::len_utf16)
                            .sum::<usize>() as u32;
                        ed.set_cursor_position(
                            gpui_kit::component::input::Position::new(
                                clamped_line,
                                prev_cursor.character.min(line_utf16_len),
                            ),
                            window,
                            cx,
                        );
                        ed.set_scroll_offset(prev_scroll, cx);
                    });
                    if let Some(doc_gen) = this
                        .source_documents
                        .get(&(this.panel_workspace.clone(), target_path.clone()))
                        .map(|d| d.edit_generation)
                        && let Some(m) = this.ide_surface.split_mirror.as_mut()
                    {
                        m.last_synced_gen = doc_gen;
                    }
                    this.ide_surface.syncing_split_mirror = false;
                }
            },
        );
        self.connect_language_document(&key, &mirror, cx);
        self.ide_surface.split_mirror = Some(SplitMirrorEditor {
            workspace,
            path: path.to_path_buf(),
            editor: mirror.clone(),
            last_synced_gen: primary_gen,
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
        if self.any_ide_modal_open() || self.any_dialog_open(cx) || ev.is_held {
            return false;
        }
        let editor_focused = self.focused_source_editor(window, cx);
        let debugging_active = self.debugger_is_running_here();
        let mut custom = self.prefs.custom_keybindings.clone();
        for (k, action_name) in crate::ide_plugins::collect_active_keybindings(
            &self.ide_plugin_manifests,
            &self.prefs.ide_disabled_plugins,
        ) {
            custom.entry(k).or_insert(action_name);
        }
        let Some(action) = resolve_ide_keystroke_with_custom(
            self.prefs.ide_keymap,
            &ev.keystroke,
            editor_focused,
            debugging_active,
            &custom,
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
            IdeAction::QuickFix => {
                self.trigger_code_actions_active_source(window, cx);
            }
            IdeAction::ShowHover => {
                self.trigger_keyboard_hover(window, cx);
            }
            IdeAction::ShowSignatureHelp => {
                self.refresh_signature_help_active(true, cx);
            }
            IdeAction::SelectNextOccurrence => {
                self.select_next_occurrence(cx);
            }
            IdeAction::SelectAllOccurrences => {
                self.select_all_occurrences(cx);
            }
            IdeAction::WorkspaceSymbols => {
                self.open_workspace_symbols_modal(window, cx);
            }
            IdeAction::CallHierarchy => {
                self.ide_surface.plugins_open = false;
                self.open_code_navigation(NavigationMode::CallHierarchyIncoming, cx);
            }
            IdeAction::TypeHierarchy => {
                self.ide_surface.plugins_open = false;
                self.open_code_navigation(NavigationMode::TypeHierarchy, cx);
            }
            IdeAction::GoToTypeDefinition => {
                self.go_to_lsp_navigation_target("textDocument/typeDefinition", window, cx);
            }
            IdeAction::GoToImplementation => {
                self.go_to_lsp_navigation_target("textDocument/implementation", window, cx);
            }
            IdeAction::ExtractVariable => {
                self.ide_extract_variable(window, cx);
            }
            IdeAction::ExtractFunction => {
                self.ide_extract_function(window, cx);
            }
            IdeAction::OrganizeImports => {
                self.ide_organize_imports(window, cx);
            }
            IdeAction::ToggleMinimap => {
                self.prefs.ide_minimap = !self.prefs.ide_minimap;
                self.save_prefs();
                cx.notify();
            }
            IdeAction::ToggleInlayHints => {
                self.prefs.ide_inlay_hints = !self.prefs.ide_inlay_hints;
                if !self.prefs.ide_inlay_hints {
                    self.inlay_hints.clear();
                } else {
                    self.refresh_inlay_hints_active(cx);
                }
                self.save_prefs();
                cx.notify();
            }
            IdeAction::UnfoldAll => {
                self.unfold_all_active_source(window, cx);
            }
            IdeAction::DebugRunToCursor => {
                self.debug_run_to_cursor(cx);
            }
            IdeAction::ToggleProfiler => {
                self.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
            }
            IdeAction::ToggleProjectProperties => {
                self.focus_ide_tool_window(IdeToolWindowId::ProjectProperties, window, cx);
            }
            IdeAction::CycleLayoutPreset => {
                let all = IdeLayoutPreset::ALL;
                let cur_idx = all
                    .iter()
                    .position(|&p| p == self.prefs.ide_dock_layout.preset)
                    .unwrap_or(0);
                let next = all[(cur_idx + 1) % all.len()];
                self.apply_ide_layout_preset(next, cx);
            }
            IdeAction::InlineVariable => {
                self.ide_inline_variable(window, cx);
            }
            IdeAction::MoveTypeToFile => {
                self.ide_move_type_to_file(window, cx);
            }
            IdeAction::ChangeSignature => {
                self.open_change_signature_modal(window, cx);
            }
            IdeAction::AddCursorAbove => {
                self.add_cursor_vertical(true, cx);
            }
            IdeAction::AddCursorBelow => {
                self.add_cursor_vertical(false, cx);
            }
            IdeAction::ExpandSelection => {
                self.ast_expand_active_selection(cx);
            }
            IdeAction::ShrinkSelection => {
                self.ast_shrink_active_selection(cx);
            }
            IdeAction::SetNextStatement => {
                self.debug_set_next_statement(cx);
            }
            IdeAction::AttachToProcess => {
                self.open_attach_to_process(window, cx);
            }
            IdeAction::ToggleHotReload => {
                self.toggle_hot_reload(cx);
            }
            IdeAction::ToggleDatabase => {
                self.focus_ide_tool_window(IdeToolWindowId::Database, window, cx);
            }
            IdeAction::ToggleLiveTests => {
                self.toggle_live_unit_testing(cx);
            }
            IdeAction::ExpandMacro => {
                self.expand_macro_active_source(window, cx);
            }
            IdeAction::ToggleVisualDesigner => {
                self.focus_ide_tool_window(IdeToolWindowId::VisualDesigner, window, cx);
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
            .max_w(relative(0.9))
            .overflow_hidden()
            .rounded(px(R_MODAL))
            .border_1()
            .border_color(s.line_strong)
            .bg(s.card)
            .shadow(ide_theme.floating_shadow())
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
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
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick("跳转到行", "Go to Line")),
                    )
                    .child(
                        div()
                            .flex_none()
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
                    .child(div().flex_1().min_w_0().h_full().child(input)),
            )
            .into_any_element();

        self.render_modal(
            "ide-goto-line-backdrop",
            true,
            74.,
            card,
            Self::close_ide_goto_line,
            cx,
        )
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
        if !cx.has_active_drag() {
            self.ide_surface.dragging_tool = None;
            self.ide_surface.dragging_tab = None;
        }
        let wb_weak_drag = cx.weak_entity();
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
        let mut explorer_w = if compact {
            (width * 0.34).clamp(130., 194.)
        } else {
            self.prefs.ide_explorer_w.clamp(190., 400.)
        };
        let right_open = !compact
            && self.prefs.ide_dock_layout.right_open
            && !self.prefs.ide_dock_layout.right_panels.is_empty();
        let mut right_w = if right_open {
            self.prefs.ide_dock_layout.right_width.clamp(220., 460.)
        } else {
            0.
        };
        // Guarantee the central editor stage always retains at least 260px on narrow windows.
        let side_budget = (width - 44. - 260.).max(0.);
        let total_sides = (if any_side_panel { explorer_w } else { 0. }) + right_w;
        if total_sides > side_budget && total_sides > 1.0 {
            let scale = side_budget / total_sides;
            if any_side_panel {
                explorer_w = (explorer_w * scale).max(130.);
            }
            if right_open {
                right_w = (right_w * scale).max(160.);
            }
        }
        let pane_w = (width
            - if any_side_panel { explorer_w + 44. } else { 44. }
            - right_w)
            .max(180.);
        let max_drawer_h = (height - 200.).max(110.);
        let clamped_drawer_h = self.bottom_terminal_h.clamp(110., max_drawer_h);
        let pane_h = (height
            - 96.
            - if self.bottom_terminal_open {
                clamped_drawer_h
            } else {
                0.
            })
        .max(120.);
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
            )
            .when(!compact, |bar| {
                let layout_menu = {
                    let menu = Menu::IdeLayoutPreset;
                    let open = self.open_menu == Some(menu);
                    let cur_preset = self.prefs.ide_dock_layout.preset;
                    let rows = if open {
                        IdeLayoutPreset::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(ix, preset)| {
                                menu_icon_item(
                                    ("ide-layout-preset", ix),
                                    ProIcon::Grid,
                                    preset.label(loc),
                                    s,
                                )
                                .when(cur_preset == preset, |r| r.child(menu_check(s)))
                                .on_press(cx, move |this, _, cx| {
                                    this.close_menu(cx);
                                    this.apply_ide_layout_preset(preset, cx);
                                })
                                .into_any_element()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let trigger = icon_button_sm(
                        "ide-title-layout-preset",
                        ProIcon::Grid,
                        format!(
                            "{}: {}",
                            loc.pick("工作台布局预设", "Workbench Layout Preset"),
                            cur_preset.label(loc)
                        ),
                        s,
                    )
                    .lit(open)
                    .on_press(cx, move |this, _, cx| this.toggle_menu(menu, cx));
                    if open {
                        menu_host(
                            trigger,
                            self.render_menu(menu, MenuPlacement::BelowEnd, 204., rows, s, cx),
                        )
                    } else {
                        div().child(trigger)
                    }
                };
                bar.child(
                    icon_button_sm(
                        "ide-title-toggle-right",
                        ProIcon::SidebarRight,
                        loc.pick("切换右侧检查器停靠栏", "Toggle Right Inspector Dock"),
                        s,
                    )
                    .lit(right_open)
                    .on_press(cx, |this, _, cx| this.toggle_ide_right_dock(cx)),
                )
                .child(layout_menu)
            });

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
                            this.set_unified_build_release(is_rel, cx);
                            this.close_menu(cx);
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
            .overflow_hidden()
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
                        "ide-tb-workspace-symbols",
                        ProIcon::List,
                        format!(
                            "{} · {}",
                            loc.pick("跳转到工作区符号", "Go to Symbol in Workspace"),
                            keymap.hint(IdeAction::WorkspaceSymbols)
                        ),
                        s,
                    )
                    .size(px(24.))
                    .lit(self.workspace_symbol_modal_open)
                    .on_press(cx, |this, window, cx| {
                        this.open_workspace_symbols_modal(window, cx);
                    }),
                )
                .child(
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
                    icon_button_sm(
                        "ide-tb-profiler",
                        ProIcon::Activity,
                        loc.pick("性能分析器 (CPU / 内存 / 构建)", "Performance Profiler (CPU / Memory / Build)"),
                        s,
                    )
                    .size(px(24.))
                    .lit(self.profiler.monitoring || self.profiler.sampling_cpu)
                    .on_press(cx, |this, window, cx| {
                        this.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
                    }),
                )
                .child(
                    icon_button_sm(
                        "ide-tb-project-props",
                        ProIcon::ProjectFolder,
                        loc.pick("项目属性与依赖管理", "Project Properties & Packages"),
                        s,
                    )
                    .size(px(24.))
                    .on_press(cx, |this, window, cx| {
                        this.focus_ide_tool_window(IdeToolWindowId::ProjectProperties, window, cx);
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
            && self.ide_surface.bottom_extra_panel.is_none()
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
                            if this.prefs.ide_dock_layout.zone_of(IdeToolWindowId::Explorer)
                                == DockZone::Right
                            {
                                if this.prefs.ide_dock_layout.right_open
                                    && this.prefs.ide_dock_layout.right_active
                                        == Some(IdeToolWindowId::Explorer)
                                {
                                    this.prefs.ide_dock_layout.right_open = false;
                                } else {
                                    this.prefs.ide_dock_layout.right_open = true;
                                    this.prefs.ide_dock_layout.right_active =
                                        Some(IdeToolWindowId::Explorer);
                                }
                                this.save_prefs();
                                cx.notify();
                                return;
                            }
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
                            && this.ide_surface.bottom_extra_panel.is_none()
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

        let explorer: Option<AnyElement> = if plugins_visible {
            Some(self.render_ide_plugins_panel(explorer_w, s, cx))
        } else if search_visible {
            Some(self.render_ide_search(&workspace, explorer_w, s, cx))
        } else if navigation_visible {
            Some(self.render_code_navigation(explorer_w, s, cx))
        } else if nav_visible {
            match self.prefs.ide_dock_layout.left_active {
                Some(panel)
                    if !matches!(
                        panel,
                        IdeToolWindowId::Explorer
                            | IdeToolWindowId::Search
                            | IdeToolWindowId::Navigation
                            | IdeToolWindowId::Plugins
                    ) =>
                {
                    let body = self.render_ide_tool_window_body(panel, explorer_w, s, window, cx);
                    Some(
                        div()
                            .w(px(explorer_w))
                            .h_full()
                            .flex_none()
                            .border_r_1()
                            .border_color(s.line_soft)
                            .bg(s.stage)
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("ide-left-dock-header")
                                    .h(px(30.))
                                    .px(px(8.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(s.line_soft)
                                    .bg(s.tray)
                                    .cursor_grab()
                                    .on_drag(
                                        IdeToolWindowDrag {
                                            tool: panel,
                                            label: SharedString::from(panel.label(loc)),
                                            bg: s.card,
                                            ink: s.ink,
                                            accent: s.primary,
                                        },
                                        {
                                            let weak = wb_weak_drag.clone();
                                            move |d, _, _, cx| {
                                                let _ = weak.update(cx, |wb, cx| {
                                                    wb.ide_surface.dragging_tool = Some(panel);
                                                    cx.notify();
                                                });
                                                cx.new(|_| IdeToolWindowDragPreview(d.clone()))
                                            }
                                        },
                                    )
                                    .child(
                                        div()
                                            .text_size(px(FS_TAG))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(panel.label(loc)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.))
                                            .child(
                                                icon_button_sm(
                                                    "ide-left-move-right",
                                                    ProIcon::SidebarRight,
                                                    loc.pick("停靠到右侧栏", "Dock to Right"),
                                                    s,
                                                )
                                                .size(px(20.))
                                                .on_press(cx, move |this, _, cx| {
                                                    this.move_ide_tool_window(panel, DockZone::Right, cx);
                                                }),
                                            )
                                            .child(
                                                icon_button_sm(
                                                    "ide-left-move-bottom",
                                                    ProIcon::PanelBottom,
                                                    loc.pick("停靠到底部栏", "Dock to Bottom"),
                                                    s,
                                                )
                                                .size(px(20.))
                                                .on_press(cx, move |this, _, cx| {
                                                    this.move_ide_tool_window(panel, DockZone::Bottom, cx);
                                                }),
                                            )
                                            .child(
                                                icon_button_sm(
                                                    "ide-left-float",
                                                    ProIcon::ExternalArrow,
                                                    loc.pick("弹出独立窗口", "Float in Window"),
                                                    s,
                                                )
                                                .size(px(20.))
                                                .on_press(cx, move |this, _, cx| {
                                                    this.open_detached_tool_window(panel, cx);
                                                }),
                                            )
                                            .child(
                                                icon_button_sm(
                                                    "ide-left-back-explorer",
                                                    ProIcon::Folder,
                                                    loc.pick("返回资源管理器", "Back to Explorer"),
                                                    s,
                                                )
                                                .size(px(20.))
                                                .on_press(cx, |this, _, cx| {
                                                    this.prefs.ide_dock_layout.left_active =
                                                        Some(IdeToolWindowId::Explorer);
                                                    this.open_ide_file_view(cx);
                                                }),
                                            ),
                                    ),
                            )
                            .child(div().flex_1().min_h_0().overflow_hidden().child(body))
                            .into_any_element(),
                    )
                }
                Some(IdeToolWindowId::Navigation) => {
                    Some(self.render_code_navigation(explorer_w, s, cx))
                }
                Some(IdeToolWindowId::Search) => {
                    self.ensure_ide_search_ready(window, cx);
                    Some(self.render_ide_search(&workspace, explorer_w, s, cx))
                }
                Some(IdeToolWindowId::Plugins) => {
                    Some(self.render_ide_plugins_panel(explorer_w, s, cx))
                }
                _ => {
                    // Never render a duplicate Solution Explorer when Explorer is docked in Right Dock.
                    if self.prefs.ide_dock_layout.zone_of(IdeToolWindowId::Explorer)
                        == DockZone::Right
                        && let Some(fallback) = self
                            .prefs
                            .ide_dock_layout
                            .left_panels
                            .first()
                            .copied()
                    {
                        Some(self.render_ide_tool_window_body(fallback, explorer_w, s, window, cx))
                    } else {
                        Some(self.render_ide_explorer(&workspace, &project, valid, explorer_w, s, cx))
                    }
                }
            }
        } else {
            None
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
            let (open, close, mid_close, ctx_path, drop_target) = (
                path.clone(),
                path.clone(),
                path.clone(),
                path.clone(),
                path.clone(),
            );
            let tab_drag = IdeTabDrag {
                path: path.clone(),
                label: SharedString::from(name.clone()),
                bg: s.card,
                ink: s.ink,
                border: s.primary.opacity(0.7),
            };
            let wb_tab_drag = wb_weak_drag.clone();
            let drag_tab_path = path.clone();
            tabs_strip = tabs_strip.child(
                div()
                    .id(("ide-tab-wrap", index))
                    .relative()
                    .flex()
                    .flex_none()
                    .h(px(32.))
                    .items_center()
                    .gap(px(1.))
                    .rounded_t(px(6.))
                    .px(px(2.))
                    .on_drag(tab_drag, move |d, _, _, cx| {
                        let _ = wb_tab_drag.update(cx, |wb, cx| {
                            wb.ide_surface.dragging_tab = Some(drag_tab_path.clone());
                            cx.notify();
                        });
                        cx.new(|_| IdeTabDragPreview(d.clone()))
                    })
                    .drag_over::<IdeTabDrag>(move |style, dragged, _, _| {
                        if dragged.path == drop_target {
                            style.opacity(0.45)
                        } else {
                            style.border_l_2().border_color(accent_color)
                        }
                    })
                    .on_drop(cx.listener({
                        let target_path = path.clone();
                        move |this, dragged: &IdeTabDrag, _, cx| {
                            this.reorder_code_tab(&dragged.path, &target_path, cx);
                        }
                    }))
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
                                .min_w_0()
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
                                    .min_w_0()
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
                                this.record_ide_nav(&open_s);
                                if !this.open_code_tabs.contains_key(&open_s) {
                                    this.request_workspace_file_read(open_s.clone());
                                } else {
                                    this.focus_source_editor(&open_s, window, cx);
                                }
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
                    let span = pane_w.max(180.);
                    let min_pane = (span * 0.25).min(180.);
                    let first_w = (span * ratio).clamp(min_pane, (span - min_pane).max(min_pane));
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
                    let span = pane_h.max(120.);
                    let min_pane = (span * 0.25).min(110.);
                    let first_h = (span * ratio).clamp(min_pane, (span - min_pane).max(min_pane));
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
            let extra_panel = self.ide_surface.bottom_extra_panel;
            let problems_active = extra_panel.is_none() && self.ide_surface.problems.visible;
            let tests_active = extra_panel.is_none() && !problems_active && self.test_explorer_visible();
            let debug_active = extra_panel.is_none()
                && !problems_active
                && !tests_active
                && self.debugger_visible();
            let output_active = extra_panel.is_none()
                && !problems_active
                && !tests_active
                && !debug_active
                && self.ide_surface.output_visible;
            let profiler_active = extra_panel == Some(IdeToolWindowId::Profiler);
            let props_active = extra_panel == Some(IdeToolWindowId::ProjectProperties);
            let db_active = extra_panel == Some(IdeToolWindowId::Database);
            let designer_active = extra_panel == Some(IdeToolWindowId::VisualDesigner);
            let terminal_active = extra_panel.is_none()
                && !problems_active
                && !tests_active
                && !debug_active
                && !output_active;
            let active_bottom_tool = if let Some(extra) = extra_panel {
                extra
            } else if problems_active {
                IdeToolWindowId::Problems
            } else if tests_active {
                IdeToolWindowId::Tests
            } else if debug_active {
                IdeToolWindowId::Debug
            } else if output_active {
                IdeToolWindowId::Output
            } else {
                IdeToolWindowId::Terminal
            };
            let problem_count = problem_total;
            let dock_tab = |id_name: &'static str,
                            tool_id: IdeToolWindowId,
                            active: bool,
                            label: String,
                            on_click: Box<dyn Fn(&mut KarWorkbench, &mut Window, &mut Context<KarWorkbench>)>,
                            cx: &mut Context<Self>| {
                let drag_payload = IdeToolWindowDrag {
                    tool: tool_id,
                    label: SharedString::from(tool_id.label(loc)),
                    bg: s.card,
                    ink: s.ink,
                    accent: s.primary,
                };
                let weak_drag = wb_weak_drag.clone();
                div()
                    .id(SharedString::from(format!("{id_name}-drag")))
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h_full()
                    .on_drag(drag_payload, move |d, _, _, cx| {
                        let _ = weak_drag.update(cx, |wb, cx| {
                            wb.ide_surface.dragging_tool = Some(tool_id);
                            cx.notify();
                        });
                        cx.new(|_| IdeToolWindowDragPreview(d.clone()))
                    })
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
            let mut dock_tabs_strip = div()
                .id("ide-bottom-dock-tabs-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_x_scroll()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(dock_tab(
                    "ide-dock-tab-problems",
                    IdeToolWindowId::Problems,
                    problems_active,
                    if problem_count > 0 {
                        format!("{} ({problem_count})", loc.pick("错误列表", "Error List"))
                    } else {
                        loc.pick("错误列表", "Error List").to_owned()
                    },
                    Box::new(|this, _, cx| {
                        this.ide_surface.bottom_extra_panel = None;
                        this.open_ide_problems(cx);
                    }),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-output",
                    IdeToolWindowId::Output,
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
                    IdeToolWindowId::Terminal,
                    terminal_active,
                    loc.pick("终端", "Terminal").to_owned(),
                    Box::new(|this, _, cx| this.show_ide_terminal(cx)),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-debug",
                    IdeToolWindowId::Debug,
                    debug_active,
                    loc.pick("调试", "Debug").to_owned(),
                    Box::new(|this, _, cx| {
                        this.ide_surface.bottom_extra_panel = None;
                        this.show_ide_debugger(cx);
                    }),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-tests",
                    IdeToolWindowId::Tests,
                    tests_active,
                    loc.pick("测试资源管理器", "Test Explorer").to_owned(),
                    Box::new(|this, window, cx| {
                        this.ide_surface.bottom_extra_panel = None;
                        this.open_test_explorer(window, cx);
                    }),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-profiler",
                    IdeToolWindowId::Profiler,
                    profiler_active,
                    if self.profiler.monitoring || self.profiler.sampling_cpu {
                        loc.pick("性能分析 ●", "Profiler ●").to_owned()
                    } else {
                        loc.pick("性能分析", "Profiler").to_owned()
                    },
                    Box::new(|this, _, cx| {
                        this.activate_bottom_tool_window(IdeToolWindowId::Profiler, cx);
                        cx.notify();
                    }),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-project-props",
                    IdeToolWindowId::ProjectProperties,
                    props_active,
                    loc.pick("项目与依赖", "Project").to_owned(),
                    Box::new(|this, _, cx| {
                        this.activate_bottom_tool_window(IdeToolWindowId::ProjectProperties, cx);
                        cx.notify();
                    }),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-database",
                    IdeToolWindowId::Database,
                    db_active,
                    loc.pick("数据库", "Database").to_owned(),
                    Box::new(|this, _, cx| {
                        this.activate_bottom_tool_window(IdeToolWindowId::Database, cx);
                        cx.notify();
                    }),
                    cx,
                ))
                .child(dock_tab(
                    "ide-dock-tab-visual-designer",
                    IdeToolWindowId::VisualDesigner,
                    designer_active,
                    loc.pick("设计器", "Designer").to_owned(),
                    Box::new(|this, _, cx| {
                        this.activate_bottom_tool_window(IdeToolWindowId::VisualDesigner, cx);
                        cx.notify();
                    }),
                    cx,
                ));
            if let Some(other) = extra_panel
                && !matches!(
                    other,
                    IdeToolWindowId::Profiler
                        | IdeToolWindowId::ProjectProperties
                        | IdeToolWindowId::Database
                        | IdeToolWindowId::VisualDesigner
                        | IdeToolWindowId::Tests
                )
            {
                dock_tabs_strip = dock_tabs_strip.child(dock_tab(
                    "ide-dock-tab-extra",
                    other,
                    true,
                    other.label(loc).to_owned(),
                    Box::new(move |this, _, cx| {
                        this.activate_bottom_tool_window(other, cx);
                        cx.notify();
                    }),
                    cx,
                ));
            }
            let dock_header = div()
                .h(px(30.))
                .px(px(8.))
                .flex_none()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(4.))
                .border_b_1()
                .border_color(s.line_soft)
                .bg(s.tray)
                .child(dock_tabs_strip)
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            icon_button_sm(
                                "ide-dock-move-right",
                                ProIcon::SidebarRight,
                                loc.pick("移动到右侧停靠栏", "Move to Right Dock"),
                                s,
                            )
                            .on_press(cx, move |this, _, cx| {
                                this.move_ide_tool_window(active_bottom_tool, DockZone::Right, cx);
                            }),
                        )
                        .child(
                            icon_button_sm(
                                "ide-dock-float",
                                ProIcon::ExternalArrow,
                                loc.pick("弹出到独立浮动窗口", "Float in Detached Window"),
                                s,
                            )
                            .on_press(cx, move |this, _, cx| {
                                this.open_detached_tool_window(active_bottom_tool, cx);
                            }),
                        )
                        .child(
                            icon_button_sm(
                                "ide-dock-close",
                                ProIcon::Close,
                                loc.pick("收起底部面板", "Hide bottom dock"),
                                s,
                            )
                            .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx)),
                        ),
                );
            let drawer = if let Some(extra) = extra_panel {
                self.render_ide_tool_window_body(extra, pane_w, s, window, cx)
            } else if let Some(ref problem_rows) = problems {
                self.render_ide_problems(problem_rows, s, cx)
            } else {
                self.render_bottom_terminal_drawer(s, window, cx)
            };
            let drawer_height = clamped_drawer_h;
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
                .flex_none()
                .lit(open)
                .text_size(px(FS_TAG))
                .ink(s.muted, s.ink)
                .tip_above(loc.pick("快速切换 KDE 主题与字体", "Quick switch KDE theme & font"))
                .child(
                    div()
                        .max_w(px(150.))
                        .truncate()
                        .whitespace_nowrap()
                        .child(format!("{} · {}", ide_theme.name, active_mono)),
                )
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
            .overflow_hidden()
            .whitespace_nowrap()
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
                        .child(
                            div()
                                .max_w(px(120.))
                                .truncate()
                                .whitespace_nowrap()
                                .child(branch),
                        )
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
            .when_some(self.active_source_lsp_status(), |bar, (lang, lang_label, ready, starting)| {
                let badge_color = if ready {
                    ide_theme.added()
                } else if starting {
                    ide_theme.modified()
                } else {
                    s.muted
                };
                let label = if ready {
                    format!("LSP: {lang_label} ●")
                } else if starting {
                    format!("LSP: {lang_label} …")
                } else {
                    format!("AST: {lang_label}")
                };
                bar.child(
                    Tactile::ghost("ide-status-lsp-health", s)
                        .h(px(20.))
                        .px(px(5.))
                        .gap(px(4.))
                        .radius(4.)
                        .lit(ready)
                        .text_size(px(FS_TAG))
                        .ink(badge_color, s.ink)
                        .tip_above(if ready {
                            loc.pick("编译器级 LSP 语义引擎已就绪（点击切换/重启）", "Compiler LSP engine ready (click to toggle/restart)")
                        } else {
                            loc.pick("当前使用 Tree-sitter AST 本地引擎（点击启动 LSP）", "Local Tree-sitter AST active (click to start LSP)")
                        })
                        .child(label)
                        .on_press(cx, move |this, _, cx| {
                            this.toggle_language(lang, cx);
                        }),
                )
            })
            .when(self.hot_reload_enabled(), |bar| {
                bar.child(
                    Tactile::ghost("ide-status-hot-reload", s)
                        .h(px(20.))
                        .px(px(5.))
                        .gap(px(4.))
                        .radius(4.)
                        .lit(true)
                        .text_size(px(FS_TAG))
                        .ink(ide_theme.modified(), s.ink)
                        .tip_above(loc.pick("点击关闭热重载", "Click to disable Hot Reload"))
                        .child(pro_icon(ProIcon::Bolt, 10.5, ide_theme.modified()))
                        .child(loc.pick("热重载", "Hot Reload"))
                        .on_press(cx, |this, _, cx| this.toggle_hot_reload(cx)),
                )
            })
            .when(self.live_unit_testing, |bar| {
                bar.child(
                    Tactile::ghost("ide-status-live-test", s)
                        .h(px(20.))
                        .px(px(5.))
                        .gap(px(4.))
                        .radius(4.)
                        .lit(true)
                        .text_size(px(FS_TAG))
                        .ink(ide_theme.added(), s.ink)
                        .tip_above(loc.pick("点击关闭实时单元测试", "Click to disable Live Unit Testing"))
                        .child(pro_icon(ProIcon::Check, 10.5, ide_theme.added()))
                        .child(loc.pick("实时测试", "Live Test"))
                        .on_press(cx, |this, _, cx| this.toggle_live_unit_testing(cx)),
                )
            })
            .child(div().flex_1().min_w_0())
            .when_some(loading_file, |bar, label| {
                bar.child(div().min_w_0().truncate().child(label))
            })
            .when_some(cursor_pos, |bar, (ln, col)| {
                let cursor_count = self.active_source_cursor_count();
                let pos_text = if cursor_count > 1 {
                    format!("Ln {ln}, Col {col} ({cursor_count} cursors)")
                } else if selection_len > 0 {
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
        let change_sig = self.render_change_signature_modal(&ide_theme, s, cx);
        let macro_expand = self.render_macro_expansion_modal(&ide_theme, s, cx);
        let workspace_symbols = self.render_workspace_symbols_modal(s, cx);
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
        let right_dock_grip = right_open.then(|| {
            div()
                .id("ide-right-dock-resize-grip")
                .w(px(4.))
                .h_full()
                .flex_none()
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(|d| d.bg(s.primary.opacity(0.45)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.ide_surface.right_dock_drag = Some((
                            f32::from(ev.position.x),
                            this.prefs.ide_dock_layout.right_width,
                        ));
                        cx.stop_propagation();
                    }),
                )
        });
        let right_dock: Option<AnyElement> = if right_open {
            let panels = self.prefs.ide_dock_layout.right_panels.clone();
            let active_right = self
                .prefs
                .ide_dock_layout
                .right_active
                .filter(|p| panels.contains(p))
                .or_else(|| panels.first().copied())
                .unwrap_or(IdeToolWindowId::Navigation);
            let mut r_tabs = div()
                .id("ide-right-dock-tabs")
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(2.))
                .overflow_x_scroll();
            for (idx, panel) in panels.iter().copied().enumerate() {
                let is_active = panel == active_right;
                let r_drag = IdeToolWindowDrag {
                    tool: panel,
                    label: SharedString::from(panel.label(loc)),
                    bg: s.card,
                    ink: s.ink,
                    accent: s.primary,
                };
                let weak_r = wb_weak_drag.clone();
                r_tabs = r_tabs.child(
                    div()
                        .id(("ide-right-tab-drag", idx))
                        .flex_none()
                        .on_drag(r_drag, move |d, _, _, cx| {
                            let _ = weak_r.update(cx, |wb, cx| {
                                wb.ide_surface.dragging_tool = Some(panel);
                                cx.notify();
                            });
                            cx.new(|_| IdeToolWindowDragPreview(d.clone()))
                        })
                        .child(
                            Tactile::ghost(("ide-right-tab", idx), s)
                                .h(px(23.))
                                .px(px(6.))
                                .radius(4.)
                                .flex_none()
                                .lit(is_active)
                                .ink(if is_active { s.ink } else { s.muted }, s.ink)
                                .text_size(px(FS_TAG))
                                .when(is_active, |t| t.font_weight(FontWeight::SEMIBOLD))
                                .child(panel.label(loc))
                                .on_press(cx, move |this, _, cx| {
                                    this.prefs.ide_dock_layout.right_active = Some(panel);
                                    if panel == IdeToolWindowId::ProjectProperties {
                                        this.refresh_project_properties(cx);
                                    } else if panel == IdeToolWindowId::Database {
                                        this.refresh_database_explorer_async(cx);
                                    }
                                    this.save_prefs();
                                    cx.notify();
                                }),
                        ),
                );
            }
            let r_header = div()
                .h(px(30.))
                .px(px(6.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(3.))
                .border_b_1()
                .border_color(s.line_soft)
                .bg(s.tray)
                .child(r_tabs)
                .child(
                    icon_button_sm(
                        "ide-right-move-left",
                        ProIcon::SidebarLeft,
                        loc.pick("移动到左侧停靠栏", "Move to Left Dock"),
                        s,
                    )
                    .size(px(20.))
                    .on_press(cx, move |this, _, cx| {
                        this.move_ide_tool_window(active_right, DockZone::Left, cx);
                    }),
                )
                .child(
                    icon_button_sm(
                        "ide-right-move-bottom",
                        ProIcon::PanelBottom,
                        loc.pick("移动到底部停靠栏", "Move to Bottom Dock"),
                        s,
                    )
                    .size(px(20.))
                    .on_press(cx, move |this, _, cx| {
                        this.move_ide_tool_window(active_right, DockZone::Bottom, cx);
                    }),
                )
                .child(
                    icon_button_sm(
                        "ide-right-float",
                        ProIcon::ExternalArrow,
                        loc.pick("弹出到独立浮动窗口", "Float in Detached Window"),
                        s,
                    )
                    .size(px(20.))
                    .on_press(cx, move |this, _, cx| {
                        this.open_detached_tool_window(active_right, cx);
                    }),
                )
                .child(
                    icon_button_sm(
                        "ide-right-close",
                        ProIcon::Close,
                        loc.pick("收起右侧停靠栏", "Close Right Dock"),
                        s,
                    )
                    .size(px(20.))
                    .on_press(cx, |this, _, cx| this.toggle_ide_right_dock(cx)),
                );
            let r_body = self.render_ide_tool_window_body(active_right, right_w, s, window, cx);
            Some(
                div()
                    .id("ide-right-dock")
                    .w(px(right_w))
                    .h_full()
                    .flex_none()
                    .border_l_1()
                    .border_color(s.line_soft)
                    .bg(s.stage)
                    .flex()
                    .flex_col()
                    .child(r_header)
                    .child(div().flex_1().min_h_0().overflow_hidden().child(r_body))
                    .into_any_element(),
            )
        } else {
            None
        };
        let resizing = self.ide_surface.explorer_drag.is_some()
            || self.ide_surface.dock_drag.is_some()
            || self.ide_surface.right_dock_drag.is_some()
            || self.ide_surface.split_drag.is_some();
        let tool_drag_overlay = (self.ide_surface.dragging_tool.is_some() && cx.has_active_drag())
            .then(|| {
                let primary = s.primary;
                let diamond_target = |id: &'static str,
                                      icon: ProIcon,
                                      label: &'static str,
                                      on_drop_fn: Box<
                    dyn Fn(&mut KarWorkbench, &IdeToolWindowDrag, &mut Window, &mut Context<KarWorkbench>),
                >,
                                      cx: &mut Context<Self>| {
                    div()
                        .id(id)
                        .w(px(76.))
                        .h(px(46.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(primary.opacity(0.6))
                        .bg(s.card.opacity(0.94))
                        .shadow_md()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .drag_over::<IdeToolWindowDrag>(move |style, _, _, _| {
                            style
                                .bg(primary.opacity(0.28))
                                .border_2()
                                .border_color(primary)
                        })
                        .on_drop(cx.listener(move |this, dragged: &IdeToolWindowDrag, win, cx| {
                            this.ide_surface.dragging_tool = None;
                            on_drop_fn(this, dragged, win, cx);
                        }))
                        .child(pro_icon(icon, 14., primary))
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(label),
                        )
                };

                div()
                    .id("ide-docking-diamond-overlay")
                    .absolute()
                    .inset_0()
                    .child(
                        // Outer Left edge drop strip
                        div()
                            .id("ide-dock-edge-left")
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(44.))
                            .bg(primary.opacity(0.06))
                            .border_r_1()
                            .border_color(primary.opacity(0.25))
                            .drag_over::<IdeToolWindowDrag>(move |style, _, _, _| {
                                style
                                    .w(px(92.))
                                    .bg(primary.opacity(0.22))
                                    .border_r_2()
                                    .border_color(primary)
                            })
                            .on_drop(cx.listener(|this, dragged: &IdeToolWindowDrag, _, cx| {
                                this.ide_surface.dragging_tool = None;
                                this.move_ide_tool_window(dragged.tool, DockZone::Left, cx);
                            })),
                    )
                    .child(
                        // Outer Right edge drop strip
                        div()
                            .id("ide-dock-edge-right")
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .w(px(44.))
                            .bg(primary.opacity(0.06))
                            .border_l_1()
                            .border_color(primary.opacity(0.25))
                            .drag_over::<IdeToolWindowDrag>(move |style, _, _, _| {
                                style
                                    .w(px(92.))
                                    .bg(primary.opacity(0.22))
                                    .border_l_2()
                                    .border_color(primary)
                            })
                            .on_drop(cx.listener(|this, dragged: &IdeToolWindowDrag, _, cx| {
                                this.ide_surface.dragging_tool = None;
                                this.move_ide_tool_window(dragged.tool, DockZone::Right, cx);
                            })),
                    )
                    .child(
                        // Outer Bottom edge drop strip
                        div()
                            .id("ide-dock-edge-bottom")
                            .absolute()
                            .left(px(48.))
                            .right(px(48.))
                            .bottom_0()
                            .h(px(40.))
                            .bg(primary.opacity(0.06))
                            .border_t_1()
                            .border_color(primary.opacity(0.25))
                            .drag_over::<IdeToolWindowDrag>(move |style, _, _, _| {
                                style
                                    .h(px(84.))
                                    .bg(primary.opacity(0.22))
                                    .border_t_2()
                                    .border_color(primary)
                            })
                            .on_drop(cx.listener(|this, dragged: &IdeToolWindowDrag, _, cx| {
                                this.ide_surface.dragging_tool = None;
                                this.move_ide_tool_window(dragged.tool, DockZone::Bottom, cx);
                            })),
                    )
                    .child(
                        // Visual Studio Center Four-Way Docking Diamond
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                arrive(
                                    div()
                                        .p(px(8.))
                                        .rounded(px(14.))
                                        .bg(s.stage.opacity(0.86))
                                        .border_1()
                                        .border_color(primary.opacity(0.45))
                                        .shadow_lg()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(diamond_target(
                                                    "ide-diamond-left",
                                                    ProIcon::SidebarLeft,
                                                    loc.pick("左侧停靠", "Dock Left"),
                                                    Box::new(|this, d, _, cx| {
                                                        this.move_ide_tool_window(d.tool, DockZone::Left, cx);
                                                    }),
                                                    cx,
                                                ))
                                                .child(diamond_target(
                                                    "ide-diamond-float",
                                                    ProIcon::ExternalArrow,
                                                    loc.pick("独立浮动", "Float"),
                                                    Box::new(|this, d, _, cx| {
                                                        this.open_detached_tool_window(d.tool, cx);
                                                    }),
                                                    cx,
                                                ))
                                                .child(diamond_target(
                                                    "ide-diamond-right",
                                                    ProIcon::SidebarRight,
                                                    loc.pick("右侧停靠", "Dock Right"),
                                                    Box::new(|this, d, _, cx| {
                                                        this.move_ide_tool_window(d.tool, DockZone::Right, cx);
                                                    }),
                                                    cx,
                                                )),
                                        )
                                        .child(diamond_target(
                                            "ide-diamond-bottom",
                                            ProIcon::PanelBottom,
                                            loc.pick("底部停靠", "Dock Bottom"),
                                            Box::new(|this, d, _, cx| {
                                                this.move_ide_tool_window(d.tool, DockZone::Bottom, cx);
                                            }),
                                            cx,
                                        )),
                                    "ide-dock-diamond-in",
                                    0,
                                    6.,
                                    cx,
                                ),
                            ),
                    )
            });

        let tab_split_overlay = (self.ide_surface.dragging_tab.is_some() && cx.has_active_drag())
            .then(|| {
                let primary = s.primary;
                div()
                    .id("ide-tab-split-overlay")
                    .absolute()
                    .inset_0()
                    .child(
                        div()
                            .id("ide-tab-drop-split-right")
                            .absolute()
                            .right_0()
                            .top(px(36.))
                            .bottom(px(36.))
                            .w(px(56.))
                            .bg(primary.opacity(0.08))
                            .border_l_1()
                            .border_color(primary.opacity(0.4))
                            .flex()
                            .items_center()
                            .justify_center()
                            .drag_over::<IdeTabDrag>(move |style, _, _, _| {
                                style
                                    .w(px(120.))
                                    .bg(primary.opacity(0.24))
                                    .border_l_2()
                                    .border_color(primary)
                            })
                            .on_drop(cx.listener(|this, dragged: &IdeTabDrag, win, cx| {
                                this.ide_surface.dragging_tab = None;
                                this.split_ide_editor(
                                    IdeSplitDirection::Vertical,
                                    Some(dragged.path.clone()),
                                    win,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(primary)
                                    .child(loc.pick("右分屏", "Split R")),
                            ),
                    )
                    .child(
                        div()
                            .id("ide-tab-drop-split-down")
                            .absolute()
                            .left(px(56.))
                            .right(px(56.))
                            .bottom_0()
                            .h(px(44.))
                            .bg(primary.opacity(0.08))
                            .border_t_1()
                            .border_color(primary.opacity(0.4))
                            .flex()
                            .items_center()
                            .justify_center()
                            .drag_over::<IdeTabDrag>(move |style, _, _, _| {
                                style
                                    .h(px(96.))
                                    .bg(primary.opacity(0.24))
                                    .border_t_2()
                                    .border_color(primary)
                            })
                            .on_drop(cx.listener(|this, dragged: &IdeTabDrag, win, cx| {
                                this.ide_surface.dragging_tab = None;
                                this.split_ide_editor(
                                    IdeSplitDirection::Horizontal,
                                    Some(dragged.path.clone()),
                                    win,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(primary)
                                    .child(loc.pick("下分屏", "Split Down")),
                            ),
                    )
            });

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
                if ks.key == "escape"
                    && (this.ide_surface.explorer_drag.is_some()
                        || this.ide_surface.right_dock_drag.is_some()
                        || this.ide_surface.dock_drag.is_some()
                        || this.ide_surface.split_drag.is_some())
                {
                    this.ide_surface.explorer_drag = None;
                    this.ide_surface.right_dock_drag = None;
                    this.ide_surface.dock_drag = None;
                    this.ide_surface.split_drag = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.any_ide_modal_open() || this.any_dialog_open(cx) {
                    return;
                }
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
                let end_drag = |this: &mut Self, cx: &mut Context<Self>| {
                    let split_ended = this.ide_surface.split_drag.take().is_some();
                    if this.ide_surface.explorer_drag.take().is_some()
                        || this.ide_surface.right_dock_drag.take().is_some()
                        || this.ide_surface.dock_drag.take().is_some()
                    {
                        this.save_prefs();
                        cx.notify();
                    } else if split_ended {
                        cx.notify();
                    }
                };
                root.on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        end_drag(this, cx);
                        return;
                    }
                    if let Some((start_x, start_w)) = this.ide_surface.explorer_drag {
                        let delta = f32::from(ev.position.x) - start_x;
                        this.prefs.ide_explorer_w = (start_w + delta).clamp(190., 400.);
                        cx.notify();
                    } else if let Some((start_x, start_w)) = this.ide_surface.right_dock_drag {
                        let delta = start_x - f32::from(ev.position.x);
                        this.prefs.ide_dock_layout.right_width =
                            (start_w + delta).clamp(220., 460.);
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
                    cx.listener(move |this, _, _, cx| end_drag(this, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| end_drag(this, cx)),
                )
            })
            .child(toolbar)
            .child(vs_toolbar)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(rail)
                    .children(explorer)
                    .children(explorer_grip)
                    .child(main)
                    .children(right_dock_grip)
                    .children(right_dock)
                    .when_some(tool_drag_overlay, |row, overlay| row.child(overlay))
                    .when_some(tab_split_overlay, |row, overlay| row.child(overlay)),
            )
            .child(status)
            .when_some(kantor_ui::overlay::menu_shield(window), |root, shield| {
                root.child(shield)
            })
            .child(palette)
            .child(goto_line)
            .child(change_sig)
            .child(macro_expand)
            .child(workspace_symbols)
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
            menu_icon_item("vs-m-new-window", ProIcon::ExternalArrow, loc.pick("新建 KDE 窗口", "New IDE Window"), s)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_new_ide_window(cx);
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
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-quick-fix", ProIcon::Bolt, loc.pick("快速修复 / 代码操作", "Quick Fix / Code Actions"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::QuickFix), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.trigger_code_actions_active_source(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-complete", ProIcon::Sparkles, loc.pick("触发智能补全", "Trigger IntelliSense"), s)
                .disabled(!has_editor)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.trigger_completions_active_source(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-sig-help", ProIcon::Code, loc.pick("参数签名提示", "Signature Help"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ShowSignatureHelp), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.refresh_signature_help_active(true, cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-next-occ", ProIcon::Plus, loc.pick("选择下一个匹配项 (多光标)", "Add Next Occurrence"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::SelectNextOccurrence), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.select_next_occurrence(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-all-occ", ProIcon::List, loc.pick("选择全部匹配项 (多光标)", "Select All Occurrences"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::SelectAllOccurrences), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.select_all_occurrences(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-cursor-above", ProIcon::ArrowUp, loc.pick("在上方添加光标 (列编辑)", "Add Cursor Above"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::AddCursorAbove), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.add_cursor_vertical(true, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-cursor-below", ProIcon::ArrowDown, loc.pick("在下方添加光标 (列编辑)", "Add Cursor Below"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::AddCursorBelow), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.add_cursor_vertical(false, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-col-box", ProIcon::Grid, loc.pick("列/矩形框选 (Column Selection)", "Column / Box Selection"), s)
                .disabled(!has_editor)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.select_column_box_from_selection(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-expand-ast", ProIcon::Expand, loc.pick("扩大 AST 语法选区 (Expand Selection)", "Expand AST Selection"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ExpandSelection), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.ast_expand_active_selection(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-shrink-ast", ProIcon::ArrowLeft, loc.pick("缩小 AST 语法选区 (Shrink Selection)", "Shrink AST Selection"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ShrinkSelection), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.ast_shrink_active_selection(cx);
                })
                .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-extract-var", ProIcon::Code, loc.pick("提取为变量 (Refactor)", "Extract Variable"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ExtractVariable), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.ide_extract_variable(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-inline-var", ProIcon::Code, loc.pick("内联局部变量 (Inline Variable)", "Inline Variable"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::InlineVariable), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.ide_inline_variable(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-extract-fn", ProIcon::Code, loc.pick("提取为函数 (作用域感知)", "Extract Function (Scope-Aware)"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ExtractFunction), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.ide_extract_function(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-change-sig", ProIcon::Sliders, loc.pick("更改函数签名 (Change Signature)…", "Change Signature…"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ChangeSignature), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_change_signature_modal(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-move-type", ProIcon::FolderPlus, loc.pick("将类型移至独立文件 (Move Type)", "Move Type to Own File"), s)
                .disabled(!has_editor)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.ide_move_type_to_file(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-organize-imports", ProIcon::List, loc.pick("整理导入 (Organize Imports)", "Organize Imports"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::OrganizeImports), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.ide_organize_imports(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-expand-macro", ProIcon::Sparkles, loc.pick("宏递归展开检查器 (LSP / AST)", "Expand Macro Recursively (LSP / AST)"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::ExpandMacro), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.expand_macro_active_source(window, cx);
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
            menu_icon_item("vs-m-ws-symbols", ProIcon::Search, loc.pick("跳转到工作区符号", "Go to Symbol in Workspace"), s)
                .child(menu_hint(km.hint(IdeAction::WorkspaceSymbols), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_workspace_symbols_modal(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-outline", ProIcon::List, loc.pick("类视图 / 文件结构", "Structure & Outline"), s)
                .child(menu_hint(km.hint(IdeAction::FileStructure), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_code_navigation(NavigationMode::Outline, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-call-hier", ProIcon::GitBranch, loc.pick("调用层次结构 (Call Hierarchy)", "Call Hierarchy"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::CallHierarchy), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_code_navigation(NavigationMode::CallHierarchyIncoming, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-type-hier", ProIcon::Grid, loc.pick("类型层次结构 (Type Hierarchy)", "Type Hierarchy"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::TypeHierarchy), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.open_code_navigation(NavigationMode::TypeHierarchy, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-type-def", ProIcon::Code, loc.pick("转到类型定义", "Go to Type Definition"), s)
                .disabled(!has_editor)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.go_to_lsp_navigation_target("textDocument/typeDefinition", window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-impl", ProIcon::Code, loc.pick("转到实现", "Go to Implementation"), s)
                .disabled(!has_editor)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.go_to_lsp_navigation_target("textDocument/implementation", window, cx);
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
            menu_icon_item("vs-m-profiler", ProIcon::Activity, loc.pick("性能分析器 (Profiler)", "Performance Profiler"), s)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-project-props", ProIcon::ProjectFolder, loc.pick("项目属性与依赖管理", "Project & Packages"), s)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.focus_ide_tool_window(IdeToolWindowId::ProjectProperties, window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-database", ProIcon::Database, loc.pick("数据库浏览器 (SQLite / PG / MySQL)", "Database Explorer (SQLite / PG / MySQL)"), s)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.focus_ide_tool_window(IdeToolWindowId::Database, window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-visual-designer", ProIcon::Sparkles, loc.pick("可视化 UI / 着色器设计器", "Visual UI & Shader Designer"), s)
                .child(menu_hint(km.hint(IdeAction::ToggleVisualDesigner), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.focus_ide_tool_window(IdeToolWindowId::VisualDesigner, window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-right-dock", ProIcon::SidebarRight, loc.pick("右侧检查器停靠栏", "Right Inspector Dock"), s)
                .when(self.prefs.ide_dock_layout.right_open, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.toggle_ide_right_dock(cx);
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
            menu_icon_item("vs-m-minimap", ProIcon::Grid, loc.pick("代码缩略图 (Minimap)", "Code Minimap"), s)
                .when(self.prefs.ide_minimap, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.prefs.ide_minimap = !this.prefs.ide_minimap;
                    this.save_prefs();
                    cx.notify();
                })
                .into_any_element(),
            menu_icon_item("vs-m-inlay-hints", ProIcon::Sparkles, loc.pick("内联类型提示 (Inlay Hints)", "Inlay Hints"), s)
                .when(self.prefs.ide_inlay_hints, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.prefs.ide_inlay_hints = !this.prefs.ide_inlay_hints;
                    if !this.prefs.ide_inlay_hints {
                        this.inlay_hints.clear();
                    } else {
                        this.refresh_inlay_hints_active(cx);
                    }
                    this.save_prefs();
                    cx.notify();
                })
                .into_any_element(),
            menu_icon_item("vs-m-unfold-all", ProIcon::Expand, loc.pick("展开全部代码折叠", "Unfold All"), s)
                .disabled(!has_editor)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.unfold_all_active_source(window, cx);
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
            menu_icon_item("vs-m-preset-vs", ProIcon::Grid, loc.pick("布局: Visual Studio (右侧资源管理器)", "Layout: Visual Studio"), s)
                .when(self.prefs.ide_dock_layout.preset == IdeLayoutPreset::VisualStudio, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.apply_ide_layout_preset(IdeLayoutPreset::VisualStudio, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-preset-dual", ProIcon::Grid, loc.pick("布局: 双侧工作台", "Layout: Dual-Side Focus"), s)
                .when(self.prefs.ide_dock_layout.preset == IdeLayoutPreset::DualSide, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.apply_ide_layout_preset(IdeLayoutPreset::DualSide, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-preset-modern", ProIcon::Grid, loc.pick("布局: 现代默认", "Layout: Modern Default"), s)
                .when(self.prefs.ide_dock_layout.preset == IdeLayoutPreset::ModernDefault, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.apply_ide_layout_preset(IdeLayoutPreset::ModernDefault, cx);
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
                    this.check_selected_workspace(cx);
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
                    this.set_unified_build_release(false, cx);
                    this.close_menu(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-cfg-release", ProIcon::Sliders, loc.pick("配置: Release", "Configuration: Release"), s)
                .when(self.prefs.ide_build_release, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.set_unified_build_release(true, cx);
                    this.close_menu(cx);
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
            menu_icon_item("vs-m-run-to-cursor", ProIcon::ArrowRight, loc.pick("运行到光标处 (Run to Cursor)", "Run to Cursor"), s)
                .disabled(!has_editor)
                .child(menu_hint(km.hint(IdeAction::DebugRunToCursor), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.debug_run_to_cursor(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-set-next-stmt", ProIcon::ArrowRight, loc.pick("设置下一条语句 (Set Next Statement)", "Set Next Statement"), s)
                .disabled(!paused || !has_editor)
                .child(menu_hint(km.hint(IdeAction::SetNextStatement), s))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.debug_set_next_statement(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-attach-proc", ProIcon::Activity, loc.pick("附加到进程 / 转储分析 (Attach / Core Dump)…", "Attach to Process / Core Dump…"), s)
                .child(menu_hint(km.hint(IdeAction::AttachToProcess), s))
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.open_attach_to_process(window, cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-hot-reload", ProIcon::Bolt, loc.pick("热重载 (保存自动重建调试)", "Hot Reload on Save"), s)
                .when(self.hot_reload_enabled(), |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.toggle_hot_reload(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-dotnet-hot-reload", ProIcon::Sparkles, loc.pick("⚡ .NET 进程内 IL 热重载 (dotnet watch)", "⚡ .NET IL Hot Reload (dotnet watch)"), s)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.start_dotnet_inprocess_hot_reload(window, cx);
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
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-dbg-profiler", ProIcon::Activity, loc.pick("性能分析器 (CPU / 内存)", "Performance Profiler"), s)
                .on_press(cx, |this, window, cx| {
                    this.close_menu(cx);
                    this.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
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
            menu_divider(s).into_any_element(),
            menu_icon_item("vs-m-test-live", ProIcon::Bolt, loc.pick("实时单元测试 (Live Unit Testing)", "Live Unit Testing"), s)
                .when(self.live_unit_testing, |r| r.child(menu_check(s)))
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.toggle_live_unit_testing(cx);
                })
                .into_any_element(),
            menu_icon_item("vs-m-test-coverage", ProIcon::Activity, loc.pick("加载代码覆盖率 (LCOV / Cobertura)", "Load Code Coverage (LCOV / Cobertura)"), s)
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.refresh_workspace_coverage(cx);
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

    #[::core::prelude::v1::test]
    fn kde_visual_studio_four_pillars_end_to_end() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("vs_parity_ws");
        let ws_other = root.join("vs_parity_other");
        let chat_dir = root.join("chats");
        std::fs::create_dir_all(ws.join("src/deep/nested")).unwrap();
        std::fs::create_dir_all(ws.join(".vscode")).unwrap();
        std::fs::create_dir_all(&ws_other).unwrap();
        std::fs::create_dir_all(&chat_dir).unwrap();

        std::fs::write(
            ws.join("Cargo.toml"),
            r#"[package]
name = "parity_app"
version = "0.2.0"
edition = "2024"

[features]
default = ["simd"]
simd = []

[dependencies]
serde = "1.0"

[dev-dependencies]
tempfile = "3"
"#,
        )
        .unwrap();
        std::fs::write(
            ws.join(".vscode/launch.json"),
            r#"{"version":"0.2.0","configurations":[{"name":"Run Parity","type":"lldb","request":"launch","args":["--fast"],"cwd":"${workspaceFolder}","env":{"RUST_LOG":"debug"}}]}"#,
        )
        .unwrap();

        let lib_rs_text = "\
use std::path::PathBuf;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub trait Processor {
    fn process(&self, val: i32) -> i32;
}

pub struct TurboEngine {
    pub factor: i32,
}

impl Processor for TurboEngine {
    fn process(&self, val: i32) -> i32 {
        let out = val * self.factor;
        out
    }
}

pub fn run_pipeline(engine: &TurboEngine) -> i32 {
    let a = engine.process(10);
    let b = engine.process(20);
    a + b
}
";
        let worker_rs_text = "\
pub fn deep_worker_helper() -> i32 {
    crate::run_pipeline(&crate::TurboEngine { factor: 2 })
}
";
        std::fs::write(ws.join("src/lib.rs"), lib_rs_text).unwrap();
        std::fs::write(ws.join("src/deep/nested/worker.rs"), worker_rs_text).unwrap();

        // Install a real declarative plugin manifest contributing snippets, commands, & keybindings.
        let custom_plugin = crate::ide_plugins::IdePluginManifest {
            id: "test.vs.pack".into(),
            name: "Test VS Pack".into(),
            version: "1.0.0".into(),
            author: "Kwork QA".into(),
            description: "End-to-end test pack".into(),
            snippets: vec![crate::ide_plugins::PluginSnippetSpec {
                prefix: "vslog".into(),
                body: "tracing::info!(\"hello\");".into(),
                description: "VS Pack log snippet".into(),
                languages: vec!["rust".into()],
            }],
            keybindings: vec![crate::ide_plugins::PluginKeybindingSpec {
                keystroke: "cmd-shift-y".into(),
                action: "ToggleProfiler".into(),
            }],
            commands: vec![crate::ide_plugins::PluginCommandSpec {
                id: "test.pack.echo".into(),
                title: "VS Pack Echo Check".into(),
                shell_command: "echo ok".into(),
                category: "Test".into(),
                hook_command: None,
            }],
            language_servers: Vec::new(),
            icon_overrides: Default::default(),
            entrypoint: None,
            runtime: None,
            mode: None,
            hooks: Vec::new(),
        };
        crate::ide_plugins::install_manifest(&chat_dir, &custom_plugin).unwrap();

        let config = WorkbenchConfig {
            workspace_dir: ws.clone(),
            docs_dir: root.join("docs"),
            chat_dir: chat_dir.clone(),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        let f_lib = PathBuf::from("src/lib.rs");
        let f_worker = PathBuf::from("src/deep/nested/worker.rs");

        let preview = |path: &PathBuf, text: &str| {
            let mut p = workspace_preview(&ws, path.clone(), text.into(), false);
            p.editable = true;
            p
        };

        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert!(wb.ide_active());

                // Build WorkspaceIndex synchronously for deterministic headless verification.
                wb.workspace_index =
                    std::sync::Arc::new(crate::ide_index::WorkspaceIndex::build(&ws, 1));
                assert!(
                    wb.workspace_index.files.contains(&f_worker),
                    "Unlimited-depth index must discover src/deep/nested/worker.rs"
                );

                // Open both source files.
                for (path, text) in [(&f_lib, lib_rs_text), (&f_worker, worker_rs_text)] {
                    wb.open_workspace_code_tab(path.clone(), cx);
                    wb.workspace_file_loaded(path, preview(path, text), wb.desktop_mode, window, cx);
                }

                // ── PILLAR 1: IntelliSense + Snippets + Multi-Cursor + Refactoring + Minimap + Split Session + Tab Reorder ──
                let plugin_snips = crate::ide_plugins::collect_active_snippets(
                    &wb.ide_plugin_manifests,
                    &wb.prefs.ide_disabled_plugins,
                );
                let completions = wb.workspace_index.local_completions(
                    lib_rs_text,
                    "vslog",
                    "rust",
                    &plugin_snips,
                    40,
                );
                assert!(
                    completions.iter().any(|c| c.label == "vslog"),
                    "Plugin snippet must appear in IntelliSense completions"
                );
                let sym_completions = wb.workspace_index.local_completions(
                    lib_rs_text,
                    "Turbo",
                    "rust",
                    &plugin_snips,
                    40,
                );
                assert!(
                    sym_completions.iter().any(|c| c.label == "TurboEngine"),
                    "Workspace symbol must appear in local IntelliSense completions"
                );

                // Organize Imports transforms active buffer cleanly.
                wb.open_workspace_code_tab(f_lib.clone(), cx);
                wb.ide_organize_imports(window, cx);
                let after_org = wb.source_editor(&f_lib).unwrap().read(cx).value().to_string();
                assert!(
                    after_org.starts_with("use std::collections::BTreeMap;\nuse std::path::PathBuf;\n\n"),
                    "Organize Imports must sort & deduplicate imports: {after_org}"
                );

                // Multi-cursor Select Next & Select All occurrences (caret on `process`).
                let ed = wb.source_editor(&f_lib).unwrap();
                let proc_line = after_org
                    .lines()
                    .position(|l| l.contains("fn process"))
                    .unwrap() as u32;
                let proc_col = after_org
                    .lines()
                    .nth(proc_line as usize)
                    .unwrap()
                    .find("process")
                    .unwrap() as u32;
                ed.update(cx, |e, cx| {
                    e.set_cursor_position(
                        gpui_kit::component::input::Position::new(proc_line, proc_col + 2),
                        window,
                        cx,
                    );
                });
                wb.select_next_occurrence(cx);
                let key_lib = (ws.clone(), f_lib.clone());
                assert!(
                    wb.source_documents[&key_lib].multi_cursor_ranges.len() >= 1,
                    "SelectNextOccurrence must select word under caret"
                );
                wb.select_next_occurrence(cx);
                assert!(
                    wb.source_documents[&key_lib].multi_cursor_ranges.len() >= 2,
                    "2nd SelectNextOccurrence must add next occurrence"
                );
                wb.select_all_occurrences(cx);
                assert!(
                    wb.source_documents[&key_lib].multi_cursor_ranges.len() >= 3,
                    "SelectAllOccurrences must find all occurrences of `process`"
                );

                // Minimap, Inlay Hints, Unfold All toggles.
                assert!(wb.prefs.ide_minimap);
                assert!(wb.prefs.ide_inlay_hints);
                wb.unfold_all_active_source(window, cx);

                // Tab drag-reorder & Split Editor session persistence.
                assert_eq!(wb.code_tab_order, vec![f_lib.clone(), f_worker.clone()]);
                wb.reorder_code_tab(&f_worker, &f_lib, cx);
                assert_eq!(wb.code_tab_order, vec![f_worker.clone(), f_lib.clone()]);

                wb.split_ide_editor(IdeSplitDirection::Vertical, Some(f_worker.clone()), window, cx);
                assert!(wb.ide_split_active());
                wb.checkpoint_ide_session(cx);
                wb.open_ide_folder(ws_other.clone(), window, cx);
                assert!(!wb.ide_split_active());
                wb.open_ide_folder(ws.clone(), window, cx);
                assert!(
                    wb.ide_split_active(),
                    "Restoring project session must persist & reopen split editor layout"
                );

                // Re-populate index & open files after folder switch.
                wb.workspace_index =
                    std::sync::Arc::new(crate::ide_index::WorkspaceIndex::build(&ws, 2));
                for (path, text) in [(&f_lib, lib_rs_text), (&f_worker, worker_rs_text)] {
                    wb.workspace_file_loaded(path, preview(path, text), wb.desktop_mode, window, cx);
                }

                // Position-aware Back/Forward navigation.
                wb.open_source_at(
                    SourceLocation { path: f_lib.clone(), line: 10, column: 4, utf16_column: false },
                    window,
                    cx,
                );
                wb.open_source_at(
                    SourceLocation { path: f_worker.clone(), line: 1, column: 2, utf16_column: false },
                    window,
                    cx,
                );
                assert!(wb.can_ide_nav_back());
                wb.ide_nav_back(window, cx);
                assert_eq!(wb.active_source_path().as_ref(), Some(&f_lib));
                assert!(wb.can_ide_nav_forward());
                wb.ide_nav_forward(window, cx);
                assert_eq!(wb.active_source_path().as_ref(), Some(&f_worker));

                // ── PILLAR 2: Breakpoints + Overview Ruler + Debug Tabs + Profiler ──
                wb.open_workspace_code_tab(f_lib.clone(), cx);
                wb.toggle_source_breakpoint(cx);
                let bp_key = (ws.clone(), f_lib.clone());
                assert!(
                    !wb.breakpoint_lines_for_overview(&bp_key).is_empty(),
                    "Toggling breakpoint must populate overview ruler markers"
                );
                let mut bp_spec = crate::debugger::BreakpointSpec::simple(12);
                bp_spec.condition = Some("val > 5".into());
                bp_spec.log_message = Some("hit val={val}".into());
                assert!(bp_spec.is_conditional());
                assert!(bp_spec.is_logpoint());

                wb.show_ide_debugger(cx);
                wb.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
                wb.profiler.active_tab = crate::workbench::profiler::ProfilerTab::CpuHotspots;
                wb.profiler.active_tab = crate::workbench::profiler::ProfilerTab::BuildTimings;
                wb.profiler.active_tab = crate::workbench::profiler::ProfilerTab::Telemetry;

                // ── PILLAR 3: Workspace Symbols (Cmd+T), Call Hierarchy, Type Hierarchy ──
                wb.open_workspace_symbols_modal(window, cx);
                wb.workspace_symbol_query = "Turbo".into();
                let ws_syms = wb.merged_workspace_symbols();
                assert!(
                    ws_syms.iter().any(|s| s.name == "TurboEngine"),
                    "Cmd+T Workspace Symbols must find TurboEngine"
                );
                wb.close_workspace_symbols_modal(window, cx);

                let empty_overlays = std::collections::HashMap::new();
                let callers = wb
                    .workspace_index
                    .incoming_calls("run_pipeline", &empty_overlays, 20);
                assert!(
                    callers.iter().any(|c| c.caller_name.contains("deep_worker_helper")),
                    "Incoming Call Hierarchy must find deep_worker_helper -> run_pipeline"
                );
                let (supers, subs) = wb.workspace_index.type_hierarchy("Processor");
                assert!(supers.is_empty());
                assert!(
                    subs.iter().any(|t| t.name == "TurboEngine"),
                    "Type Hierarchy must find impl Processor for TurboEngine"
                );

                // ── PILLAR 4: Docking Presets, Right Inspector Dock, Project Properties, Declarative Plugins ──
                wb.apply_ide_layout_preset(IdeLayoutPreset::VisualStudio, cx);
                assert_eq!(wb.prefs.ide_dock_layout.preset, IdeLayoutPreset::VisualStudio);
                assert_eq!(
                    wb.prefs.ide_dock_layout.zone_of(IdeToolWindowId::Explorer),
                    DockZone::Right
                );
                assert!(wb.prefs.ide_dock_layout.right_open);

                wb.move_ide_tool_window(IdeToolWindowId::Profiler, DockZone::Right, cx);
                assert_eq!(
                    wb.prefs.ide_dock_layout.zone_of(IdeToolWindowId::Profiler),
                    DockZone::Right
                );
                wb.move_ide_tool_window(IdeToolWindowId::ProjectProperties, DockZone::Bottom, cx);
                assert_eq!(
                    wb.prefs.ide_dock_layout.zone_of(IdeToolWindowId::ProjectProperties),
                    DockZone::Bottom
                );
                assert_eq!(wb.project_props.snapshot.name, "parity_app");
                assert!(
                    wb.project_props
                        .snapshot
                        .dependencies
                        .iter()
                        .any(|d| d.name == "serde"),
                    "Project Properties must parse Cargo.toml dependencies"
                );
                let imported = crate::ide_project_props::import_portable_launch_profiles(&ws);
                assert_eq!(imported.len(), 1);
                assert_eq!(imported[0].0, "Run Parity");

                // Declarative plugin command surfaced in Command Palette & revoked when disabled.
                wb.cmd_query = "VS Pack".into();
                assert!(
                    wb.filtered_plugin_palette_commands()
                        .iter()
                        .any(|(_, c)| c.id == "test.pack.echo"),
                    "Plugin command must surface in Command Palette"
                );
                wb.prefs.ide_disabled_plugins.insert("test.vs.pack".into());
                assert!(
                    wb.filtered_plugin_palette_commands().is_empty(),
                    "Disabling plugin must immediately revoke its palette commands"
                );
                wb.prefs.ide_disabled_plugins.remove("test.vs.pack");
                wb.cmd_query.clear();

                // Unified Debug/Release build config syncs Cargo + .NET.
                wb.set_unified_build_release(true, cx);
                assert!(wb.prefs.ide_build_release);
                assert_eq!(
                    wb.prefs.launch_profiles[&ws].dotnet_configuration,
                    crate::dotnet_project::Configuration::Release
                );
                wb.set_unified_build_release(false, cx);
                assert!(!wb.prefs.ide_build_release);

                // Layout Preset menu opens/closes cleanly.
                wb.toggle_menu(Menu::IdeLayoutPreset, cx);
                assert_eq!(wb.open_menu, Some(Menu::IdeLayoutPreset));
                wb.toggle_menu(Menu::IdeLayoutPreset, cx);
                assert_eq!(wb.open_menu, None);

                // Cycle all 4 layout presets cleanly.
                for preset in IdeLayoutPreset::ALL {
                    wb.apply_ide_layout_preset(preset, cx);
                }
            });
        });

        // Draw real GPUI frames across Visual Studio preset + Right Inspector Dock + Bottom Dock!
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.apply_ide_layout_preset(IdeLayoutPreset::VisualStudio, cx);
                wb.focus_ide_tool_window(IdeToolWindowId::ProjectProperties, window, cx);
            });
        });
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.apply_ide_layout_preset(IdeLayoutPreset::DualSide, cx);
                wb.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
                wb.open_workspace_symbols_modal(window, cx);
            });
        });
        window.run_until_parked();
    }

    #[::core::prelude::v1::test]
    fn kde_visual_studio_flagship_polish_end_to_end() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("vs_flagship_ws");
        let chat_dir = root.join("chats");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(&chat_dir).unwrap();

        let calc_rs = "\
pub fn compute(a: i32, b: i32) -> i32 {
    let temp = a + b;
    temp * 2
}

pub struct Invoice {
    pub total: i32,
}

impl Invoice {
    pub fn doubled(&self) -> i32 {
        self.total * 2
    }
}
";
        let caller_rs = "\
pub fn run_calc() -> i32 {
    crate::calc::compute(10, 20)
}
";
        let conflict_rs = "\
fn pick() -> i32 {
<<<<<<< HEAD
    let v = 1;
||||||| base
    let v = 0;
=======
    let v = 2;
>>>>>>> feature/new
    v
}
<<<<<<< HEAD
const A: i32 = 10;
=======
const B: i32 = 20;
>>>>>>> feature/new
";
        std::fs::write(ws.join("src/calc.rs"), calc_rs).unwrap();
        std::fs::write(ws.join("src/caller.rs"), caller_rs).unwrap();
        std::fs::write(ws.join("src/conflict.rs"), conflict_rs).unwrap();
        // LCOV coverage report covering src/calc.rs lines 1..3 (2 covered, 1 uncovered).
        std::fs::write(
            ws.join("lcov.info"),
            format!(
                "SF:{}\nDA:1,3\nDA:2,3\nDA:3,0\nend_of_record\n",
                ws.join("src/calc.rs").display()
            ),
        )
        .unwrap();

        // Create a real local git repository with 2 commits for Commit Graph testing.
        let _ = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["init", "-q"])
            .status();
        let _ = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["config", "user.name", "Kwork QA"])
            .status();
        let _ = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["config", "user.email", "qa@kwork.dev"])
            .status();
        let _ = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["add", "src/calc.rs"])
            .status();
        let _ = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["commit", "-q", "-m", "init calc"])
            .status();
        let _ = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["add", "src/caller.rs"])
            .status();
        let _ = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["commit", "-q", "-m", "add caller"])
            .status();

        // Create a real SQLite DB if sqlite3 CLI is installed (present by default on macOS).
        let db_created = std::process::Command::new("sqlite3")
            .arg(ws.join("app.db"))
            .arg("CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT); INSERT INTO users(name) VALUES ('Ada'), ('Linus');")
            .status()
            .is_ok_and(|s| s.success());

        let config = WorkbenchConfig {
            workspace_dir: ws.clone(),
            docs_dir: root.join("docs"),
            chat_dir: chat_dir.clone(),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        let f_calc = PathBuf::from("src/calc.rs");
        let f_caller = PathBuf::from("src/caller.rs");
        let f_conflict = PathBuf::from("src/conflict.rs");

        let preview = |path: &PathBuf, text: &str| {
            let mut p = workspace_preview(&ws, path.clone(), text.into(), false);
            p.editable = true;
            p
        };

        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.workspace_index =
                    std::sync::Arc::new(crate::ide_index::WorkspaceIndex::build(&ws, 1));
                for (path, text) in [
                    (&f_calc, calc_rs),
                    (&f_caller, caller_rs),
                    (&f_conflict, conflict_rs),
                ] {
                    wb.open_workspace_code_tab(path.clone(), cx);
                    wb.workspace_file_loaded(path, preview(path, text), wb.desktop_mode, window, cx);
                }

                // ── DIMENSION 1: Inline Variable, Change Signature Modal, Move Type, Multi-Cursor Column Box ──
                wb.open_workspace_code_tab(f_calc.clone(), cx);
                let ed_calc = wb.source_editor(&f_calc).unwrap();
                // 1a. Inline Variable (`let temp = a + b;` on line 1)
                ed_calc.update(cx, |e, cx| {
                    e.set_cursor_position(gpui_kit::component::input::Position::new(1, 8), window, cx);
                });
                wb.ide_inline_variable(window, cx);
                let after_inline = ed_calc.read(cx).value().to_string();
                assert!(
                    !after_inline.contains("let temp =") && after_inline.contains("(a + b) * 2"),
                    "Inline Variable must replace downstream uses: {after_inline}"
                );

                // 1b. Change Signature Modal renames & swaps params across src/calc.rs and src/caller.rs
                ed_calc.update(cx, |e, cx| {
                    e.set_cursor_position(gpui_kit::component::input::Position::new(0, 8), window, cx);
                });
                wb.open_change_signature_modal(window, cx);
                assert!(wb.change_sig_open);
                wb.change_sig_name_input
                    .as_ref()
                    .unwrap()
                    .update(cx, |e, cx| e.set_value("sum_twice", window, cx));
                wb.change_sig_params_input
                    .as_ref()
                    .unwrap()
                    .update(cx, |e, cx| e.set_value("b: i32, a: i32", window, cx));
                wb.apply_change_signature_modal(window, cx);
                assert!(!wb.change_sig_open);
                let calc_after_sig = ed_calc.read(cx).value().to_string();
                let caller_after_sig = wb.source_editor(&f_caller).unwrap().read(cx).value().to_string();
                assert!(
                    calc_after_sig.contains("pub fn sum_twice(b: i32, a: i32)"),
                    "Change Signature must update declaration: {calc_after_sig}"
                );
                assert!(
                    caller_after_sig.contains("sum_twice(20, 10)"),
                    "Change Signature must reorder arguments at cross-file call site: {caller_after_sig}"
                );

                // 1c. Move Type to Own File (`pub struct Invoice` + `impl Invoice`)
                let inv_line = calc_after_sig
                    .lines()
                    .position(|l| l.contains("pub struct Invoice"))
                    .unwrap() as u32;
                ed_calc.update(cx, |e, cx| {
                    e.set_cursor_position(gpui_kit::component::input::Position::new(inv_line, 4), window, cx);
                });
                wb.ide_move_type_to_file(window, cx);
                assert!(
                    ws.join("src/invoice.rs").is_file(),
                    "Move Type must create sibling file src/invoice.rs"
                );
                let moved_text = std::fs::read_to_string(ws.join("src/invoice.rs")).unwrap();
                assert!(moved_text.contains("pub struct Invoice") && moved_text.contains("impl Invoice"));
                let calc_after_move = ed_calc.read(cx).value().to_string();
                assert!(calc_after_move.contains("mod invoice;"));

                // 1d. Add Cursor Below & Column/Box Selection
                ed_calc.update(cx, |e, cx| {
                    e.set_cursor_position(gpui_kit::component::input::Position::new(0, 0), window, cx);
                });
                wb.add_cursor_vertical(false, cx);
                let calc_key = (ws.clone(), f_calc.clone());
                assert!(wb.source_documents[&calc_key].multi_cursor_ranges.len() >= 2);
                wb.select_column_block(0, 2, 0, 3, cx);
                assert_eq!(wb.source_documents[&calc_key].multi_cursor_ranges.len(), 3);

                // ── DIMENSION 2: Debugger Attach/HotReload/ParallelStacks + Profiler Heap Snapshot Diff ──
                wb.open_attach_to_process(window, cx);
                wb.toggle_hot_reload(cx);
                assert!(wb.hot_reload_enabled());
                wb.toggle_hot_reload(cx);
                assert!(!wb.hot_reload_enabled());
                wb.profiler.active_tab = crate::workbench::profiler::ProfilerTab::MemorySnapshots;
                wb.profiler.memory_snapshots = vec![
                    crate::workbench::profiler::MemorySnapshot {
                        id: 1,
                        label: "Snap #1".into(),
                        total_rss_mb: 64.0,
                        total_dirty_mb: 32.0,
                        regions: vec![crate::workbench::profiler::MemoryRegionStat {
                            region: "MALLOC_LARGE".into(),
                            resident_mb: 32.0,
                            dirty_mb: 32.0,
                            region_count: 4,
                        }],
                        objects: Vec::new(),
                    },
                    crate::workbench::profiler::MemorySnapshot {
                        id: 2,
                        label: "Snap #2".into(),
                        total_rss_mb: 96.0,
                        total_dirty_mb: 64.0,
                        regions: vec![crate::workbench::profiler::MemoryRegionStat {
                            region: "MALLOC_LARGE".into(),
                            resident_mb: 64.0,
                            dirty_mb: 64.0,
                            region_count: 8,
                        }],
                        objects: Vec::new(),
                    },
                ];

                // ── DIMENSION 3: 3-Way Merge Resolver, Commit Graph, Coverage, Live Test, SQLite DB ──
                wb.open_workspace_code_tab(f_conflict.clone(), cx);
                assert!(crate::ide_git_merge::has_conflict_markers(
                    &wb.source_editor(&f_conflict).unwrap().read(cx).value().to_string()
                ));
                assert!(wb.resolve_merge_conflict_in_editor(
                    &f_conflict,
                    Some(0),
                    crate::ide_git_merge::MergeChoice::Incoming,
                    window,
                    cx,
                ));
                assert!(wb.resolve_merge_conflict_in_editor(
                    &f_conflict,
                    None,
                    crate::ide_git_merge::MergeChoice::Both,
                    window,
                    cx,
                ));
                let resolved_text = wb
                    .source_editor(&f_conflict)
                    .unwrap()
                    .read(cx)
                    .value()
                    .to_string();
                assert!(!crate::ide_git_merge::has_conflict_markers(&resolved_text));
                assert!(resolved_text.contains("let v = 2;"));
                assert!(resolved_text.contains("const A: i32 = 10;"));
                assert!(resolved_text.contains("const B: i32 = 20;"));

                wb.refresh_commit_graph(cx);
                assert!(
                    wb.commit_graph.len() >= 2,
                    "Topological commit graph must load both git commits"
                );

                wb.refresh_workspace_coverage(cx);
                assert!(wb.coverage_report.is_some(), "LCOV coverage must auto-discover");
                wb.toggle_live_unit_testing(cx);
                assert!(wb.live_unit_testing);

                // ── DIMENSION 4: Dockable SQLite Database Tool Window across Left / Right / Bottom ──
                wb.focus_ide_tool_window(IdeToolWindowId::Database, window, cx);
            });
        });
        window.run_until_parked();
        window.update(|_window, cx| {
            view.update(cx, |wb, cx| {
                if db_created {
                    assert!(
                        wb.database.discovered_dbs.contains(&PathBuf::from("app.db")),
                        "Database Explorer must discover workspace app.db"
                    );
                }
                wb.move_ide_tool_window(IdeToolWindowId::Database, DockZone::Bottom, cx);
                assert_eq!(
                    wb.prefs.ide_dock_layout.zone_of(IdeToolWindowId::Database),
                    DockZone::Bottom
                );
                wb.move_ide_tool_window(IdeToolWindowId::Database, DockZone::Left, cx);
                assert_eq!(
                    wb.prefs.ide_dock_layout.zone_of(IdeToolWindowId::Database),
                    DockZone::Left
                );
                wb.move_ide_tool_window(IdeToolWindowId::Database, DockZone::Right, cx);
                assert_eq!(
                    wb.prefs.ide_dock_layout.zone_of(IdeToolWindowId::Database),
                    DockZone::Right
                );

                // ── DIMENSION 5: Programmable Script Plugin Sandbox ──
                wb.create_programmable_plugin_and_reload(cx);
                assert!(
                    wb.ide_plugin_manifests
                        .iter()
                        .any(|m| m.id.starts_with("user.script.") && m.entrypoint.is_some()),
                    "Programmable script plugin scaffold must load with entrypoint"
                );
                let req = crate::ide_plugin_runtime::PluginHookRequest {
                    hook: "on_save".into(),
                    workspace: ws.display().to_string(),
                    file: Some("src/calc.rs".into()),
                    content: Some("// FIXME: polish\nfn x() {}\n".into()),
                    prefix: None,
                    line: Some(0),
                };
                let (resps, logs) = crate::ide_plugin_runtime::dispatch_plugins_for_hook(
                    &chat_dir,
                    &wb.ide_plugin_manifests,
                    &wb.prefs.ide_disabled_plugins,
                    &req,
                );
                assert!(!logs.is_empty());
                if logs[0].ok {
                    assert!(
                        resps
                            .iter()
                            .any(|r| r.diagnostics.iter().any(|d| d.message.contains("FIXME"))),
                        "Programmable plugin script must return structured FIXME diagnostic"
                    );
                }
                let comp_req = crate::ide_plugin_runtime::PluginHookRequest {
                    hook: "completions".into(),
                    workspace: ws.display().to_string(),
                    file: Some("src/calc.rs".into()),
                    content: Some("kpl".into()),
                    prefix: Some("kpl".into()),
                    line: Some(0),
                };
                let (comp_resps, comp_logs) = crate::ide_plugin_runtime::dispatch_plugins_for_hook(
                    &chat_dir,
                    &wb.ide_plugin_manifests,
                    &wb.prefs.ide_disabled_plugins,
                    &comp_req,
                );
                if comp_logs.first().is_some_and(|l| l.ok) {
                    assert!(
                        comp_resps
                            .iter()
                            .any(|r| r.completions.iter().any(|c| c.label == "kplugin_live_helper")),
                        "Programmable plugin script must return live IntelliSense completions"
                    );
                }
                wb.plugin_runtime_logs = logs;
            });
        });

        // Render real GPUI frames across Merge Conflict view, Commit Graph, Database Explorer,
        // Profiler Memory Snapshot Diff, Change Signature Modal, and Plugins Runtime Log!
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_ide_git_view(cx);
                wb.git_sub_mode = crate::workbench::GitSubMode::Graph;
                wb.focus_ide_tool_window(IdeToolWindowId::Database, window, cx);
            });
        });
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_ide_file_view(cx);
                wb.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
                wb.toggle_ide_plugins_panel(cx);
            });
        });
        window.run_until_parked();
    }

    #[::core::prelude::v1::test]
    fn kde_zero_rough_edges_audit_e2e() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws_a = root.join("audit_ws_a");
        let ws_b = root.join("audit_ws_b");
        let chat_dir = root.join("chats");
        std::fs::create_dir_all(ws_a.join("src")).unwrap();
        std::fs::create_dir_all(&ws_b).unwrap();
        std::fs::create_dir_all(&chat_dir).unwrap();

        let src_main = "\
/// Documented record with derive.
#[derive(Debug, Clone)]
pub struct Ledger {
    pub balance: f64,
}

impl Ledger {
    pub fn label(&self) -> &'static str {
        \"}\"
    }
}

pub fn compute(a: i32, b: i32) -> i32 {
    a + b
}

pub fn demo() -> i32 {
    // compute(1, 2) in comment must stay intact
    let note = \"compute(1, 2) in string must stay intact\";
    let total = compute(10, 20);
    total + note.len() as i32
}
";
        let conflict_src = "\
fn merge_me() -> i32 {
<<<<<<< HEAD
    let x = 1;
=======
    let x = 2;
>>>>>>> incoming
    x
}
";
        std::fs::write(ws_a.join("src/main.rs"), src_main).unwrap();
        std::fs::write(ws_a.join("src/conflict.rs"), conflict_src).unwrap();
        std::fs::write(
            ws_a.join("lcov.info"),
            format!("SF:{}\nDA:13,4\nDA:14,0\nend_of_record\n", ws_a.join("src/main.rs").display()),
        )
        .unwrap();

        let config = WorkbenchConfig {
            workspace_dir: ws_a.clone(),
            docs_dir: root.join("docs"),
            chat_dir: chat_dir.clone(),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        let f_main = PathBuf::from("src/main.rs");
        let f_conflict = PathBuf::from("src/conflict.rs");
        let make_preview = |path: &PathBuf, text: &str| {
            let mut p = workspace_preview(&ws_a, path.clone(), text.into(), false);
            p.editable = true;
            p
        };

        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.workspace_index =
                    std::sync::Arc::new(crate::ide_index::WorkspaceIndex::build(&ws_a, 1));
                for (path, text) in [(&f_main, src_main), (&f_conflict, conflict_src)] {
                    wb.open_workspace_code_tab(path.clone(), cx);
                    wb.workspace_file_loaded(
                        path,
                        make_preview(path, text),
                        wb.desktop_mode,
                        window,
                        cx,
                    );
                }

                // 1. Tree-sitter AST Smart Expand & Shrink Selection on live GPUI EditorState.
                wb.open_workspace_code_tab(f_main.clone(), cx);
                let ed = wb.source_editor(&f_main).unwrap();
                let call_line = src_main
                    .lines()
                    .position(|l| l.contains("let total = compute(10, 20);"))
                    .unwrap() as u32;
                let call_col = src_main
                    .lines()
                    .nth(call_line as usize)
                    .unwrap()
                    .find("compute")
                    .unwrap() as u32;
                ed.update(cx, |e, cx| {
                    e.set_cursor_position(
                        gpui_kit::component::input::Position::new(call_line, call_col + 2),
                        window,
                        cx,
                    );
                });
                assert!(wb.ast_expand_active_selection(cx));
                let s1 = ed.read_with(cx, |e, _| e.value().to_string()[e.selected_range()].to_string());
                assert_eq!(s1, "compute");
                assert!(wb.ast_expand_active_selection(cx));
                let s2 = ed.read_with(cx, |e, _| e.value().to_string()[e.selected_range()].to_string());
                assert_eq!(s2, "compute(10, 20)");
                assert!(wb.ast_expand_active_selection(cx));
                let s3 = ed.read_with(cx, |e, _| e.value().to_string()[e.selected_range()].to_string());
                assert_eq!(s3, "let total = compute(10, 20);");
                // Shrink walks back cleanly step-by-step.
                assert!(wb.ast_shrink_active_selection(cx));
                let b2 = ed.read_with(cx, |e, _| e.value().to_string()[e.selected_range()].to_string());
                assert_eq!(b2, "compute(10, 20)");
                assert!(wb.ast_shrink_active_selection(cx));
                let b1 = ed.read_with(cx, |e, _| e.value().to_string()[e.selected_range()].to_string());
                assert_eq!(b1, "compute");

                // 2. AST-safe Change Signature leaves comment & string untouched while swapping call args.
                let fn_line = src_main
                    .lines()
                    .position(|l| l.starts_with("pub fn compute("))
                    .unwrap() as u32;
                ed.update(cx, |e, cx| {
                    e.set_cursor_position(gpui_kit::component::input::Position::new(fn_line, 8), window, cx);
                });
                wb.open_change_signature_modal(window, cx);
                assert!(wb.change_sig_open);
                wb.change_sig_name_input
                    .as_ref()
                    .unwrap()
                    .update(cx, |e, cx| e.set_value("add_nums", window, cx));
                wb.change_sig_params_input
                    .as_ref()
                    .unwrap()
                    .update(cx, |e, cx| e.set_value("b: i32, a: i32", window, cx));
                wb.apply_change_signature_modal(window, cx);
                let after_sig = ed.read(cx).value().to_string();
                assert!(after_sig.contains("// compute(1, 2) in comment must stay intact"));
                assert!(after_sig.contains("\"compute(1, 2) in string must stay intact\""));
                assert!(after_sig.contains("let total = add_nums(20, 10);"));

                // 3. AST-safe Move Type preserves doc comments, #[derive], and braces inside strings.
                let ledger_line = after_sig
                    .lines()
                    .position(|l| l.contains("pub struct Ledger"))
                    .unwrap() as u32;
                ed.update(cx, |e, cx| {
                    e.set_cursor_position(gpui_kit::component::input::Position::new(ledger_line, 4), window, cx);
                });
                wb.ide_move_type_to_file(window, cx);
                let ledger_file = std::fs::read_to_string(ws_a.join("src/ledger.rs")).unwrap();
                assert!(ledger_file.contains("/// Documented record with derive."));
                assert!(ledger_file.contains("#[derive(Debug, Clone)]"));
                assert!(ledger_file.contains("impl Ledger"));

                // 4. Multi-cursor count & Escape collapse.
                ed.update(cx, |e, cx| {
                    e.set_cursor_position(gpui_kit::component::input::Position::new(0, 0), window, cx);
                });
                wb.add_cursor_vertical(false, cx);
                assert!(wb.active_source_cursor_count() >= 2);
                assert!(wb.collapse_multi_cursors_active_source(cx));
                assert_eq!(wb.active_source_cursor_count(), 1);
                assert!(!wb.collapse_multi_cursors_active_source(cx));

                // 5. Cached 3-Way Merge Conflicts + Collapse toggle + Auto-sync on edit.
                wb.open_workspace_code_tab(f_conflict.clone(), cx);
                assert_eq!(wb.source_conflict_hunks(&f_conflict).len(), 1);
                assert!(!wb.source_conflict_banner_collapsed(&f_conflict));
                wb.toggle_source_conflict_banner(&f_conflict, cx);
                assert!(wb.source_conflict_banner_collapsed(&f_conflict));
                wb.toggle_source_conflict_banner(&f_conflict, cx);
                assert!(!wb.source_conflict_banner_collapsed(&f_conflict));
                assert!(wb.resolve_merge_conflict_in_editor(
                    &f_conflict,
                    Some(0),
                    crate::ide_git_merge::MergeChoice::Incoming,
                    window,
                    cx,
                ));
                assert!(
                    wb.source_conflict_hunks(&f_conflict).is_empty(),
                    "Resolving last hunk must automatically clear cached conflict_hunks"
                );

                // 6. Status bar live indicators (Hot Reload + Live Test) & Database connection URL.
                wb.toggle_hot_reload(cx);
                wb.toggle_live_unit_testing(cx);
                wb.refresh_workspace_coverage(cx);
                wb.connect_database_url("postgres://localhost/demo".into(), cx);
                assert_eq!(
                    wb.database.active_conn_url.as_deref(),
                    Some("postgres://localhost/demo")
                );

                // 7. LSP crash auto-restart state machine: clean manual stop does NOT increment retries.
                wb.on_language(
                    crate::ide_language::LanguageEvent::Stopped {
                        workspace: ws_a.clone(),
                        language: crate::ide_language::Language::Rust,
                        error: None,
                    },
                    cx,
                );
                assert!(wb.lsp_restart_attempts.is_empty());
            });
        });
        window.run_until_parked();

        // 8. Focus & render EVERY SINGLE ONE of the 13 IdeToolWindowId panels across docks with zero panics!
        for tool in IdeToolWindowId::ALL {
            window.update(|window, cx| {
                view.update(cx, |wb, cx| {
                    wb.focus_ide_tool_window(tool, window, cx);
                });
            });
            window.run_until_parked();
        }

        // 9. Workspace switch cleanly isolates & resets coverage, commit graph, database, and modals.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.change_sig_open = true;
                wb.open_ide_folder(ws_b.clone(), window, cx);
                assert!(!wb.change_sig_open);
                assert!(wb.coverage_report.is_none());
                assert!(wb.commit_graph.is_empty());
                assert!(wb.commit_graph_workspace.is_none());
                assert!(wb.database.discovered_dbs.is_empty());
                assert!(wb.database.last_result.is_none());
            });
        });
        window.run_until_parked();
    }

    #[::core::prelude::v1::test]
    fn kde_three_hard_ceilings_and_polish_e2e() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let ws = root.join("ceilings_ws");
        let ws_other = root.join("other_ws");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(ws.join("ui")).unwrap();
        std::fs::create_dir_all(ws.join("shaders")).unwrap();
        std::fs::create_dir_all(&ws_other).unwrap();

        let rust_src = "\
use std::collections::BTreeMap;
use std::path::PathBuf;

macro_rules! double_it {
    ($v:expr) => { ($v) * 2 };
}

pub fn run_calc(x: i32) -> i32 {
    let val = double_it!(x);
    val + 1
}
";
        let html_src = r##"<section id="hero" class="card" style="background: #1e293b; padding: 14px">
  <h1 id="title">Kwork IDE</h1>
  <button id="go">Launch</button>
</section>"##;
        let wgsl_src = "\
struct FrameUniforms {
    mvp: mat4x4<f32>,
    time: f32,
    sun_dir: vec3<f32>,
    tint: vec4<f32>,
};
@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.25, 0.55, 0.95, 1.0);
}
";
        std::fs::write(ws.join("src/macros.rs"), rust_src).unwrap();
        std::fs::write(ws.join("ui/card.html"), html_src).unwrap();
        std::fs::write(ws.join("shaders/pbr.wgsl"), wgsl_src).unwrap();

        let chat_dir = root.join("chat_data");
        std::fs::create_dir_all(&chat_dir).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: ws.clone(),
            docs_dir: root.join("docs"),
            chat_dir: chat_dir.clone(),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        let f_rs = PathBuf::from("src/macros.rs");
        let f_html = PathBuf::from("ui/card.html");
        let f_wgsl = PathBuf::from("shaders/pbr.wgsl");
        let make_preview = |path: &PathBuf, text: &str| {
            let mut p = workspace_preview(&ws, path.clone(), text.into(), false);
            p.editable = true;
            p
        };

        // ── CEILING 1: LSP Health Badge + Compiler-First Refactor Fallback + Macro Expansion Inspector ──
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.open_workspace_code_tab(f_rs.clone(), cx);
                wb.workspace_file_loaded(
                    &f_rs,
                    make_preview(&f_rs, rust_src),
                    wb.desktop_mode,
                    window,
                    cx,
                );
                // Status bar LSP health badge detects Rust cleanly
                let lsp_status = wb.active_source_lsp_status();
                assert!(lsp_status.is_some());
                assert_eq!(lsp_status.unwrap().0, crate::ide_language::Language::Rust);

                // Macro Expansion Inspector opens modal cleanly (AST fallback when rust-analyzer offline)
                use gpui_kit::component::input::RopeExt as _;
                let ed = wb.source_editor(&f_rs).unwrap();
                let macro_pos = rust_src.find("double_it!").unwrap();
                ed.update(cx, |e, cx| {
                    let p = e.text().offset_to_position(macro_pos);
                    e.set_cursor_position(p, window, cx);
                });
                wb.expand_macro_active_source(window, cx);
                assert!(
                    wb.macro_expansion_modal.is_some(),
                    "Macro expansion modal should open"
                );
            });
        });
        window.run_until_parked();

        // Dismiss Macro Expansion Modal & verify Organize Imports fallback works cleanly
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.macro_expansion_modal = None;
                wb.ide_organize_imports(window, cx);
            });
        });
        window.run_until_parked();

        // ── CEILING 2: Profiler Object/Type Heap Diff + Leaks + Debug Edit & Continue / .NET Hot Reload ──
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.profiler.active_tab = crate::workbench::profiler::ProfilerTab::MemorySnapshots;
                wb.profiler.memory_snapshots = vec![
                    crate::workbench::profiler::MemorySnapshot {
                        id: 1,
                        label: "Base".into(),
                        total_rss_mb: 48.0,
                        total_dirty_mb: 24.0,
                        regions: vec![crate::workbench::profiler::MemoryRegionStat {
                            region: "MALLOC_LARGE".into(),
                            resident_mb: 24.0,
                            dirty_mb: 24.0,
                            region_count: 6,
                        }],
                        objects: vec![crate::workbench::profiler::HeapObjectStat {
                            class_name: "BufferNode".into(),
                            count: 100,
                            bytes: 16_000,
                            avg_bytes: 160.0,
                        }],
                    },
                    crate::workbench::profiler::MemorySnapshot {
                        id: 2,
                        label: "After".into(),
                        total_rss_mb: 72.0,
                        total_dirty_mb: 48.0,
                        regions: vec![crate::workbench::profiler::MemoryRegionStat {
                            region: "MALLOC_LARGE".into(),
                            resident_mb: 48.0,
                            dirty_mb: 48.0,
                            region_count: 14,
                        }],
                        objects: vec![crate::workbench::profiler::HeapObjectStat {
                            class_name: "BufferNode".into(),
                            count: 350,
                            bytes: 56_000,
                            avg_bytes: 160.0,
                        }],
                    },
                ];
                wb.profiler.leaks_summary = Some("1 leaks for 128 total leaked bytes.".into());
                wb.profiler.leaks = vec![crate::workbench::profiler::LeakFinding {
                    address: "0x60000100".into(),
                    bytes: 128,
                    kind: "BufferNode".into(),
                    stack_hint: "Call stack: render -> allocate_buffer".into(),
                }];
                let odiff = crate::workbench::profiler::compute_heap_object_diff(
                    &wb.profiler.memory_snapshots[0],
                    &wb.profiler.memory_snapshots[1],
                );
                assert_eq!(odiff.len(), 1);
                assert_eq!(odiff[0].delta_count, 250);
                wb.focus_ide_tool_window(IdeToolWindowId::Profiler, window, cx);
            });
        });
        window.run_until_parked();

        // ── CEILING 3A: Visual UI Designer (HTML two-way edit) + WGSL Shader Inspector ──
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_workspace_code_tab(f_html.clone(), cx);
                wb.workspace_file_loaded(
                    &f_html,
                    make_preview(&f_html, html_src),
                    wb.desktop_mode,
                    window,
                    cx,
                );
                wb.focus_ide_tool_window(IdeToolWindowId::VisualDesigner, window, cx);
                wb.sync_visual_designer_cache(cx);
                let doc = wb.visual_designer.ui_doc.as_ref().expect("HTML parsed");
                assert_eq!(doc.total_nodes, 3);
                let h1_id = doc.roots[0].children[0].id;
                let hero_id = doc.roots[0].id;

                // Two-way Property Inspector edits write straight back into EditorState!
                assert!(wb.visual_designer_apply_property_direct(
                    h1_id,
                    "text",
                    "Kwork Studio 0.1.4",
                    window,
                    cx,
                ));
                assert!(wb.visual_designer_apply_property_direct(
                    hero_id,
                    "background",
                    "#2563eb",
                    window,
                    cx,
                ));
                let updated_html = wb.source_editor(&f_html).unwrap().read(cx).value().to_string();
                assert!(updated_html.contains("Kwork Studio 0.1.4"));
                assert!(updated_html.contains("background: #2563eb"));
            });
        });
        window.run_until_parked();

        // Switch to WGSL Shader -> Visual Designer automatically becomes Shader Inspector!
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_workspace_code_tab(f_wgsl.clone(), cx);
                wb.workspace_file_loaded(
                    &f_wgsl,
                    make_preview(&f_wgsl, wgsl_src),
                    wb.desktop_mode,
                    window,
                    cx,
                );
                wb.sync_visual_designer_cache(cx);
                let shader = wb.visual_designer.shader_info.as_ref().expect("WGSL parsed");
                assert_eq!(shader.structs.len(), 1);
                assert_eq!(shader.structs[0].total_size, 112);
                assert_eq!(shader.preview_colors.len(), 1);
            });
        });
        window.run_until_parked();

        // ── CEILING 3B: Persistent Long-Lived JSON-RPC Plugin Host ──
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.create_persistent_plugin_and_reload(cx);
                assert!(
                    wb.ide_plugin_manifests
                        .iter()
                        .any(|m| m.mode.as_deref() == Some("persistent"))
                );
                wb.focus_ide_tool_window(IdeToolWindowId::Plugins, window, cx);
            });
        });
        window.run_until_parked();

        // ── FULL 14-PANEL × 2-THEME (Dark + Light) RENDER AUDIT ──
        for theme_id in ["atom_one_dark", "github_light"] {
            window.update(|_, cx| {
                view.update(cx, |wb, cx| {
                    wb.select_ide_theme_plugin(theme_id.into(), cx);
                });
            });
            window.run_until_parked();
            assert_eq!(IdeToolWindowId::ALL.len(), 14);
            for tool in IdeToolWindowId::ALL {
                window.update(|window, cx| {
                    view.update(cx, |wb, cx| {
                        wb.focus_ide_tool_window(tool, window, cx);
                    });
                });
                window.run_until_parked();
            }
        }

        // Workspace switch cleanly resets Macro Expansion modal & Visual Designer cache
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.macro_expansion_modal = Some(("m!".into(), "expanded".into()));
                wb.open_ide_folder(ws_other.clone(), window, cx);
                assert!(wb.macro_expansion_modal.is_none());
                assert!(wb.visual_designer.ui_doc.is_none());
                assert!(wb.visual_designer.shader_info.is_none());
                wb.reload_ide_plugins(cx);
            });
        });
        window.run_until_parked();
    }

    #[::core::prelude::v1::test]
    fn kde_bugfix_regression_suite_overlays_inputs_minimap_designer_and_docks() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("kde_regression_ws");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        let rs_src = r#####"
pub const REAL_TOKEN: i32 = 1;
pub struct AlphaWidget;
pub fn beta_helper() -> i32 { REAL_TOKEN }
const EMBEDDED_JS: &str = r#"const x2 = Math.min(vw, r.right);"#;
"#####;
        std::fs::write(ws.join("src/lib.rs"), rs_src).unwrap();
        let svg_src = "<svg><line x1=\"0\" x2=\"10\" y1=\"0\" y2=\"10\"/></svg>\n";
        std::fs::write(ws.join("icon.svg"), svg_src).unwrap();
        let html_src = "<div class=\"card\"><h1>Hello KDE</h1></div>\n";
        std::fs::write(ws.join("ui.html"), html_src).unwrap();
        let mut long_src = String::with_capacity(5000 * 24);
        for i in 0..5000 {
            long_src.push_str(&format!("let line_{i} = {i};\n"));
        }
        std::fs::write(ws.join("src/long.rs"), &long_src).unwrap();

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

        // 1. Open SVG + Workspace Symbols modal (Cmd+T): verify modal state, combobox nav, and no raw-string leakage
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.prefs.ide_auto_start_lsp = false;
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.workspace_index =
                    std::sync::Arc::new(crate::ide_index::WorkspaceIndex::build(&ws, 1));
                let mut preview =
                    workspace_preview(&ws, PathBuf::from("icon.svg"), svg_src.into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(Path::new("icon.svg"), preview, wb.desktop_mode, window, cx);
                wb.open_workspace_symbols_modal(window, cx);
                assert!(wb.any_ide_modal_open());
                assert!(wb.workspace_index.search_symbols("x2", 10).is_empty());
            });
        });
        window.run_until_parked();
        window.simulate_keystrokes("down up escape");
        window.run_until_parked();
        window.update(|_, cx| {
            view.update(cx, |wb, _| {
                assert!(
                    !wb.workspace_symbol_modal_open,
                    "Escape must dismiss Workspace Symbols modal"
                );
            });
        });

        // 2. Render 5,000-line file scrolled near EOF with Minimap enabled — must NOT panic in f32::clamp!
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_workspace_code_tab(PathBuf::from("src/long.rs"), cx);
                let mut preview =
                    workspace_preview(&ws, PathBuf::from("src/long.rs"), long_src.clone(), false);
                preview.editable = true;
                wb.workspace_file_loaded(
                    Path::new("src/long.rs"),
                    preview,
                    wb.desktop_mode,
                    window,
                    cx,
                );
                wb.prefs.ide_minimap = true;
                wb.open_source_at(
                    SourceLocation {
                        path: PathBuf::from("src/long.rs"),
                        line: 4995,
                        column: 0,
                        utf16_column: false,
                    },
                    window,
                    cx,
                );
            });
        });
        window.run_until_parked();

        // 3. Visual Designer edit must use replace_all -> marks source dirty = true (not silently clean!)
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_workspace_code_tab(PathBuf::from("ui.html"), cx);
                let mut preview =
                    workspace_preview(&ws, PathBuf::from("ui.html"), html_src.into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(Path::new("ui.html"), preview, wb.desktop_mode, window, cx);
                wb.focus_ide_tool_window(IdeToolWindowId::VisualDesigner, window, cx);
                wb.sync_visual_designer_cache(cx);
                let h1_id = wb
                    .visual_designer
                    .ui_doc
                    .as_ref()
                    .and_then(|d| d.flatten().into_iter().find(|(_, el)| el.tag == "h1").map(|(_, el)| el.id))
                    .expect("h1 node present in Visual Designer");
                assert!(wb.visual_designer_apply_property_direct(
                    h1_id,
                    "text",
                    "Updated Title",
                    window,
                    cx
                ));
            });
        });
        window.run_until_parked();
        window.update(|_window, cx| {
            view.update(cx, |wb, cx| {
                assert!(
                    wb.source_is_dirty(Path::new("ui.html")),
                    "Visual Designer property edit must mark the source file dirty"
                );
                assert!(
                    wb.source_editor(Path::new("ui.html"))
                        .unwrap()
                        .read(cx)
                        .value()
                        .contains("Updated Title"),
                    "Visual Designer property edit must write back to the editor buffer"
                );
            });
        });

        // 4. Status bar selection length counts Unicode scalar chars (not UTF-8 bytes)
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_workspace_code_tab(PathBuf::from("utf8.txt"), cx);
                let mut preview =
                    workspace_preview(&ws, PathBuf::from("utf8.txt"), "你好世界".into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(
                    Path::new("utf8.txt"),
                    preview,
                    wb.desktop_mode,
                    window,
                    cx,
                );
                let ed = wb.source_editor(Path::new("utf8.txt")).unwrap();
                ed.update(cx, |state, cx| {
                    state.set_selected_range(0.."你好".len(), cx);
                });
                assert_eq!(
                    wb.active_source_selection_len(cx),
                    2,
                    "Selecting '你好' (6 UTF-8 bytes) must report 2 characters, not 6"
                );
            });
        });

        // 5. Switching Bottom Dock from Profiler to Problems / Tests / Debug / Output always clears bottom_extra_panel
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.activate_bottom_tool_window(IdeToolWindowId::Profiler, cx);
                assert_eq!(wb.ide_surface.bottom_extra_panel, Some(IdeToolWindowId::Profiler));
                wb.open_ide_problems(cx);
                assert_eq!(wb.ide_surface.bottom_extra_panel, None);

                wb.activate_bottom_tool_window(IdeToolWindowId::Profiler, cx);
                wb.open_test_explorer(window, cx);
                assert_eq!(wb.ide_surface.bottom_extra_panel, None);

                wb.activate_bottom_tool_window(IdeToolWindowId::Profiler, cx);
                wb.show_ide_debugger(cx);
                assert_eq!(wb.ide_surface.bottom_extra_panel, None);

                wb.activate_bottom_tool_window(IdeToolWindowId::Profiler, cx);
                wb.show_build_terminal(cx);
                assert_eq!(wb.ide_surface.bottom_extra_panel, None);
            });
        });
        window.run_until_parked();
    }
}
