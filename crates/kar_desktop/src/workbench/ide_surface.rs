//! Local development mode inside the Kwork window.

use std::path::{Path, PathBuf};

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::{ProIcon, pro_icon};

use super::{KarWorkbench, MainStageView, Menu, RightPaneSurface};
use crate::{
    ide_files::EntryKind,
    ide_navigation::NavigationMode,
    kar_bridge::KarCommand,
    prefs::DesktopMode,
    pty_terminal::InteractivePtySession,
    ui_motion::{
        MenuPlacement, Tactile, icon_button_sm, menu_check, menu_host, menu_icon_item,
        primary_button_sm, render_toast, soft_button_sm,
    },
    ui_primitives::{FS_META, StudioPalette, macos_traffic_pad, titlebar_row, ui_font},
};

struct ConversationSurface {
    workspace: PathBuf,
    stage: MainStageView,
    dock: RightPaneSurface,
    terminal_open: bool,
}

#[derive(Default)]
pub(super) struct IdeSurface {
    conversation: Option<ConversationSurface>,
    pub(super) active_file: Option<PathBuf>,
    pub(super) restoring_tabs: Vec<PathBuf>,
    pub(super) show_changes: bool,
    pub(super) sidebar_hidden: bool,
    pub(super) search: super::search::WorkspaceSearch,
    pub(super) navigation: super::navigation::CodeNavigation,
    pub(super) rename: super::refactor::SymbolRename,
    pub(super) problems: super::problems::Problems,
    pub(super) formatting: Option<Task<()>>,
    pub(super) explorer: super::file_explorer::IdeFileExplorer,
    pub(super) pending_entry_rename: Option<(PathBuf, PathBuf)>,
    inactive_pty: Option<std::sync::Arc<InteractivePtySession>>,
    pub(super) inactive_task_reveal: bool,
}

impl KarWorkbench {
    pub(crate) fn ide_active(&self) -> bool {
        self.desktop_mode == DesktopMode::Ide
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
        self.close_all_overlays(cx);
        self.close_command_palette(window, cx);
        self.close_launch_profiles();
        self.ide_surface.rename.reset();
        self.ide_surface.formatting = None;
        self.ide_surface.explorer.form = None;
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
            self.ide_surface.active_file = None;
            self.ide_surface.show_changes = false;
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
        self.ide_surface.sidebar_hidden = false;
        self.ide_surface.show_changes = false;
        self.refresh_ide_files(cx);
        cx.notify();
    }

    pub(super) fn open_ide_git_view(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.search.hide();
        self.ide_surface.navigation.hide();
        self.ide_surface.show_changes = true;
        self.git_sub_mode = super::GitSubMode::Changes;
        self.refresh_ide_files(cx);
        cx.notify();
    }

    pub(super) fn show_ide_terminal(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.problems.visible = false;
        self.hide_test_explorer();
        self.show_terminal_instead_of_debugger();
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(crate) fn render_desktop_mode_switch(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const MODES: [(DesktopMode, &str, ProIcon); 2] = [
            (DesktopMode::Kwork, "Kwork", ProIcon::Thread),
            (DesktopMode::Ide, "IDE", ProIcon::Code),
        ];

        let menu = Menu::DesktopModePicker;
        let open = self.open_menu == Some(menu);
        let current = usize::from(self.ide_active());
        let label = MODES[current].1;
        let loc = self.ui_locale;
        let focus = window
            .use_keyed_state("desktop-mode-picker-focus", cx, |_, cx| cx.focus_handle().tab_stop(true))
            .read(cx)
            .clone();
        let cursor = window.use_keyed_state("desktop-mode-picker-selection", cx, |_, _| 0usize);
        let selection = cursor.clone();
        let trigger = Tactile::ghost("desktop-mode-picker", s)
            .h(px(28.))
            .px(px(6.))
            .gap(px(4.))
            .lit(open)
            .expanded(open)
            .track_focus(&focus)
            .aria(format!("{} · {label}", loc.pick("切换工作模式", "Switch workspace mode")))
            .text_size(s.font_size(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .ink(s.ink, s.ink)
            .child(label)
            .child(pro_icon(ProIcon::ChevronDown, 11., s.muted))
            .on_press(cx, move |this, window, cx| {
                focus.focus(window, cx);
                selection.update(cx, |index, _| *index = usize::from(this.ide_active()));
                this.toggle_menu(menu, cx);
            });
        let highlighted = *cursor.read(cx);
        let rows = MODES.into_iter().enumerate().map(|(index, (mode, label, icon))| {
            div()
                .debug_selector(move || format!("desktop-switch-to-{label}"))
                .child(
                    menu_icon_item(("desktop-mode-option", index), icon, label, s)
                        .lit(index == highlighted)
                        .when(index == current, |row| row.child(menu_check(s)))
                        .on_press(cx, move |this, window, cx| {
                            this.close_menu(cx);
                            this.set_desktop_mode(mode, window, cx);
                        }),
                )
                .into_any_element()
        }).collect();
        menu_host(trigger, self.render_menu(menu, MenuPlacement::BelowStart, 144., rows, s, cx))
            .debug_selector(|| "desktop-mode-switch".into())
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let key = event.keystroke.key.as_str();
                if this.open_menu != Some(menu) {
                    if !matches!(key, "up" | "down") {
                        return;
                    }
                    cursor.update(cx, |index, _| *index = usize::from(this.ide_active()));
                    this.toggle_menu(menu, cx);
                } else {
                    match key {
                        "escape" => this.close_menu(cx),
                        "enter" | "space" => {
                            let mode = MODES[*cursor.read(cx)].0;
                            this.close_menu(cx);
                            this.set_desktop_mode(mode, window, cx);
                        }
                        "up" | "down" | "home" | "end" => {
                            cursor.update(cx, |index, _| {
                                *index = match key {
                                    "home" => 0,
                                    "end" => MODES.len() - 1,
                                    "up" => (*index + MODES.len() - 1) % MODES.len(),
                                    _ => (*index + 1) % MODES.len(),
                                };
                            });
                            cx.notify();
                        }
                        _ => return,
                    }
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
    }

    pub(super) fn handle_ide_keyboard(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.command_palette_open {
            return false;
        }
        match (key, shift) {
            ("k" | "p", false) => self.toggle_command_palette(window, cx),
            ("n", false) => self.open_ide_create_entry(EntryKind::File, window, cx),
            ("f", true) => self.open_ide_search(window, cx),
            ("m", true) => self.open_ide_problems(cx),
            ("o", false) => self.pick_ide_folder(window, cx),
            ("s", false) => {
                if let Some(source) = self.active_source_path() {
                    self.save_workspace_source(&source, cx);
                }
            }
            ("s", true) => self.save_all_workspace_sources(cx),
            ("w", false) => {
                if let RightPaneSurface::CodeFile(path) = self.right_surface.clone() {
                    self.request_ide_close_tab(&path, window, cx);
                }
            }
            ("j", false) | ("t", true) => self.toggle_bottom_terminal(cx),
            (",", false) => self.toggle_settings(crate::ui_settings::SettingsTab::General, cx),
            _ => return false,
        }
        true
    }

    fn request_ide_close_tab(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.close_workspace_code_tab(path, window, cx);
    }

    pub(super) fn render_ide_surface(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let width = f32::from(window.viewport_size().width);
        let height = f32::from(window.viewport_size().height);
        let compact = width < 720.;
        let workspace = self.effective_workspace_dir();
        let problems = self.ide_problems(cx);
        let project = workspace
            .file_name()
            .unwrap_or(workspace.as_os_str())
            .to_string_lossy()
            .into_owned();
        let valid = workspace.is_dir();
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
        let explorer_w = if compact {
            (width * 0.34).clamp(130., 194.)
        } else {
            242.
        };
        let body = if self.ide_surface.show_changes {
            self.render_git_workbench_body(
                width - if nav_visible { explorer_w + 44. } else { 44. },
                s,
                window,
                cx,
            )
        } else if let Some(path) = &editor_file {
            self.render_workspace_code_tab_body(
                path,
                width - if nav_visible { explorer_w + 44. } else { 44. },
                s,
                window,
                cx,
            )
        } else {
            self.render_ide_start(valid, &project, s, cx)
        };

        let toolbar = titlebar_row(window)
            .pl(px(macos_traffic_pad(window)))
            .pr(px(12.))
            .gap(px(9.))
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.tray)
            .child(self.render_desktop_mode_switch(s, window, cx))
            .child(div().w(px(1.)).h(px(18.)).flex_none().bg(s.line_soft))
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
                    .h(px(27.))
                    .px(px(8.))
                    .gap(px(7.))
                    .max_w(px(240.))
                    .aria(loc.pick("打开本地文件夹", "Open local folder"))
                    .child(pro_icon(ProIcon::Folder, 14., s.muted))
                    .child(div().min_w_0().truncate().child(project.clone()))
                    .child(pro_icon(ProIcon::ChevronDown, 11., s.muted))
                    .on_press(cx, |this, window, cx| this.pick_ide_folder(window, cx))
                    .into_any_element()
            })
            .child(div().flex_1().min_w_0())
            .child(
                icon_button_sm(
                    "ide-command-palette",
                    ProIcon::Search,
                    loc.pick("搜索命令和文件 · ⌘P", "Search commands and files · ⌘P"),
                    s,
                )
                .on_press(cx, |this, window, cx| {
                    this.toggle_command_palette(window, cx)
                }),
            )
            .child({
                let label = loc.pick("启动配置", "Launch profiles");
                if let Some(name) = self.selected_launch_profile_name().filter(|_| !compact) {
                    Tactile::ghost("ide-launch-profiles", s)
                        .h(px(27.))
                        .px(px(8.))
                        .gap(px(5.))
                        .max_w(px(154.))
                        .aria(format!("{label} · {name}"))
                        .tip(label)
                        .child(pro_icon(ProIcon::Sliders, 13., s.muted))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(FS_META))
                                .child(name.to_owned()),
                        )
                        .on_press(cx, |this, window, cx| this.open_launch_profiles(window, cx))
                        .into_any_element()
                } else {
                    icon_button_sm("ide-launch-profiles", ProIcon::Sliders, label, s)
                        .disabled(!valid)
                        .on_press(cx, |this, window, cx| this.open_launch_profiles(window, cx))
                        .into_any_element()
                }
            })
            .child(
                icon_button_sm(
                    "ide-build",
                    ProIcon::Bolt,
                    loc.pick("构建 · F6", "Build · F6"),
                    s,
                )
                .disabled(!valid)
                .on_press(cx, |this, _, cx| this.build_selected_workspace(cx)),
            )
            .child(
                icon_button_sm(
                    "ide-debug",
                    ProIcon::Activity,
                    loc.pick("调试 · F5", "Debug · F5"),
                    s,
                )
                .disabled(!valid)
                .on_press(cx, |this, _, cx| this.debug_or_continue(cx)),
            )
            .child(if compact {
                icon_button_sm("ide-run", ProIcon::Play, loc.pick("运行", "Run"), s)
                    .disabled(!valid)
                    .on_press(cx, |this, _, cx| this.run_ide_project(cx))
                    .into_any_element()
            } else {
                primary_button_sm("ide-run", loc.pick("运行", "Run"), s)
                    .disabled(!valid)
                    .on_press(cx, |this, _, cx| this.run_ide_project(cx))
                    .into_any_element()
            });

        let rail = div()
            .w(px(44.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .py(px(8.))
            .bg(s.tray)
            .border_r_1()
            .border_color(s.line_soft)
            .child(
                icon_button_sm(
                    "ide-activity-files",
                    ProIcon::Folder,
                    loc.pick("项目文件", "Project files"),
                    s,
                )
                .lit(
                    nav_visible
                        && !self.ide_surface.show_changes
                        && !search_visible
                        && !navigation_visible,
                )
                .on_press(cx, |this, _, cx| {
                    if this.ide_surface.show_changes
                        || this.ide_surface.search.visible
                        || this.ide_surface.navigation.mode.is_some()
                    {
                        this.open_ide_file_view(cx);
                    } else {
                        this.ide_surface.sidebar_hidden = !this.ide_surface.sidebar_hidden;
                        cx.notify();
                    }
                }),
            )
            .child(
                icon_button_sm(
                    "ide-activity-search",
                    ProIcon::Search,
                    loc.pick("搜索项目内容", "Search project contents"),
                    s,
                )
                .lit(search_visible)
                .on_press(cx, |this, window, cx| this.open_ide_search(window, cx)),
            )
            .child(
                icon_button_sm(
                    "ide-activity-outline",
                    ProIcon::List,
                    loc.pick("代码导航", "Code navigation"),
                    s,
                )
                .lit(navigation_visible)
                .on_press(cx, |this, _, cx| {
                    this.open_code_navigation(NavigationMode::Outline, cx)
                }),
            )
            .child(
                icon_button_sm(
                    "ide-activity-changes",
                    ProIcon::GitBranch,
                    loc.pick("Git 更改", "Git changes"),
                    s,
                )
                .lit(self.ide_surface.show_changes)
                .on_press(cx, |this, _, cx| {
                    if this.ide_surface.show_changes {
                        this.open_ide_file_view(cx);
                    } else {
                        this.open_ide_git_view(cx);
                    }
                }),
            )
            .child(
                icon_button_sm(
                    "ide-activity-tests",
                    ProIcon::Check,
                    loc.pick("测试资源管理器", "Test Explorer"),
                    s,
                )
                .lit(self.test_explorer_visible() && self.bottom_terminal_open)
                .on_press(cx, |this, window, cx| this.open_test_explorer(window, cx)),
            )
            .child(
                icon_button_sm(
                    "ide-activity-terminal",
                    ProIcon::Terminal,
                    loc.pick("本地终端", "Local terminal"),
                    s,
                )
                .on_press(cx, |this, _, cx| this.show_ide_terminal(cx)),
            )
            .child(div().flex_1())
            .child(
                icon_button_sm(
                    "ide-activity-settings",
                    ProIcon::Settings,
                    loc.pick("设置", "Settings"),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.toggle_settings(crate::ui_settings::SettingsTab::General, cx)
                }),
            );

        let explorer = if search_visible {
            Some(self.render_ide_search(&workspace, explorer_w, s, cx))
        } else if navigation_visible {
            Some(self.render_code_navigation(explorer_w, s, cx))
        } else {
            nav_visible
                .then(|| self.render_ide_explorer(&workspace, &project, valid, explorer_w, s, cx))
        };

        let mut tabs = div()
            .id("ide-editor-tabs")
            .w_full()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(5.))
            .overflow_x_scroll()
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.tray);
        for (index, path) in self.code_tab_order.iter().enumerate() {
            let active = !self.ide_surface.show_changes && editor_file.as_ref() == Some(path);
            let dirty = self.source_is_dirty(path);
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            let (open, close) = (path.clone(), path.clone());
            tabs = tabs.child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(30.))
                    .items_center()
                    .gap(px(1.))
                    .rounded(px(6.))
                    .when(active, |tab| {
                        tab.bg(s.card).border_b_1().border_color(s.primary)
                    })
                    .child(
                        Tactile::ghost(("ide-editor-tab", index), s)
                            .h(px(28.))
                            .px(px(8.))
                            .gap(px(6.))
                            .max_w(px(205.))
                            .aria(path.display().to_string())
                            .child(pro_icon(
                                ProIcon::Code,
                                13.,
                                if active { s.primary } else { s.muted },
                            ))
                            .child(div().truncate().text_size(px(FS_META)).child(name.clone()))
                            .when(dirty, |tab| {
                                tab.child(
                                    div()
                                        .flex_none()
                                        .size(px(5.))
                                        .rounded_full()
                                        .bg(s.pro.amber_ink),
                                )
                            })
                            .on_press(cx, move |this, window, cx| {
                                this.ide_surface.show_changes = false;
                                this.open_workspace_code_tab(open.clone(), cx);
                                this.focus_source_editor(&open, window, cx);
                            }),
                    )
                    .child(
                        icon_button_sm(
                            ("ide-close-tab", index),
                            ProIcon::Close,
                            format!("{} {name}", loc.pick("关闭", "Close")),
                            s,
                        )
                        .on_press(cx, move |this, window, cx| {
                            this.request_ide_close_tab(&close, window, cx)
                        }),
                    ),
            );
        }
        if self.ide_surface.show_changes {
            tabs = tabs.child(
                div()
                    .px(px(9.))
                    .text_size(px(FS_META))
                    .child(loc.pick("Git 更改", "Git changes")),
            );
        }

        let mut main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(
                self.ide_surface.show_changes || !self.code_tab_order.is_empty(),
                |column| column.child(tabs),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(body));
        if self.bottom_terminal_open {
            let drawer = if self.ide_surface.problems.visible {
                self.render_ide_problems(&problems, s, cx)
            } else {
                self.render_bottom_terminal_drawer(s, window, cx)
            };
            let drawer_height = self.bottom_terminal_h.min((height - 124.).max(135.));
            main = main.child(
                div()
                    .h(px(drawer_height))
                    .flex_none()
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(s.line_soft)
                    .child(drawer),
            );
        }
        let status = div()
            .flex_none()
            .h(px(26.))
            .px(px(10.))
            .gap(px(10.))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(s.line_soft)
            .bg(s.tray)
            .text_size(px(FS_META))
            .text_color(s.muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(5.)).rounded_full().bg(s.pro.green_ink))
                    .child(loc.pick("本机", "Local")),
            )
            .when_some(branch, |bar, branch| {
                bar.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(pro_icon(ProIcon::GitBranch, 11., s.muted))
                        .child(branch),
                )
            })
            .child(self.render_problem_status(&problems, s, cx))
            .child(div().flex_1().min_w_0())
            .when_some(
                loading_file.or_else(|| editor_file.map(|path| path.display().to_string())),
                |bar, label| bar.child(div().min_w_0().truncate().child(label)),
            )
            .child(
                icon_button_sm(
                    "ide-toggle-panel",
                    ProIcon::PanelBottom,
                    loc.pick("显示或隐藏底部面板", "Show or hide bottom panel"),
                    s,
                )
                .lit(self.bottom_terminal_open)
                .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx)),
            );

        let palette = self.render_command_palette_modal(s, window, cx);
        let rename = self.render_symbol_rename(width, height, s, cx);
        let create_entry = self.render_ide_create_entry(width, s, cx);
        let file_actions = self.render_ide_file_actions(s, cx);
        let settings = self.render_settings_modal(s, window, cx);
        let toast = render_toast(self.toast.as_ref(), s, window, cx);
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
            .on_key_down(cx.listener(Self::handle_global_key))
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(rail)
                    .children(explorer)
                    .child(main),
            )
            .child(status)
            .when_some(kantor_ui::overlay::menu_shield(window), |root, shield| {
                root.child(shield)
            })
            .child(palette)
            .child(rename)
            .child(create_entry)
            .child(file_actions)
            .child(settings)
            .child(self.branch_dialog.clone())
            .child(self.quick_edit_dialog.clone())
            .child(toast)
            .into_any_element()
    }

    fn render_ide_start(
        &self,
        valid: bool,
        project: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let title = if valid {
            project.to_owned()
        } else {
            loc.pick("打开本地项目", "Open a local project").to_owned()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(36.))
            .px(px(20.))
            .gap(px(16.))
            .child(
                div()
                    .size(px(56.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(16.))
                    .bg(s.soft)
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
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(7.))
                    .when(valid, |row| {
                        row.child(
                            primary_button_sm(
                                "ide-start-find",
                                loc.pick("查找文件   ⌘P", "Find a file   ⌘P"),
                                s,
                            )
                            .on_press(cx, |this, window, cx| {
                                this.toggle_command_palette(window, cx)
                            }),
                        )
                    })
                    .child(
                        soft_button_sm(
                            "ide-start-open",
                            loc.pick("打开文件夹…", "Open folder…"),
                            s,
                        )
                        .on_press(cx, |this, window, cx| this.pick_ide_folder(window, cx)),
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
        let mode_picker = window.debug_bounds("desktop-mode-switch").unwrap();
        window.simulate_click(mode_picker.center(), Modifiers::default());
        window.update(|_, cx| {
            assert_eq!(view.read(cx).open_menu, Some(Menu::DesktopModePicker));
            assert!(!view.read(cx).ide_active());
        });
        let ide_button = window.debug_bounds("desktop-switch-to-IDE").unwrap();
        window.simulate_click(ide_button.center(), Modifiers::default());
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
        let mode_picker = window.debug_bounds("desktop-mode-switch").unwrap();
        window.simulate_click(mode_picker.center(), Modifiers::default());
        window.simulate_keystrokes("home enter");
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
        let mode_picker = window.debug_bounds("desktop-mode-switch").unwrap();
        window.simulate_click(mode_picker.center(), Modifiers::default());
        window.simulate_keystrokes("escape");
        window.update(|_, cx| {
            assert!(view.read(cx).open_menu.is_none());
            assert!(!view.read(cx).ide_active());
        });
        window.simulate_keystrokes("down end enter");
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
}
