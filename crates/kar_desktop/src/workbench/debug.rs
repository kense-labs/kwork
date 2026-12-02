//! Cargo launch targets and local debugging in the workbench drawer.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use gpui::{prelude::*, *};
use gpui_kit::component::input::{GutterDecoration, RopeExt};
use kui::primitives::pro_icons::{ProIcon, pro_icon};
use serde_json::Value;
use uuid::Uuid;

use super::{
    KarWorkbench, MainStageView, SourceLocation, cargo_tasks::workspace_relative, source::SourceKey,
};
use crate::{
    cargo_project::{CargoTarget, preferred_target},
    debugger::{DebugAction, DebugControl, DebugFrame, DebugPause, DebugUpdate, DebugVariable},
    kar_bridge::KarCommand,
    ui_motion::{Tactile, icon_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette, mono_font},
};

#[derive(Clone, Copy)]
enum Launch {
    Run,
    Debug,
}

enum Execution {
    Building {
        id: Uuid,
        workspace: PathBuf,
        target: CargoTarget,
        program: Option<PathBuf>,
        cancelled: bool,
    },
    Adapter {
        id: Uuid,
        workspace: PathBuf,
        control: Option<DebugControl>,
        running: bool,
        stopping: bool,
    },
}

#[derive(Default)]
pub(super) struct DebugWorkbench {
    visible: bool,
    inventory: Option<PathBuf>,
    loading: bool,
    targets: Vec<CargoTarget>,
    selected: BTreeMap<PathBuf, CargoTarget>,
    next: Option<Launch>,
    execution: Option<Execution>,
    breakpoints: BTreeMap<SourceKey, BTreeSet<u32>>,
    verified: BTreeMap<SourceKey, BTreeMap<u32, bool>>,
    paused: Option<DebugPause>,
    children: BTreeMap<i64, Vec<DebugVariable>>,
    output: String,
    message: Option<String>,
}

impl KarWorkbench {
    fn open_debugger(&mut self, cx: &mut Context<Self>) {
        self.debugger.visible = true;
        self.main_stage_view = MainStageView::Conversation;
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(super) fn open_cargo_targets(&mut self, cx: &mut Context<Self>) {
        self.discover_cargo_targets(None, cx);
    }

    pub(super) fn run_cargo_target(&mut self, cx: &mut Context<Self>) {
        self.discover_cargo_targets(Some(Launch::Run), cx);
    }

    pub(super) fn debug_or_continue(&mut self, cx: &mut Context<Self>) {
        match &self.debugger.execution {
            None => self.discover_cargo_targets(Some(Launch::Debug), cx),
            Some(_) => {
                self.open_debugger(cx);
                if self.debugger.paused.is_some() {
                    self.send_debug_action(DebugAction::Continue, cx);
                }
            }
        }
    }

    fn discover_cargo_targets(&mut self, intent: Option<Launch>, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        let loc = self.ui_locale;
        if !root.join("Cargo.toml").is_file() {
            self.notify_warning(
                loc.pick(
                    "当前工作区没有 Cargo.toml。",
                    "This workspace has no Cargo.toml.",
                ),
                cx,
            );
            return;
        }
        self.open_debugger(cx);
        self.debugger.next = intent;
        if self.debugger.loading && self.debugger.inventory.as_ref() == Some(&root) {
            return;
        }
        self.debugger.inventory = Some(root.clone());
        self.debugger.loading = true;
        self.debugger.targets.clear();
        self.debugger.message = None;
        self.bridge
            .send(KarCommand::LoadCargoTargets { workspace: root });
    }

    pub(super) fn cargo_targets_loaded(
        &mut self,
        root: PathBuf,
        result: Result<Vec<CargoTarget>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.debugger.inventory.as_ref() != Some(&root) {
            return;
        }
        self.debugger.loading = false;
        let intent = self.debugger.next.take();
        if root != self.effective_workspace_dir() {
            return;
        }
        let loc = self.ui_locale;
        let targets = match result {
            Ok(targets) => targets,
            Err(error) => {
                self.debugger.message = Some(error);
                cx.notify();
                return;
            }
        };
        let active = self.active_source_path().map(|path| root.join(path));
        let preferred = preferred_target(&targets, active.as_deref());
        if let Some(previous) = self.debugger.selected.get(&root)
            && let Some(current) = targets.iter().find(|target| same_target(previous, target))
        {
            self.debugger.selected.insert(root.clone(), current.clone());
        } else {
            self.debugger.selected.remove(&root);
            if let Some(index) = preferred {
                self.debugger
                    .selected
                    .insert(root.clone(), targets[index].clone());
            }
        }
        self.debugger.targets = targets;
        if self.debugger.targets.is_empty() {
            self.debugger.message = Some(
                loc.pick(
                    "工作区没有可运行的 Cargo 目标。",
                    "The workspace has no executable Cargo targets.",
                )
                .into(),
            );
        } else if let Some(intent) = intent {
            if let Some(target) = self.debugger.selected.get(&root).cloned() {
                self.launch_cargo_target(target, intent, cx);
            } else {
                self.debugger.next = Some(intent);
            }
        }
        cx.notify();
    }

    fn launch_cargo_target(&mut self, target: CargoTarget, intent: Launch, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        if !self.can_start_cargo_task(&root, cx) || self.debugger.execution.is_some() {
            return;
        }
        let verb = match intent {
            Launch::Run => "run",
            Launch::Debug => "build",
        };
        let mut arguments = vec![
            verb.into(),
            "--color".into(),
            "never".into(),
            "--message-format=json".into(),
        ];
        arguments.extend(target.arguments());
        let label = format!(
            "cargo {verb} --package {} {} {}",
            target.package,
            if target.example { "--example" } else { "--bin" },
            target.name
        );
        let id = self.enqueue_terminal_command(label, Some(arguments), cx);
        self.reveal_cargo_task = true;
        self.cargo_task_diagnostics.insert(id, Vec::new());
        self.debugger.next = None;
        match intent {
            Launch::Run => self.debugger.visible = false,
            Launch::Debug => {
                self.debugger.output.clear();
                self.debugger.message = None;
                self.debugger.paused = None;
                self.debugger.verified.clear();
                self.debugger.execution = Some(Execution::Building {
                    id,
                    workspace: root,
                    target,
                    program: None,
                    cancelled: false,
                });
                self.open_debugger(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn debug_artifact(&mut self, id: Uuid, artifact: &Value) {
        let Some(Execution::Building {
            id: building,
            target,
            program,
            ..
        }) = self.debugger.execution.as_mut()
        else {
            return;
        };
        if id == *building
            && artifact["package_id"] == target.package_id
            && artifact["target"]["name"] == target.name
            && let Some(path) = artifact["executable"].as_str()
        {
            *program = Some(path.into());
        }
    }

    pub(super) fn debug_build_finished(
        &mut self,
        id: Uuid,
        exit_code: i32,
        cx: &mut Context<Self>,
    ) {
        if !matches!(&self.debugger.execution, Some(Execution::Building { id: expected, .. }) if *expected == id)
        {
            return;
        }
        let Some(Execution::Building {
            workspace,
            program,
            cancelled,
            ..
        }) = self.debugger.execution.take()
        else {
            return;
        };
        let loc = self.ui_locale;
        if cancelled {
            self.debugger.message = Some(
                loc.pick("已取消调试构建。", "Debug build cancelled.")
                    .into(),
            );
        } else if exit_code != 0 {
            self.debugger.message =
                Some(loc.pick("调试构建失败。", "The debug build failed.").into());
            if workspace == self.effective_workspace_dir() {
                self.debugger.visible = false;
                self.reveal_cargo_task = true;
            }
        } else if let Some(program) = program {
            let breakpoints = self
                .debugger
                .breakpoints
                .iter()
                .filter(|((root, _), _)| root == &workspace)
                .map(|((_, path), lines)| (workspace.join(path), lines.iter().copied().collect()))
                .collect();
            self.debugger.execution = Some(Execution::Adapter {
                id,
                workspace: workspace.clone(),
                control: None,
                running: false,
                stopping: false,
            });
            self.bridge.send(KarCommand::StartDebugger {
                id,
                workspace,
                program,
                breakpoints,
            });
        } else {
            self.debugger.message = Some(
                loc.pick(
                    "Cargo 未返回可调试的可执行文件。",
                    "Cargo did not return a debuggable executable.",
                )
                .into(),
            );
        }
        cx.notify();
    }

    pub(super) fn debugger_connected(&mut self, id: Uuid, handle: DebugControl) {
        if let Some(Execution::Adapter {
            id: current,
            control,
            stopping,
            ..
        }) = self.debugger.execution.as_mut()
            && id == *current
        {
            if *stopping {
                handle.send(DebugAction::Stop);
            }
            *control = Some(handle);
        } else {
            handle.send(DebugAction::Stop);
        }
    }

    fn send_debug_action(&mut self, action: DebugAction, cx: &mut Context<Self>) {
        if let Some(Execution::Adapter {
            control: Some(control),
            stopping: false,
            ..
        }) = &self.debugger.execution
            && !control.send(action)
        {
            self.notify_warning(
                self.ui_locale.pick(
                    "调试器暂时无法接收命令。",
                    "The debugger could not accept the command.",
                ),
                cx,
            );
        }
    }

    fn stop_debugger(&mut self, cx: &mut Context<Self>) {
        match &mut self.debugger.execution {
            Some(Execution::Building { id, cancelled, .. }) => {
                self.bridge
                    .send(KarCommand::KillWorkspaceCommand { id: *id });
                *cancelled = true;
            }
            Some(Execution::Adapter {
                control, stopping, ..
            }) => {
                if control
                    .as_ref()
                    .is_none_or(|control| control.send(DebugAction::Stop))
                {
                    *stopping = true;
                }
            }
            None => {}
        }
        cx.notify();
    }

    pub(super) fn debugger_update(
        &mut self,
        id: Uuid,
        update: DebugUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Execution::Adapter {
            id: current,
            workspace,
            running,
            ..
        }) = self.debugger.execution.as_mut()
        else {
            return;
        };
        if id != *current {
            return;
        }
        let root = workspace.clone();
        match update {
            DebugUpdate::Running => {
                *running = true;
                self.debugger.paused = None;
                self.debugger.children.clear();
            }
            DebugUpdate::Paused(paused) => {
                *running = false;
                self.debugger.children.clear();
                let location = paused
                    .frames
                    .iter()
                    .find(|frame| Some(frame.id) == paused.frame)
                    .and_then(|frame| debugger_location(&root, frame));
                self.debugger.paused = Some(paused);
                if root == self.effective_workspace_dir() {
                    self.open_debugger(cx);
                    if let Some(location) = location {
                        self.open_source_at(location, window, cx);
                    }
                }
            }
            DebugUpdate::Children(reference, items) => {
                self.debugger.children.insert(reference, items);
            }
            DebugUpdate::Breakpoints(path, states) => {
                if let Ok(path) = path.strip_prefix(&root) {
                    let key = (root, path.to_owned());
                    self.debugger
                        .verified
                        .insert(key.clone(), states.into_iter().collect());
                    self.paint_breakpoints(&key, cx);
                }
            }
            DebugUpdate::Output(output) => {
                self.debugger.output.push_str(&output);
                let length = self.debugger.output.len();
                if length > 24_000 {
                    self.debugger
                        .output
                        .drain(..self.debugger.output.ceil_char_boundary(length - 24_000));
                }
            }
            DebugUpdate::Warning(error) => self.debugger.message = Some(error),
            DebugUpdate::Finished(result) => {
                let loc = self.ui_locale;
                self.debugger.execution = None;
                self.debugger.paused = None;
                self.debugger.children.clear();
                self.debugger.message = Some(match result {
                    Ok(Some(exit)) => format!("{} {exit}", loc.pick("进程退出", "Process exited")),
                    Ok(None) => loc.pick("调试已结束。", "Debug session ended.").into(),
                    Err(error) => error,
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_source_breakpoint(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.source_editor(&path) else {
            return;
        };
        let line = editor.read(cx).cursor_position().line + 1;
        let key = (self.panel_workspace.clone(), path);
        let lines = self.debugger.breakpoints.entry(key.clone()).or_default();
        if !lines.remove(&line) {
            lines.insert(line);
        }
        let lines: Vec<_> = lines.iter().copied().collect();
        self.debugger.verified.remove(&key);
        self.paint_breakpoints(&key, cx);
        if let Some(Execution::Adapter { workspace, .. }) = &self.debugger.execution
            && workspace == &key.0
            && !self.source_is_dirty(&key.1)
        {
            self.send_debug_action(
                DebugAction::Breakpoints {
                    path: key.0.join(&key.1),
                    lines,
                },
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn paint_breakpoints(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let Some(document) = self.source_documents.get(key) else {
            return;
        };
        let color = StudioPalette::get(cx).pro.red_ink;
        let editor = document.editor.read(cx);
        let marks = self
            .debugger
            .breakpoints
            .get(key)
            .into_iter()
            .flatten()
            .filter_map(|&line| {
                let row = (line - 1) as usize;
                if row >= editor.text().lines_len() {
                    return None;
                }
                let offset = editor.text().line_start_offset(row);
                let verified = self
                    .debugger
                    .verified
                    .get(key)
                    .and_then(|states| states.get(&line));
                Some(GutterDecoration::new(offset..offset).with_color(
                    if verified == Some(&false) {
                        color.opacity(0.42)
                    } else {
                        color
                    },
                ))
            })
            .collect();
        document.breakpoint_markers.set(marks, cx);
    }

    pub(super) fn track_edited_breakpoints(&mut self, key: &SourceKey, cx: &App) {
        let Some(document) = self.source_documents.get(key) else {
            return;
        };
        let Some(lines) = self.debugger.breakpoints.get_mut(key) else {
            return;
        };
        let editor = document.editor.read(cx);
        *lines = document
            .breakpoint_markers
            .get_ranges(cx)
            .into_iter()
            .map(|range| editor.text().offset_to_position(range.start).line + 1)
            .collect();
        self.debugger.verified.remove(key);
    }

    pub(super) fn handle_debug_key(
        &mut self,
        key: &str,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        match (key, shift) {
            ("f5", false) => self.debug_or_continue(cx),
            ("f5", true) if self.debugger.execution.is_some() => self.stop_debugger(cx),
            ("f9", false) if self.active_source_path().is_some() => {
                self.toggle_source_breakpoint(cx)
            }
            ("f10", false) if self.debugger.paused.is_some() => {
                self.send_debug_action(DebugAction::Next, cx)
            }
            ("f11", false) if self.debugger.paused.is_some() => {
                self.send_debug_action(DebugAction::StepIn, cx)
            }
            ("f11", true) if self.debugger.paused.is_some() => {
                self.send_debug_action(DebugAction::StepOut, cx)
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn debugger_visible(&self) -> bool {
        self.debugger.visible
    }

    pub(super) fn show_terminal_instead_of_debugger(&mut self) {
        self.debugger.visible = false;
    }

    pub(crate) fn render_debugger(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        let loc = self.ui_locale;
        let workspace = self.effective_workspace_dir();
        let idle = self.debugger.execution.is_none();
        let selected = self.debugger.selected.get(&workspace).cloned();
        let visible_targets = self.debugger.inventory.as_ref() == Some(&workspace);
        let status = match &self.debugger.execution {
            Some(Execution::Building {
                cancelled: false, ..
            }) => loc.pick("正在构建调试目标…", "Building debug target…"),
            Some(Execution::Building { .. } | Execution::Adapter { stopping: true, .. }) => {
                loc.pick("正在停止…", "Stopping…")
            }
            Some(Execution::Adapter { running: true, .. }) => loc.pick("正在运行", "Running"),
            Some(Execution::Adapter { .. }) if self.debugger.paused.is_some() => {
                loc.pick("已暂停", "Paused")
            }
            Some(Execution::Adapter { .. }) => loc.pick("正在启动 LLDB…", "Starting LLDB…"),
            None if visible_targets && self.debugger.loading => {
                loc.pick("正在读取 Cargo 目标…", "Loading Cargo targets…")
            }
            None => loc.pick("运行与调试", "Run and debug"),
        };
        let actionable = self.debugger.paused.is_some();
        let active = matches!(
            &self.debugger.execution,
            Some(Execution::Adapter {
                running: true,
                stopping: false,
                ..
            })
        );
        let launch_button =
            |id, label, icon, intent, target: Option<CargoTarget>, cx: &mut Context<Self>| {
                icon_button_sm(id, icon, label, s)
                    .disabled(!idle || target.is_none())
                    .on_press(cx, move |this, _, cx| {
                        if let Some(target) = target.clone() {
                            this.launch_cargo_target(target, intent, cx);
                        }
                    })
            };
        let toolbar = div()
            .flex_none()
            .h(px(32.))
            .px(px(8.))
            .gap(px(4.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(FS_UI))
                    .child(status),
            )
            .when(idle, |row| {
                row.child(launch_button(
                    "run-selected-target",
                    loc.pick("运行所选目标", "Run selected target"),
                    ProIcon::Play,
                    Launch::Run,
                    selected.clone(),
                    cx,
                ))
                .child(launch_button(
                    "debug-selected-target",
                    loc.pick("调试所选目标", "Debug selected target"),
                    ProIcon::Bolt,
                    Launch::Debug,
                    selected.clone(),
                    cx,
                ))
                .child(
                    icon_button_sm(
                        "reload-cargo-targets",
                        ProIcon::Refresh,
                        loc.pick("刷新 Cargo 目标", "Refresh Cargo targets"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| this.open_cargo_targets(cx)),
                )
            })
            .when(!idle, |row| {
                row.children(
                    [
                        (
                            "debug-resume",
                            ProIcon::Play,
                            loc.pick("继续 · F5", "Continue · F5"),
                            DebugAction::Continue,
                            actionable,
                        ),
                        (
                            "debug-pause",
                            ProIcon::Pause,
                            loc.pick("暂停", "Pause"),
                            DebugAction::Pause,
                            active,
                        ),
                        (
                            "debug-next",
                            ProIcon::ArrowRight,
                            loc.pick("单步跳过 · F10", "Step over · F10"),
                            DebugAction::Next,
                            actionable,
                        ),
                        (
                            "debug-in",
                            ProIcon::ArrowDown,
                            loc.pick("单步进入 · F11", "Step in · F11"),
                            DebugAction::StepIn,
                            actionable,
                        ),
                        (
                            "debug-out",
                            ProIcon::ArrowUp,
                            loc.pick("单步跳出 · ⇧F11", "Step out · Shift+F11"),
                            DebugAction::StepOut,
                            actionable,
                        ),
                    ]
                    .map(|(id, icon, label, action, enabled)| {
                        icon_button_sm(id, icon, label, s)
                            .disabled(!enabled)
                            .on_press(cx, move |this, _, cx| {
                                this.send_debug_action(action.clone(), cx)
                            })
                    }),
                )
                .child(
                    icon_button_sm(
                        "debug-stop",
                        ProIcon::Close,
                        loc.pick("结束调试 · ⇧F5", "Stop debugging · Shift+F5"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| this.stop_debugger(cx)),
                )
            })
            .child(
                icon_button_sm(
                    "debug-terminal-view",
                    ProIcon::Terminal,
                    loc.pick("返回终端", "Return to terminal"),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.debugger.visible = false;
                    cx.notify();
                }),
            )
            .child(
                icon_button_sm(
                    "hide-debugger-drawer",
                    ProIcon::PanelBottom,
                    loc.pick("收起面板", "Hide drawer"),
                    s,
                )
                .on_press(cx, |this, _, cx| this.set_bottom_terminal_open(false, cx)),
            );

        let mut content = div()
            .id("debugger-drawer-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(FS_META))
            .when_some(self.debugger.message.clone(), |content, message| {
                content.child(div().text_color(s.text).child(message))
            });
        if idle && visible_targets {
            for (index, target) in self.debugger.targets.iter().enumerate() {
                let target = target.clone();
                let selected = selected
                    .as_ref()
                    .is_some_and(|current| same_target(current, &target));
                let root = workspace.clone();
                content = content.child(
                    Tactile::ghost(("cargo-launch-target", index), s)
                        .w_full()
                        .justify_start()
                        .px(px(8.))
                        .h(px(26.))
                        .lit(selected)
                        .aria(target.label())
                        .child(div().min_w_0().truncate().child(target.label()))
                        .on_press(cx, move |this, _, cx| {
                            if root == this.effective_workspace_dir() {
                                this.debugger.selected.insert(root.clone(), target.clone());
                                if let Some(intent) = this.debugger.next.take() {
                                    this.launch_cargo_target(target.clone(), intent, cx);
                                }
                                cx.notify();
                            }
                        }),
                );
            }
        }
        if let Some(paused) = &self.debugger.paused {
            content = content.child(div().text_color(s.muted).child(format!(
                "{} · {}",
                loc.pick("暂停原因", "Stopped"),
                paused.reason
            )));
            if paused.threads.len() > 1 {
                for thread in &paused.threads {
                    let id = thread.id;
                    content = content.child(
                        soft_button_sm(("debug-thread", id as usize), thread.name.clone(), s)
                            .lit(paused.thread == Some(id))
                            .on_press(cx, move |this, _, cx| {
                                this.send_debug_action(DebugAction::Thread(id), cx)
                            }),
                    );
                }
            }
            content = content.child(
                div()
                    .text_color(s.muted)
                    .child(loc.pick("调用栈", "Call stack")),
            );
            for frame in &paused.frames {
                let id = frame.id;
                let label = match frame.path().and_then(Path::file_name) {
                    Some(file) => {
                        format!("{} · {}:{}", frame.name, file.to_string_lossy(), frame.line)
                    }
                    None => frame.name.clone(),
                };
                content = content.child(
                    Tactile::ghost(("debug-frame", id as usize), s)
                        .w_full()
                        .justify_start()
                        .px(px(8.))
                        .h(px(24.))
                        .lit(paused.frame == Some(id))
                        .aria(label.clone())
                        .child(div().min_w_0().truncate().child(label))
                        .on_press(cx, move |this, _, cx| {
                            this.send_debug_action(DebugAction::Frame(id), cx)
                        }),
                );
            }
            for (scope_index, (scope, variables)) in paused.scopes.iter().enumerate() {
                content = content
                    .child(div().text_color(s.muted).child(scope.clone()))
                    .children(self.render_debug_variables(
                        variables,
                        scope_index.to_string(),
                        0,
                        s,
                        cx,
                    ));
            }
        }
        if !self.debugger.output.is_empty() {
            content = content
                .child(
                    div()
                        .text_color(s.muted)
                        .child(loc.pick("调试输出", "Debug output")),
                )
                .child(
                    div()
                        .font_family(mono_font(cx))
                        .child(self.debugger.output.clone()),
                );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(s.surface)
            .child(toolbar)
            .child(content)
            .into_any_element()
    }

    fn render_debug_variables(
        &self,
        variables: &[DebugVariable],
        parent: String,
        depth: usize,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut nodes = Vec::new();
        for (index, variable) in variables.iter().enumerate() {
            let id = format!("debug-var-{parent}-{index}");
            let label = format!("{} = {}", variable.name, variable.value);
            if variable.variables_reference > 0 && depth < 4 {
                let reference = variable.variables_reference;
                let expanded = self.debugger.children.get(&reference);
                nodes.push(
                    Tactile::ghost(SharedString::from(id.clone()), s)
                        .h(px(22.))
                        .w_full()
                        .justify_start()
                        .pl(px((depth * 12) as f32))
                        .aria(label.clone())
                        .child(pro_icon(
                            if expanded.is_some() {
                                ProIcon::ChevronDown
                            } else {
                                ProIcon::ChevronRight
                            },
                            10.,
                            s.muted,
                        ))
                        .child(div().min_w_0().truncate().child(label))
                        .on_press(cx, move |this, _, cx| {
                            if this.debugger.children.remove(&reference).is_some() {
                                cx.notify();
                            } else {
                                this.send_debug_action(DebugAction::Expand(reference), cx);
                            }
                        })
                        .into_any_element(),
                );
                if let Some(items) = expanded {
                    nodes.extend(self.render_debug_variables(items, id, depth + 1, s, cx));
                }
            } else {
                nodes.push(
                    div()
                        .pl(px((depth * 12 + 10) as f32))
                        .child(label)
                        .into_any_element(),
                );
            }
        }
        nodes
    }
}

fn same_target(before: &CargoTarget, after: &CargoTarget) -> bool {
    before.package_id == after.package_id
        && before.name == after.name
        && before.example == after.example
}

fn debugger_location(workspace: &Path, frame: &DebugFrame) -> Option<SourceLocation> {
    let path = workspace_relative(workspace, frame.path()?.to_str()?)?;
    Some(SourceLocation {
        path,
        line: frame.line.checked_sub(1)? as usize,
        column: frame.column.saturating_sub(1) as usize,
        utf16_column: false,
    })
}
