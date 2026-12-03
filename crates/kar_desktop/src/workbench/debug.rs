//! Project launch targets and local debugging in the workbench drawer.

mod dotnet;
mod profiles;

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::{Path, PathBuf},
};

use gpui::{prelude::*, *};
use gpui_kit::component::input::{GutterDecoration, RopeExt};
use kui::primitives::{
    editor::{EditEvent, Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};
use serde_json::Value;
use uuid::Uuid;

use self::dotnet::DotnetSettings;

use super::{
    KarWorkbench, MainStageView, SourceLocation,
    build_tasks::{BuildOutput, CargoTask, ProjectSystem, workspace_relative},
    source::SourceKey,
};
use crate::{
    cargo_project::{CargoTarget, preferred_target as preferred_cargo_target},
    cmake_project::{self, CmakeTarget},
    debugger::{
        DebugAction, DebugAdapter, DebugControl, DebugFrame, DebugPause, DebugTarget, DebugUpdate,
        DebugVariable,
    },
    dotnet_project::{DotnetInventory, DotnetTarget},
    kar_bridge::KarCommand,
    launch_profiles::{ResolvedLaunch, TargetId, relative_target},
    prefs::DesktopMode,
    ui_motion::{Tactile, icon_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette, mono_font},
};

#[derive(Clone, Copy)]
enum Launch {
    Run,
    Debug,
    Build,
    Test,
}

#[derive(Clone)]
enum LaunchTarget {
    Cargo(CargoTarget),
    Cmake(CmakeTarget),
    Dotnet(DotnetTarget),
    K(PathBuf),
}

impl LaunchTarget {
    fn label(&self) -> String {
        match self {
            Self::Cargo(target) => target.label(),
            Self::Cmake(target) => target.name.clone(),
            Self::K(entry) => format!(
                "K · {}",
                entry
                    .file_name()
                    .unwrap_or(entry.as_os_str())
                    .to_string_lossy()
            ),
            Self::Dotnet(target) => format!(
                "{} · {}",
                target
                    .project
                    .file_stem()
                    .unwrap_or(target.project.as_os_str())
                    .to_string_lossy(),
                target.framework,
            ),
        }
    }

    fn system(&self) -> ProjectSystem {
        match self {
            Self::Cargo(_) => ProjectSystem::Cargo,
            Self::Cmake(_) => ProjectSystem::Cmake,
            Self::Dotnet(_) => ProjectSystem::Dotnet,
            Self::K(_) => ProjectSystem::K,
        }
    }

    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Cargo(a), Self::Cargo(b)) => {
                a.package_id == b.package_id && a.name == b.name && a.example == b.example
            }
            (Self::Cmake(a), Self::Cmake(b)) => a.name == b.name,
            (Self::Dotnet(a), Self::Dotnet(b)) => {
                a.project == b.project && a.framework == b.framework
            }
            (Self::K(a), Self::K(b)) => a == b,
            _ => false,
        }
    }

    fn identity(&self, root: &Path) -> TargetId {
        match self {
            Self::Cargo(target) => TargetId::Cargo {
                package: relative_target(root, &target.package_dir),
                name: target.name.clone(),
                example: target.example,
            },
            Self::Cmake(target) => TargetId::Cmake {
                name: target.name.clone(),
            },
            Self::Dotnet(target) => TargetId::Dotnet {
                project: relative_target(root, &target.project),
                framework: target.framework.clone(),
            },
            Self::K(entry) => TargetId::K {
                entry: relative_target(root, entry),
            },
        }
    }

    fn default_cwd<'a>(&'a self, root: &'a Path) -> &'a Path {
        match self {
            Self::Dotnet(target) => &target.working_directory,
            _ => root,
        }
    }
}

enum AfterBuild {
    Launch(PendingProgram),
    Test(PathBuf),
}

struct PendingProgram {
    cargo: Option<CargoTarget>,
    program: Option<PathBuf>,
    adapter: DebugAdapter,
    debug: bool,
    launch: ResolvedLaunch,
}

enum Execution {
    Building {
        id: Uuid,
        workspace: PathBuf,
        mode: DesktopMode,
        after: AfterBuild,
        cancelled: bool,
    },
    Adapter {
        id: Uuid,
        workspace: PathBuf,
        mode: DesktopMode,
        control: Option<DebugControl>,
        running: bool,
        stopping: bool,
    },
}

impl Execution {
    fn mode(&self) -> DesktopMode {
        match self {
            Self::Building { mode, .. } | Self::Adapter { mode, .. } => *mode,
        }
    }
}

type ProjectKey = (PathBuf, ProjectSystem);

struct DebugEvaluation {
    request: Uuid,
    result: Option<Result<DebugVariable, String>>,
}

#[derive(Default)]
pub(super) struct DebugWorkbench {
    visible_in: Option<DesktopMode>,
    inventory: Option<ProjectKey>,
    loading: BTreeSet<ProjectKey>,
    targets: Vec<LaunchTarget>,
    dotnet: Option<DotnetInventory>,
    dotnet_settings: BTreeMap<PathBuf, DotnetSettings>,
    show_dotnet_projects: bool,
    selected: BTreeMap<ProjectKey, LaunchTarget>,
    next: Option<Launch>,
    execution: Option<Execution>,
    breakpoints: BTreeMap<SourceKey, BTreeSet<u32>>,
    verified: BTreeMap<SourceKey, BTreeMap<u32, bool>>,
    paused: Option<DebugPause>,
    children: BTreeMap<i64, Vec<DebugVariable>>,
    evaluation_input: Option<Entity<Editor>>,
    evaluation: Option<DebugEvaluation>,
    output: String,
    message: Option<String>,
    profile_editor: Option<profiles::ProfileEditor>,
    profile_request: Option<ProjectKey>,
}

impl KarWorkbench {
    fn open_debugger(&mut self, cx: &mut Context<Self>) {
        self.hide_test_explorer();
        if self.ide_active() {
            self.ide_surface.problems.visible = false;
        } else {
            self.windows_build_form = None;
        }
        self.debugger.visible_in = Some(self.desktop_mode);
        self.main_stage_view = MainStageView::Conversation;
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(super) fn open_cargo_targets(&mut self, cx: &mut Context<Self>) {
        self.discover_targets(ProjectSystem::Cargo, None, cx);
    }

    pub(super) fn run_cargo_target(&mut self, cx: &mut Context<Self>) {
        self.discover_targets(ProjectSystem::Cargo, Some(Launch::Run), cx);
    }

    pub(super) fn open_cmake_targets(&mut self, cx: &mut Context<Self>) {
        self.discover_targets(ProjectSystem::Cmake, None, cx);
    }

    pub(super) fn run_cmake_target(&mut self, cx: &mut Context<Self>) {
        self.discover_targets(ProjectSystem::Cmake, Some(Launch::Run), cx);
    }

    pub(super) fn build_cmake(&mut self, test: bool, cx: &mut Context<Self>) {
        self.discover_targets(
            ProjectSystem::Cmake,
            Some(if test { Launch::Test } else { Launch::Build }),
            cx,
        );
    }

    fn workspace_project_system(&self) -> Option<ProjectSystem> {
        if self.prefers_klang_project() {
            return Some(ProjectSystem::K);
        }
        ProjectSystem::detect(
            &self.effective_workspace_dir(),
            self.active_source_path().as_deref(),
        )
    }

    pub(super) fn run_ide_project(&mut self, cx: &mut Context<Self>) {
        if self.prefers_klang_project() {
            self.start_k_task(super::klang::KTask::Run, cx);
            return;
        }
        if let Some(system) = self.workspace_project_system() {
            self.discover_targets(system, Some(Launch::Run), cx);
        } else {
            self.missing_build_manifest(cx);
        }
    }

    pub(super) fn build_selected_workspace(&mut self, cx: &mut Context<Self>) {
        match self.workspace_project_system() {
            Some(ProjectSystem::Cargo) => self.start_cargo_task(CargoTask::Build, cx),
            Some(ProjectSystem::Cmake) => self.build_cmake(false, cx),
            Some(ProjectSystem::Dotnet) => self.build_dotnet(false, cx),
            Some(ProjectSystem::K) => self.start_k_task(super::klang::KTask::Build, cx),
            None => self.missing_build_manifest(cx),
        }
    }

    pub(super) fn debug_or_continue(&mut self, cx: &mut Context<Self>) {
        if self.debugger.execution.is_some() {
            if !self.debugger_controls_available() {
                self.notify_toast(
                    self.ui_locale.pick(
                        "请在启动调试的模式中继续操作。",
                        "Return to the mode that started this debug session.",
                    ),
                    cx,
                );
                return;
            }
            self.open_debugger(cx);
            if self.debugger.paused.is_some() {
                self.send_debug_action(DebugAction::Continue, cx);
            }
        } else if let Some(system) = self.workspace_project_system() {
            self.discover_targets(system, Some(Launch::Debug), cx);
        } else {
            self.missing_build_manifest(cx);
        }
    }

    fn missing_build_manifest(&mut self, cx: &mut Context<Self>) {
        self.notify_warning(
            self.ui_locale.pick(
                "打开 Cargo、CMake、.NET 或 K 语言项目。",
                "Open a Cargo, CMake, .NET or K project.",
            ),
            cx,
        );
    }

    fn discover_targets(
        &mut self,
        system: ProjectSystem,
        intent: Option<Launch>,
        cx: &mut Context<Self>,
    ) {
        let root = self.effective_workspace_dir();
        if system
            .manifest()
            .is_some_and(|manifest| !root.join(manifest).is_file())
        {
            self.missing_build_manifest(cx);
            return;
        }
        if self.debugger.execution.is_some()
            || (system == ProjectSystem::Cmake
                && !self.can_start_build_task(&root, system.manifest(), cx))
        {
            return;
        }
        self.open_debugger(cx);
        let key = (root.clone(), system);
        if intent.is_some()
            || self
                .debugger
                .profile_request
                .as_ref()
                .is_some_and(|request| request != &key)
        {
            self.debugger.profile_request = None;
        }
        self.debugger.next = intent;
        self.debugger.inventory = Some(key.clone());
        self.debugger.targets.clear();
        self.debugger.message = None;
        self.debugger.profile_editor = None;
        if system == ProjectSystem::K {
            if let Some(entry) = self.require_k_entry(&root, cx) {
                self.targets_loaded(key, Ok(vec![LaunchTarget::K(entry)]), Some(0), cx);
            }
            return;
        }
        if self.debugger.loading.insert(key) {
            self.bridge.send(match system {
                ProjectSystem::K => unreachable!("K targets are resolved from their entry file"),
                ProjectSystem::Cargo => KarCommand::LoadCargoTargets { workspace: root },
                ProjectSystem::Cmake => KarCommand::ConfigureCmake { workspace: root },
                ProjectSystem::Dotnet => {
                    let active_source = self.active_source_path().map(|path| root.join(path));
                    let saved = self.saved_dotnet_settings(&root);
                    let settings = self
                        .debugger
                        .dotnet_settings
                        .entry(root.clone())
                        .or_insert(saved);
                    self.debugger.dotnet = None;
                    KarCommand::LoadDotnetProjects {
                        workspace: root,
                        requested: settings.scope.clone(),
                        active_source,
                        configuration: settings.configuration,
                    }
                }
            });
        }
    }

    pub(super) fn cargo_targets_loaded(
        &mut self,
        root: PathBuf,
        result: Result<Vec<CargoTarget>, String>,
        cx: &mut Context<Self>,
    ) {
        let active = self.active_source_path().map(|path| root.join(path));
        let preferred = result
            .as_ref()
            .ok()
            .and_then(|items| preferred_cargo_target(items, active.as_deref()));
        let targets = result.map(|items| items.into_iter().map(LaunchTarget::Cargo).collect());
        self.targets_loaded((root, ProjectSystem::Cargo), targets, preferred, cx);
    }

    pub(super) fn cmake_configured(
        &mut self,
        root: PathBuf,
        result: Result<Vec<CmakeTarget>, String>,
        cx: &mut Context<Self>,
    ) {
        let preferred = result.as_ref().ok().and_then(|targets| {
            if targets.len() == 1 {
                return Some(0);
            }
            let source = root.join(self.active_source_path()?);
            let mut matching = targets
                .iter()
                .enumerate()
                .filter(|(_, target)| target.sources.contains(&source));
            let (index, _) = matching.next()?;
            matching.next().is_none().then_some(index)
        });
        let targets = result.map(|items| items.into_iter().map(LaunchTarget::Cmake).collect());
        self.targets_loaded((root, ProjectSystem::Cmake), targets, preferred, cx);
    }

    fn targets_loaded(
        &mut self,
        key: ProjectKey,
        result: Result<Vec<LaunchTarget>, String>,
        preferred: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.debugger.loading.remove(&key);
        if self.debugger.inventory.as_ref() != Some(&key) {
            return;
        }
        let intent = self.debugger.next.take();
        if key.0 != self.effective_workspace_dir() || !self.debugger_visible() {
            return;
        }
        let targets = match result {
            Ok(targets) => targets,
            Err(error) => {
                self.debugger.message = Some(error);
                cx.notify();
                return;
            }
        };
        let selected = self
            .debugger
            .selected
            .get(&key)
            .and_then(|prior| targets.iter().find(|current| prior.matches(current)))
            .or_else(|| {
                let saved = self.prefs.launch_profiles.get(&key.0)?;
                targets.iter().find(|target| {
                    let identity = target.identity(&key.0);
                    saved.startup_targets.get(&identity.toolchain()) == Some(&identity)
                })
            })
            .or_else(|| preferred.and_then(|index| targets.get(index)))
            .cloned();
        if let Some(target) = selected.clone() {
            self.debugger.selected.insert(key.clone(), target);
        } else {
            self.debugger.selected.remove(&key);
        }
        self.debugger.targets = targets;
        let loc = self.ui_locale;
        match intent {
            Some(intent @ (Launch::Build | Launch::Test)) if key.1 == ProjectSystem::Dotnet => {
                self.dotnet_scope_task(intent, cx);
            }
            Some(intent @ (Launch::Build | Launch::Test)) => {
                self.start_cmake_task(None, intent, cx);
            }
            _ if self.debugger.targets.is_empty() => {
                self.debugger.message = Some(
                    loc.pick(
                        "此项目没有可运行的目标。",
                        "This project has no executable targets.",
                    )
                    .into(),
                );
            }
            Some(intent) => {
                if let Some(target) = selected {
                    self.launch_target(target, intent, cx);
                } else {
                    self.debugger.next = Some(intent);
                }
            }
            None => {}
        }
        cx.notify();
    }

    fn launch_target(&mut self, target: LaunchTarget, intent: Launch, cx: &mut Context<Self>) {
        match target {
            LaunchTarget::Cargo(target) => self.launch_cargo_target(target, intent, cx),
            LaunchTarget::Cmake(target) => self.start_cmake_task(Some(target), intent, cx),
            LaunchTarget::Dotnet(target) => self.launch_dotnet_target(target, intent, cx),
            LaunchTarget::K(entry) => match intent {
                Launch::Run => self.start_k_task(super::klang::KTask::Run, cx),
                Launch::Debug => self.debug_k_project(entry, cx),
                Launch::Build | Launch::Test => {}
            },
        }
    }

    fn launch_cargo_target(&mut self, target: CargoTarget, intent: Launch, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        if self.debugger.execution.is_some()
            || !self.can_start_build_task(&root, ProjectSystem::Cargo.manifest(), cx)
        {
            return;
        }
        if !matches!(intent, Launch::Run | Launch::Debug) {
            return;
        }
        let identity = LaunchTarget::Cargo(target.clone()).identity(&root);
        let debug = matches!(intent, Launch::Debug);
        let after = if debug || self.active_launch_options(&root, &identity).is_some() {
            let Some(launch) = self.resolve_launch(&root, &identity, &root, cx) else {
                return;
            };
            Some(AfterBuild::Launch(PendingProgram {
                cargo: Some(target.clone()),
                program: None,
                adapter: DebugAdapter::Lldb,
                launch,
                debug,
            }))
        } else {
            None
        };
        let verb = if after.is_some() { "build" } else { "run" };
        let arguments = [verb, "--color", "never", "--message-format=json"]
            .into_iter()
            .map(OsString::from)
            .chain(target.arguments().into_iter().map(OsString::from))
            .collect();
        let label = format!(
            "cargo {verb} --package {} {} {}",
            target.package,
            if target.example { "--example" } else { "--bin" },
            target.name,
        );
        let id = self.enqueue_build_task(BuildOutput::Cargo, label, "cargo".into(), arguments, cx);
        self.debugger.next = None;
        if let Some(after) = after {
            self.begin_launch_build(id, root, after, cx);
        }
        if !debug {
            self.show_build_terminal(cx);
        }
    }

    fn start_cmake_task(
        &mut self,
        target: Option<CmakeTarget>,
        intent: Launch,
        cx: &mut Context<Self>,
    ) {
        let root = self.effective_workspace_dir();
        if self.debugger.execution.is_some()
            || !self.can_start_build_task(&root, ProjectSystem::Cmake.manifest(), cx)
        {
            return;
        }
        let build = cmake_project::build_directory(&root);
        let name = target.as_ref().map(|target| target.name.as_str());
        let label = name.map_or_else(
            || "CMake · Build".to_owned(),
            |name| format!("CMake · Build {name}"),
        );
        let args = cmake_project::build_arguments(&build, name);
        let debug = matches!(intent, Launch::Debug);
        let after = match (intent, target) {
            (Launch::Run | Launch::Debug, Some(target)) => {
                let identity = LaunchTarget::Cmake(target.clone()).identity(&root);
                let Some(launch) = self.resolve_launch(&root, &identity, &root, cx) else {
                    return;
                };
                Some(AfterBuild::Launch(PendingProgram {
                    cargo: None,
                    program: Some(target.program),
                    adapter: DebugAdapter::Lldb,
                    launch,
                    debug,
                }))
            }
            (Launch::Test, None) => Some(AfterBuild::Test(build)),
            (Launch::Build, None) => None,
            _ => return,
        };
        let id =
            self.enqueue_build_task(BuildOutput::CompilerText, label, "cmake".into(), args, cx);
        self.debugger.next = None;
        if let Some(after) = after {
            self.begin_launch_build(id, root, after, cx);
        }
        if !debug {
            self.show_build_terminal(cx);
        }
    }

    pub(super) fn launch_in_progress(&self) -> bool {
        self.debugger.execution.is_some()
    }

    pub(super) fn run_after_build(
        &mut self,
        id: Uuid,
        root: PathBuf,
        program: PathBuf,
        launch: ResolvedLaunch,
        cx: &mut Context<Self>,
    ) {
        self.begin_launch_build(
            id,
            root,
            AfterBuild::Launch(PendingProgram {
                cargo: None,
                program: Some(program),
                adapter: DebugAdapter::Lldb,
                launch,
                debug: false,
            }),
            cx,
        );
    }

    fn begin_launch_build(
        &mut self,
        id: Uuid,
        root: PathBuf,
        after: AfterBuild,
        cx: &mut Context<Self>,
    ) {
        self.debugger.output.clear();
        self.debugger.message = None;
        self.debugger.paused = None;
        self.debugger.verified.clear();
        self.debugger.execution = Some(Execution::Building {
            id,
            workspace: root,
            mode: self.desktop_mode,
            after,
            cancelled: false,
        });
        self.open_debugger(cx);
    }

    pub(super) fn debug_artifact(&mut self, id: Uuid, artifact: &Value) {
        let Some(Execution::Building {
            id: building,
            after:
                AfterBuild::Launch(PendingProgram {
                    cargo: Some(target),
                    program,
                    ..
                }),
            ..
        }) = self.debugger.execution.as_mut()
        else {
            return;
        };
        let kind = if target.example { "example" } else { "bin" };
        if id == *building
            && artifact["package_id"] == target.package_id
            && artifact["target"]["name"] == target.name
            && artifact["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|item| item == kind))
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
            mode,
            after,
            cancelled,
            ..
        }) = self.debugger.execution.take()
        else {
            return;
        };
        let loc = self.ui_locale;
        if cancelled {
            self.debugger.message = Some(loc.pick("已取消构建。", "Build cancelled.").into());
        } else if exit_code != 0 {
            self.debugger.message = Some(loc.pick("构建失败。", "The build failed.").into());
            if mode == self.desktop_mode && workspace == self.effective_workspace_dir() {
                self.show_build_terminal(cx);
            }
        } else {
            match after {
                AfterBuild::Test(build) => {
                    let args = vec![
                        "--test-dir".into(),
                        build.into_os_string(),
                        "--output-on-failure".into(),
                        "--no-tests=error".into(),
                    ];
                    self.enqueue_terminal_command(
                        workspace,
                        "CTest".into(),
                        Some(("ctest".into(), args)),
                        cx,
                    );
                    if mode == self.desktop_mode {
                        self.reveal_build_task = true;
                    } else {
                        self.ide_surface.inactive_task_reveal = true;
                    }
                }
                AfterBuild::Launch(PendingProgram {
                    program: Some(program),
                    adapter,
                    debug,
                    launch,
                    ..
                }) => {
                    if debug {
                        self.start_debug_adapter(
                            id,
                            workspace,
                            mode,
                            DebugTarget::new(program, adapter).with_launch(launch),
                        );
                    } else {
                        let label = format!(
                            "{} {}",
                            loc.pick("运行", "Run"),
                            program
                                .file_name()
                                .unwrap_or(program.as_os_str())
                                .to_string_lossy()
                        );
                        let (executable, args) = if adapter == DebugAdapter::NetCoreDbg {
                            (PathBuf::from("dotnet"), vec![program.into_os_string()])
                        } else {
                            (program, Vec::new())
                        };
                        self.enqueue_profile_program(
                            workspace, executable, label, args, launch, cx,
                        );
                    }
                }
                AfterBuild::Launch(_) => {
                    let text = loc.pick(
                        "构建未返回可运行的可执行文件。",
                        "The build did not return an executable.",
                    );
                    self.debugger.message = Some(text.into());
                    self.notify_warning(text, cx);
                }
            }
        }
        cx.notify();
    }

    fn debug_k_project(&mut self, program: PathBuf, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        if !self.can_start_build_task(&root, None, cx) {
            return;
        }
        let identity = LaunchTarget::K(program.clone()).identity(&root);
        let Some(launch) = self.resolve_launch(&root, &identity, &root, cx) else {
            return;
        };
        self.debugger.output.clear();
        self.debugger.message = None;
        self.debugger.paused = None;
        self.debugger.verified.clear();
        self.debugger.next = None;
        self.start_debug_adapter(
            Uuid::new_v4(),
            root,
            self.desktop_mode,
            DebugTarget::new(program, DebugAdapter::Klang).with_launch(launch),
        );
        self.open_debugger(cx);
    }

    fn start_debug_adapter(
        &mut self,
        id: Uuid,
        workspace: PathBuf,
        mode: DesktopMode,
        target: DebugTarget,
    ) {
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
            mode,
            control: None,
            running: false,
            stopping: false,
        });
        self.bridge.send(KarCommand::StartDebugger {
            id,
            workspace,
            target,
            breakpoints,
        });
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
        self.try_send_debug_action(action, cx);
    }

    fn try_send_debug_action(&mut self, action: DebugAction, cx: &mut Context<Self>) -> bool {
        let Some(Execution::Adapter {
            control: Some(control),
            stopping: false,
            mode,
            ..
        }) = &self.debugger.execution
        else {
            return false;
        };
        if *mode != self.desktop_mode {
            return false;
        }
        if control.send(action) {
            return true;
        }
        self.notify_warning(
            self.ui_locale.pick(
                "调试器暂时无法接收命令。",
                "The debugger could not accept the command.",
            ),
            cx,
        );
        false
    }

    fn ensure_debug_evaluation_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.debugger.evaluation_input.is_some() {
            return;
        }
        let loc = self.ui_locale;
        let input = cx.new(|cx| {
            let mut editor = Editor::new(
                loc.pick("调试表达式", "Debug expression"),
                InputMode::Single,
                window,
                cx,
            );
            editor
                .set_placeholder(loc.pick("变量、字段或表达式", "Variable, field, or expression"));
            editor.font_size = FS_UI;
            editor
        });
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &EditEvent, _, cx| match event {
                EditEvent::Submitted => this.evaluate_debug_expression(cx),
                EditEvent::Changed => {
                    this.debugger.evaluation = None;
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        self.debugger.evaluation_input = Some(input);
    }

    fn evaluate_debug_expression(&mut self, cx: &mut Context<Self>) {
        let (Some(input), Some(frame)) = (
            &self.debugger.evaluation_input,
            self.debugger
                .paused
                .as_ref()
                .and_then(|paused| paused.frame),
        ) else {
            return;
        };
        let expression = input.read(cx).value().trim().to_owned();
        if expression.is_empty()
            || self
                .debugger
                .evaluation
                .as_ref()
                .is_some_and(|evaluation| evaluation.result.is_none())
        {
            return;
        }
        let request = Uuid::new_v4();
        if self.try_send_debug_action(
            DebugAction::Evaluate {
                request,
                frame,
                expression,
            },
            cx,
        ) {
            self.debugger.evaluation = Some(DebugEvaluation {
                request,
                result: None,
            });
            cx.notify();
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
            mode,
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
        let mode = *mode;
        match update {
            DebugUpdate::Running => {
                *running = true;
                self.debugger.paused = None;
                self.debugger.children.clear();
                self.debugger.evaluation = None;
            }
            DebugUpdate::Paused(paused) => {
                *running = false;
                self.debugger.children.clear();
                self.debugger.evaluation = None;
                let location = paused
                    .frames
                    .iter()
                    .find(|frame| Some(frame.id) == paused.frame)
                    .and_then(|frame| debugger_location(&root, frame));
                self.debugger.paused = Some(paused);
                self.ensure_debug_evaluation_input(window, cx);
                if mode == self.desktop_mode && root == self.effective_workspace_dir() {
                    self.open_debugger(cx);
                    if let Some(location) = location {
                        self.open_source_at(location, window, cx);
                    }
                }
            }
            DebugUpdate::Children(reference, items) => {
                self.debugger.children.insert(reference, items);
            }
            DebugUpdate::Evaluated { request, result } => {
                if let Some(evaluation) = self
                    .debugger
                    .evaluation
                    .as_mut()
                    .filter(|evaluation| evaluation.request == request)
                {
                    evaluation.result = Some(result);
                }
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
            DebugUpdate::BreakpointChanged(path, line, verified) => {
                if let Some(file) = path
                    .to_str()
                    .and_then(|file| workspace_relative(&root, file))
                {
                    let key = (root.clone(), file);
                    self.debugger
                        .verified
                        .entry(key.clone())
                        .or_default()
                        .insert(line, verified);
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
                self.debugger.evaluation = None;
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

    pub(super) fn relocate_breakpoints(&mut self, workspace: &Path, old: &Path, new: &Path) {
        let moved = self
            .debugger
            .breakpoints
            .keys()
            .filter(|(root, _)| root == workspace)
            .filter_map(|key| {
                let path = crate::ide_files::relocated(&key.1, old, new)?;
                Some((key.clone(), (key.0.clone(), path)))
            })
            .collect::<Vec<_>>();
        for (key, destination) in moved {
            self.debugger.verified.remove(&key);
            if let Some(lines) = self.debugger.breakpoints.remove(&key) {
                self.debugger
                    .breakpoints
                    .entry(destination)
                    .or_default()
                    .extend(lines);
            }
        }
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
        let controls = self.debugger_controls_available();
        match (key, shift) {
            ("f5", false) => self.debug_or_continue(cx),
            ("f5", true) if controls && self.debugger.execution.is_some() => self.stop_debugger(cx),
            ("f9", false) if self.active_source_path().is_some() => {
                self.toggle_source_breakpoint(cx)
            }
            ("f10", false) if controls && self.debugger.paused.is_some() => {
                self.send_debug_action(DebugAction::Next, cx)
            }
            ("f11", false) if controls && self.debugger.paused.is_some() => {
                self.send_debug_action(DebugAction::StepIn, cx)
            }
            ("f11", true) if controls && self.debugger.paused.is_some() => {
                self.send_debug_action(DebugAction::StepOut, cx)
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn debugger_visible(&self) -> bool {
        self.debugger.visible_in == Some(self.desktop_mode)
    }

    fn debugger_controls_available(&self) -> bool {
        self.debugger
            .execution
            .as_ref()
            .is_none_or(|execution| execution.mode() == self.desktop_mode)
    }

    pub(super) fn show_terminal_instead_of_debugger(&mut self) {
        if self.debugger_visible() {
            self.debugger.visible_in = None;
        }
        self.close_launch_profiles();
    }

    pub(super) fn show_ide_debugger(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.problems.visible = false;
        self.ide_surface.output_visible = false;
        self.hide_test_explorer();
        self.debugger.visible_in = Some(self.desktop_mode);
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(super) fn debugger_is_running_here(&self) -> bool {
        self.debugger_controls_available() && self.debugger.execution.is_some()
    }

    pub(super) fn debugger_is_actively_running_here(&self) -> bool {
        self.debugger_controls_available()
            && matches!(
                &self.debugger.execution,
                Some(Execution::Adapter {
                    running: true,
                    stopping: false,
                    ..
                })
            )
    }

    pub(super) fn debugger_is_paused_here(&self) -> bool {
        self.debugger_controls_available() && self.debugger.paused.is_some()
    }

    pub(super) fn debug_pause(&mut self, cx: &mut Context<Self>) {
        if self.debugger_is_actively_running_here() {
            self.send_debug_action(DebugAction::Pause, cx);
        }
    }

    pub(super) fn restart_ide_debug(&mut self, cx: &mut Context<Self>) {
        if self.debugger_is_running_here() {
            self.stop_debugger(cx);
        }
        self.debug_or_continue(cx);
    }

    pub(super) fn clear_workspace_breakpoints(&mut self, cx: &mut Context<Self>) {
        let workspace = self.effective_workspace_dir();
        let keys: Vec<_> = self
            .debugger
            .breakpoints
            .keys()
            .filter(|(root, _)| root == &workspace)
            .cloned()
            .collect();
        for key in keys {
            self.debugger.breakpoints.remove(&key);
            self.debugger.verified.remove(&key);
            self.paint_breakpoints(&key, cx);
            if let Some(Execution::Adapter {
                workspace: active_ws,
                ..
            }) = &self.debugger.execution
                && active_ws == &key.0
            {
                self.send_debug_action(
                    DebugAction::Breakpoints {
                        path: key.0.join(&key.1),
                        lines: Vec::new(),
                    },
                    cx,
                );
            }
        }
        self.notify_toast(
            self.ui_locale
                .pick("已清除当前工作区全部断点", "Cleared all workspace breakpoints"),
            cx,
        );
        cx.notify();
    }

    pub(super) fn stop_ide_debug(&mut self, cx: &mut Context<Self>) {
        if self.debugger_controls_available() && self.debugger.execution.is_some() {
            self.stop_debugger(cx);
        }
    }

    pub(super) fn debug_step_over(&mut self, cx: &mut Context<Self>) {
        if self.debugger_is_paused_here() {
            self.send_debug_action(DebugAction::Next, cx);
        }
    }

    pub(super) fn debug_step_into(&mut self, cx: &mut Context<Self>) {
        if self.debugger_is_paused_here() {
            self.send_debug_action(DebugAction::StepIn, cx);
        }
    }

    pub(super) fn debug_step_out(&mut self, cx: &mut Context<Self>) {
        if self.debugger_is_paused_here() {
            self.send_debug_action(DebugAction::StepOut, cx);
        }
    }

    pub(crate) fn render_debugger(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(editor) = self.render_launch_profile_editor(s, cx) {
            return editor;
        }
        let loc = self.ui_locale;
        let workspace = self.effective_workspace_dir();
        let idle = self.debugger.execution.is_none();
        let project = self
            .debugger
            .inventory
            .as_ref()
            .filter(|(root, _)| root == &workspace);
        let system = project
            .map(|(_, system)| *system)
            .or_else(|| self.workspace_project_system());
        let loading = project.is_some_and(|key| self.debugger.loading.contains(key));
        let selected = project
            .filter(|_| !loading)
            .and_then(|key| self.debugger.selected.get(key).cloned());
        let status = match &self.debugger.execution {
            Some(Execution::Building {
                cancelled: false, ..
            }) => loc.pick("正在构建目标…", "Building target…"),
            Some(Execution::Building { .. } | Execution::Adapter { stopping: true, .. }) => {
                loc.pick("正在停止…", "Stopping…")
            }
            Some(Execution::Adapter { running: true, .. }) => loc.pick("正在运行", "Running"),
            Some(Execution::Adapter { .. }) if self.debugger.paused.is_some() => {
                loc.pick("已暂停", "Paused")
            }
            Some(Execution::Adapter { .. }) => loc.pick("正在启动调试器…", "Starting debugger…"),
            None if loading && system == Some(ProjectSystem::Dotnet) => {
                loc.pick("正在读取 .NET 解决方案…", "Loading .NET solution…")
            }
            None if loading && system == Some(ProjectSystem::Cmake) => {
                loc.pick("正在配置 CMake 项目…", "Configuring the CMake project…")
            }
            None if loading => loc.pick("正在读取 Cargo 目标…", "Loading Cargo targets…"),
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
            |id, label, icon, intent, target: Option<LaunchTarget>, cx: &mut Context<Self>| {
                icon_button_sm(id, icon, label, s)
                    .disabled(!idle || target.is_none())
                    .on_press(cx, move |this, _, cx| {
                        if let Some(target) = target.clone() {
                            this.launch_target(target, intent, cx);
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
                        "configure-run-target",
                        ProIcon::Sliders,
                        loc.pick("启动配置", "Launch profiles"),
                        s,
                    )
                    .disabled(selected.is_none())
                    .on_press(cx, {
                        let selected = selected.clone();
                        move |this, window, cx| {
                            if let Some(target) = selected.clone() {
                                this.edit_launch_profiles(target, window, cx);
                            }
                        }
                    }),
                )
                .child(
                    icon_button_sm(
                        "reload-project-targets",
                        ProIcon::Refresh,
                        loc.pick("刷新项目目标", "Refresh project targets"),
                        s,
                    )
                    .disabled(loading || system.is_none())
                    .on_press(cx, move |this, _, cx| {
                        if let Some(system) = system {
                            this.discover_targets(system, None, cx);
                        }
                    }),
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
            .when(!self.ide_active(), |row| {
                row.child(
                    icon_button_sm(
                        "debug-terminal-view",
                        ProIcon::Terminal,
                        loc.pick("返回终端", "Return to terminal"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| {
                        this.show_terminal_instead_of_debugger();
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
                )
            });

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
        if idle && !loading && project.is_some_and(|(_, system)| *system == ProjectSystem::Dotnet) {
            content = content.children(self.render_dotnet_projects(&workspace, s, cx));
        }
        if idle && project.is_none() && !loading {
            content = content.child(
                div()
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(if system.is_some() {
                                loc.pick(
                                    "尚未加载可执行目标 — 点击刷新发现目标或直接启动调试。",
                                    "No runnable targets loaded yet — discover targets or start debugging.",
                                )
                            } else {
                                loc.pick(
                                    "打开 Cargo、CMake、.NET 或 K 项目以发现调试目标。",
                                    "Open a Cargo, CMake, .NET, or K project to discover debug targets.",
                                )
                            }),
                    )
                    .when_some(system, |row, sys| {
                        row.child(
                            soft_button_sm(
                                "debug-discover-now",
                                loc.pick("扫描目标", "Discover targets"),
                                s,
                            )
                            .on_press(cx, move |this, _, cx| {
                                this.discover_targets(sys, None, cx);
                            }),
                        )
                    }),
            );
        }
        if idle && project.is_some() && !loading {
            for (index, target) in self.debugger.targets.iter().enumerate() {
                let target = target.clone();
                let selected = selected
                    .as_ref()
                    .is_some_and(|current| current.matches(&target));
                let root = workspace.clone();
                content = content.child(
                    Tactile::ghost(("project-launch-target", index), s)
                        .w_full()
                        .justify_start()
                        .px(px(8.))
                        .h(px(26.))
                        .lit(selected)
                        .aria(target.label())
                        .child(div().min_w_0().truncate().child(target.label()))
                        .on_press(cx, move |this, window, cx| {
                            if root == this.effective_workspace_dir() {
                                this.remember_launch_target(&root, target.identity(&root));
                                this.debugger
                                    .selected
                                    .insert((root.clone(), target.system()), target.clone());
                                if let Some(intent) = this.debugger.next.take() {
                                    this.launch_target(target.clone(), intent, cx);
                                } else {
                                    this.open_requested_launch_profile(window, cx);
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
            if paused.frame.is_some()
                && let Some(input) = &self.debugger.evaluation_input
            {
                content = content.child(self.render_debug_evaluation(input, s, cx));
            }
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

    fn render_debug_evaluation(
        &self,
        input: &Entity<Editor>,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let evaluation = self.debugger.evaluation.as_ref();
        let waiting = evaluation.is_some_and(|evaluation| evaluation.result.is_none());
        let empty = input.read(cx).value().trim().is_empty();
        let mut section = div().flex().flex_col().gap(px(4.)).mb(px(3.)).child(
            div()
                .flex()
                .gap(px(6.))
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .min_h(px(28.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line_soft)
                        .rounded(px(5.))
                        .child(input.clone()),
                )
                .child(
                    soft_button_sm(
                        "debug-evaluate-expression",
                        if waiting {
                            loc.pick("求值中…", "Evaluating…")
                        } else {
                            loc.pick("求值", "Evaluate")
                        },
                        s,
                    )
                    .disabled(waiting || empty)
                    .on_press(cx, |this, _, cx| this.evaluate_debug_expression(cx)),
                ),
        );
        if let Some(result) = evaluation.and_then(|evaluation| evaluation.result.as_ref()) {
            match result {
                Ok(variable) => {
                    section = section.children(self.render_debug_variables(
                        std::slice::from_ref(variable),
                        "expression".into(),
                        0,
                        s,
                        cx,
                    ));
                }
                Err(error) => {
                    section = section.child(div().text_color(s.pro.red_ink).child(error.clone()));
                }
            }
        }
        section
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

fn debugger_location(workspace: &Path, frame: &DebugFrame) -> Option<SourceLocation> {
    let path = workspace_relative(workspace, frame.path()?.to_str()?)?;
    let utf16_column = crate::ide_language::Language::for_path(&path)
        == Some(crate::ide_language::Language::Csharp);
    Some(SourceLocation {
        path,
        line: frame.line.checked_sub(1)? as usize,
        column: frame.column.saturating_sub(1) as usize,
        utf16_column,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prefs::DesktopMode, workbench::WorkbenchConfig};
    use gpui_kit::component::input::Position;
    use std::time::{Duration, Instant};

    #[::core::prelude::v1::test]
    fn background_ide_breakpoint_leaves_the_kwork_view_in_place() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let project = root.join("project");
        std::fs::create_dir(&project).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: project.clone(),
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
                wb.main_stage_view = MainStageView::AgentSpace;
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.open_debugger(cx);
                let id = Uuid::new_v4();
                wb.debugger.execution = Some(Execution::Adapter {
                    id,
                    workspace: project,
                    mode: DesktopMode::Ide,
                    control: None,
                    running: true,
                    stopping: false,
                });
                wb.set_desktop_mode(DesktopMode::Kwork, window, cx);
                wb.debugger_update(id, DebugUpdate::Paused(DebugPause::default()), window, cx);
                assert_eq!(wb.main_stage_view, MainStageView::AgentSpace);
                assert!(!wb.debugger_visible() && !wb.bottom_terminal_open);
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert!(
                    wb.debugger_visible()
                        && wb.bottom_terminal_open
                        && wb.debugger.paused.is_some()
                );
            })
        });
    }

    #[::core::prelude::v1::test]
    #[ignore = "requires the K toolchain and LLDB launch permission"]
    fn live_klang_workbench_evaluates_an_expression_at_a_breakpoint() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let project = root.join("project");
        let path = Path::new("main.k");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(
            project.join(path),
            "fn main() {\n    let probe_value = 7;\n    let answer = probe_value + 1;\n    print(answer);\n}\n",
        )
        .unwrap();
        let config = WorkbenchConfig {
            workspace_dir: project,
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
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.open_workspace_code_tab(path.to_owned(), cx);
            });
        });
        wait_for_debugger("open the K source", || {
            window.run_until_parked();
            window.update(|_, cx| view.read(cx).source_editor(path).is_some())
        });
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.focus_source_editor(path, window, cx);
                wb.source_editor(path).unwrap().update(cx, |editor, cx| {
                    editor.set_cursor_position(Position::new(2, 4), window, cx);
                });
            });
        });
        window.simulate_keystrokes("f9 f5");
        wait_for_debugger("reach the K breakpoint", || {
            window.run_until_parked();
            window.update(|_, cx| {
                view.read(cx)
                    .debugger
                    .paused
                    .as_ref()
                    .is_some_and(|paused| paused.frame.is_some())
            })
        });
        window.update(|window, cx| {
            let input = view.read(cx).debugger.evaluation_input.clone().unwrap();
            input.update(cx, |editor, cx| editor.focus(window, cx));
        });
        window.simulate_input("probe_value");
        window.simulate_keystrokes("enter");
        wait_for_debugger("evaluate the K expression", || {
            window.run_until_parked();
            window.update(|_, cx| {
                let Some(result) = view
                    .read(cx)
                    .debugger
                    .evaluation
                    .as_ref()
                    .and_then(|evaluation| evaluation.result.as_ref())
                else {
                    return false;
                };
                let variable = result.as_ref().unwrap();
                assert_eq!((&*variable.name, &*variable.value), ("probe_value", "7"));
                true
            })
        });
        window.simulate_keystrokes("f10");
        wait_for_debugger("refresh the frame after stepping", || {
            window.run_until_parked();
            window.update(|_, cx| {
                let wb = view.read(cx);
                wb.debugger.evaluation.is_none()
                    && wb
                        .debugger
                        .paused
                        .as_ref()
                        .and_then(|paused| paused.frames.first())
                        .is_some_and(|frame| frame.line == 4)
            })
        });
        window.simulate_keystrokes("shift-f5");
        wait_for_debugger("stop the K debugger", || {
            window.run_until_parked();
            window.update(|_, cx| view.read(cx).debugger.execution.is_none())
        });
    }

    fn wait_for_debugger(step: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done() {
            assert!(Instant::now() < deadline, "Timed out waiting to {step}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
