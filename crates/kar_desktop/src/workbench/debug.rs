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
        BreakpointSpec, DebugAction, DebugAdapter, DebugCapabilities, DebugControl,
        DebugDisassemblyLine, DebugFrame, DebugMemorySlice, DebugPause, DebugTarget, DebugUpdate,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DebugSubTab {
    #[default]
    Inspect,
    Watch,
    Breakpoints,
    Console,
    ParallelStacks,
    Disassembly,
    Memory,
    Attach,
}

#[derive(Clone, Debug)]
struct WatchEntry {
    id: Uuid,
    expression: String,
    pending_request: Option<Uuid>,
    result: Option<Result<DebugVariable, String>>,
}

#[derive(Clone, Debug)]
struct ReplEntry {
    request: Uuid,
    input: String,
    result: Option<Result<DebugVariable, String>>,
}

#[derive(Default)]
pub(super) struct DebugWorkbench {
    pub(super) visible_in: Option<DesktopMode>,
    inventory: Option<ProjectKey>,
    loading: BTreeSet<ProjectKey>,
    targets: Vec<LaunchTarget>,
    dotnet: Option<DotnetInventory>,
    pub(super) dotnet_settings: BTreeMap<PathBuf, DotnetSettings>,
    show_dotnet_projects: bool,
    selected: BTreeMap<ProjectKey, LaunchTarget>,
    next: Option<Launch>,
    execution: Option<Execution>,
    breakpoints: BTreeMap<SourceKey, BTreeMap<u32, BreakpointSpec>>,
    verified: BTreeMap<SourceKey, BTreeMap<u32, bool>>,
    capabilities: DebugCapabilities,
    exception_filters_enabled: BTreeSet<String>,
    process_pid: Option<u32>,
    paused: Option<DebugPause>,
    children: BTreeMap<i64, Vec<DebugVariable>>,
    evaluation_input: Option<Entity<Editor>>,
    evaluation: Option<DebugEvaluation>,
    watch_input: Option<Entity<Editor>>,
    watch_items: Vec<WatchEntry>,
    repl_input: Option<Entity<Editor>>,
    repl_entries: Vec<ReplEntry>,
    disassembly: Vec<DebugDisassemblyLine>,
    memory: Option<DebugMemorySlice>,
    memory_addr_input: Option<Entity<Editor>>,
    memory_offset: i64,
    active_subtab: DebugSubTab,
    editing_bp: Option<(SourceKey, u32)>,
    bp_cond_input: Option<Entity<Editor>>,
    bp_hit_input: Option<Entity<Editor>>,
    bp_log_input: Option<Entity<Editor>>,
    pending_restart: bool,
    temp_run_to_cursor: Option<(SourceKey, u32)>,
    pub(crate) hot_reload_enabled: bool,
    pub(crate) dotnet_watch_active: bool,
    patch_input: Option<Entity<Editor>>,
    parallel_stacks: Vec<crate::debugger::ThreadStackSnapshot>,
    attach_processes: Vec<crate::debugger::ProcessEntry>,
    attach_filter: String,
    attach_filter_input: Option<Entity<Editor>>,
    attach_adapter: Option<DebugAdapter>,
    core_exe_input: Option<Entity<Editor>>,
    core_dump_input: Option<Entity<Editor>>,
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

    pub(super) fn missing_build_manifest(&mut self, cx: &mut Context<Self>) {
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
                ProjectSystem::Cmake => KarCommand::ConfigureCmake {
                    workspace: root,
                    release: self.ide_active() && self.prefs.ide_build_release,
                },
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
        let mut arguments: Vec<OsString> = [verb, "--color", "never", "--message-format=json"]
            .into_iter()
            .map(OsString::from)
            .collect();
        if self.prefs.ide_build_release && !debug {
            arguments.push("--release".into());
        }
        arguments.extend(target.arguments().into_iter().map(OsString::from));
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
            .map(|((_, path), specs)| {
                (workspace.join(path), specs.values().cloned().collect())
            })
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
                context: "watch",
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

    /// Expose active debug control + current frame ID for Editor Hover DataTips.
    pub(super) fn debug_hover_target(&self) -> Option<(DebugControl, i64)> {
        let Execution::Adapter {
            control: Some(control),
            stopping: false,
            ..
        } = self.debugger.execution.as_ref()?
        else {
            return None;
        };
        let frame = self.debugger.paused.as_ref()?.frame?;
        Some((control.clone(), frame))
    }

    /// Expose currently paused frame `(workspace, rel_path, 1-based line)` for Editor Execution Line Highlight.
    pub(super) fn debug_active_frame_location(&self) -> Option<(PathBuf, PathBuf, u32)> {
        let Execution::Adapter { workspace, .. } = self.debugger.execution.as_ref()? else {
            return None;
        };
        let paused = self.debugger.paused.as_ref()?;
        let frame = paused
            .frames
            .iter()
            .find(|f| Some(f.id) == paused.frame)
            .or_else(|| paused.frames.first())?;
        let rel = workspace_relative(workspace, frame.path()?.to_str()?)?;
        Some((workspace.clone(), rel, frame.line))
    }

    pub(super) fn debug_process_pid(&self) -> Option<u32> {
        self.debugger.process_pid
    }

    pub(super) fn breakpoint_lines_for_overview(&self, key: &SourceKey) -> Vec<(u32, Hsla)> {
        self.debugger
            .breakpoints
            .get(key)
            .into_iter()
            .flat_map(|m| m.values())
            .map(|spec| {
                let color: Hsla = if !spec.enabled {
                    rgb(0x7F848E).into()
                } else if spec.is_logpoint() {
                    rgb(0x61AFEF).into()
                } else if spec.is_conditional() {
                    rgb(0xE5C07B).into()
                } else {
                    rgb(0xE06C75).into()
                };
                (spec.line, color)
            })
            .collect()
    }

    fn ensure_watch_and_repl_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        if self.debugger.watch_input.is_none() {
            let input = cx.new(|cx| {
                let mut ed = Editor::new(loc.pick("添加监视表达式", "Add watch"), InputMode::Single, window, cx);
                ed.set_placeholder(loc.pick("输入表达式并按 Enter 添加到监视…", "Add watch expression…"));
                ed.font_size = FS_UI;
                ed
            });
            cx.subscribe_in(&input, window, |this, _, ev: &EditEvent, window, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    this.add_watch_from_input(window, cx);
                }
            })
            .detach();
            self.debugger.watch_input = Some(input);
        }
        if self.debugger.repl_input.is_none() {
            let input = cx.new(|cx| {
                let mut ed = Editor::new(loc.pick("调试控制台", "Debug console REPL"), InputMode::Single, window, cx);
                ed.set_placeholder(loc.pick("输入表达式或 LLDB/调试命令并按 Enter 执行…", "Evaluate in Immediate Console…"));
                ed.font_size = FS_UI;
                ed
            });
            cx.subscribe_in(&input, window, |this, _, ev: &EditEvent, window, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    this.submit_debug_repl(window, cx);
                }
            })
            .detach();
            self.debugger.repl_input = Some(input);
        }
        if self.debugger.memory_addr_input.is_none() {
            let input = cx.new(|cx| {
                let mut ed = Editor::new(loc.pick("内存地址", "Memory address"), InputMode::Single, window, cx);
                ed.set_placeholder("0x... / &var");
                ed.font_size = FS_UI;
                ed
            });
            cx.subscribe_in(&input, window, |this, _, ev: &EditEvent, _, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    this.request_memory_from_input(true, cx);
                }
            })
            .detach();
            self.debugger.memory_addr_input = Some(input);
        }
    }

    pub(crate) fn add_watch_expression(&mut self, expr: String, cx: &mut Context<Self>) {
        let trimmed = expr.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if !self.debugger.watch_items.iter().any(|w| w.expression == trimmed) {
            self.debugger.watch_items.push(WatchEntry {
                id: Uuid::new_v4(),
                expression: trimmed,
                pending_request: None,
                result: None,
            });
        }
        self.refresh_all_watches(cx);
        cx.notify();
    }

    fn add_watch_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.debugger.watch_input.clone() else {
            return;
        };
        let expr = input.read(cx).value().trim().to_string();
        if expr.is_empty() {
            return;
        }
        input.update(cx, |ed, cx| ed.set_value("", window, cx));
        self.add_watch_expression(expr, cx);
    }

    fn remove_watch(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.debugger.watch_items.retain(|w| w.id != id);
        cx.notify();
    }

    fn refresh_all_watches(&mut self, cx: &mut Context<Self>) {
        let Some(frame) = self.debugger.paused.as_ref().and_then(|p| p.frame) else {
            return;
        };
        let jobs: Vec<(usize, Uuid, String)> = self
            .debugger
            .watch_items
            .iter()
            .enumerate()
            .map(|(i, w)| (i, Uuid::new_v4(), w.expression.clone()))
            .collect();
        for (idx, req_id, expr) in jobs {
            if self.try_send_debug_action(
                DebugAction::Evaluate {
                    request: req_id,
                    frame,
                    expression: expr,
                    context: "watch",
                },
                cx,
            ) {
                if let Some(entry) = self.debugger.watch_items.get_mut(idx) {
                    entry.pending_request = Some(req_id);
                }
            }
        }
    }

    fn submit_debug_repl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(input), Some(frame)) = (
            self.debugger.repl_input.clone(),
            self.debugger.paused.as_ref().and_then(|p| p.frame),
        ) else {
            return;
        };
        let expr = input.read(cx).value().trim().to_string();
        if expr.is_empty() {
            return;
        }
        input.update(cx, |ed, cx| ed.set_value("", window, cx));
        // Support Visual Studio Immediate Window variable mutation: `set <var> = <value>`.
        if let Some(rest) = expr.strip_prefix("set ")
            && let Some((lhs, rhs)) = rest.split_once('=')
        {
            let name = lhs.trim().to_string();
            let value = rhs.trim().to_string();
            let container_ref = self
                .debugger
                .paused
                .as_ref()
                .and_then(|p| {
                    p.scope_refs
                        .iter()
                        .find(|(label, _)| label.to_ascii_lowercase().contains("local"))
                        .or_else(|| p.scope_refs.first())
                        .map(|(_, r)| *r)
                })
                .filter(|&r| r > 0);
            if !name.is_empty() && !value.is_empty() {
                if let Some(container_ref) = container_ref {
                    let request = Uuid::new_v4();
                    if self.try_send_debug_action(
                        DebugAction::SetVariable {
                            request,
                            container_ref,
                            name,
                            value,
                        },
                        cx,
                    ) {
                        self.debugger.repl_entries.push(ReplEntry {
                            request,
                            input: expr,
                            result: None,
                        });
                        if self.debugger.repl_entries.len() > 80 {
                            self.debugger.repl_entries.remove(0);
                        }
                        cx.notify();
                        return;
                    }
                }
            }
        }
        let request = Uuid::new_v4();
        if self.try_send_debug_action(
            DebugAction::Evaluate {
                request,
                frame,
                expression: expr.clone(),
                context: "repl",
            },
            cx,
        ) {
            self.debugger.repl_entries.push(ReplEntry {
                request,
                input: expr,
                result: None,
            });
            if self.debugger.repl_entries.len() > 80 {
                self.debugger.repl_entries.remove(0);
            }
            cx.notify();
        }
    }

    fn request_current_disassembly(&mut self, cx: &mut Context<Self>) {
        let ip_ref = self
            .debugger
            .paused
            .as_ref()
            .and_then(|p| {
                p.frames
                    .iter()
                    .find(|f| Some(f.id) == p.frame)
                    .or_else(|| p.frames.first())
            })
            .and_then(|f| f.instruction_pointer_reference.clone())
            .unwrap_or_else(|| "0x0".into());
        self.send_debug_action(
            DebugAction::Disassemble {
                memory_reference: ip_ref,
                instruction_offset: -4,
                instruction_count: 32,
            },
            cx,
        );
    }

    fn inspect_memory_reference(&mut self, mem_ref: String, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_watch_and_repl_inputs(window, cx);
        self.debugger.memory_offset = 0;
        if let Some(input) = self.debugger.memory_addr_input.clone() {
            input.update(cx, |ed, cx| ed.set_value(mem_ref.clone(), window, cx));
        }
        self.debugger.active_subtab = DebugSubTab::Memory;
        self.send_debug_action(
            DebugAction::ReadMemory {
                memory_reference: mem_ref,
                offset: 0,
                count: 256,
            },
            cx,
        );
        cx.notify();
    }

    fn request_memory_from_input(&mut self, reset_offset: bool, cx: &mut Context<Self>) {
        let Some(input) = self.debugger.memory_addr_input.clone() else {
            return;
        };
        let addr = input.read(cx).value().trim().to_string();
        if addr.is_empty() {
            return;
        }
        if reset_offset {
            self.debugger.memory_offset = 0;
        }
        let offset = self.debugger.memory_offset;
        self.send_debug_action(
            DebugAction::ReadMemory {
                memory_reference: addr,
                offset,
                count: 256,
            },
            cx,
        );
    }

    fn sync_file_breakpoints_to_adapter(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let specs: Vec<BreakpointSpec> = self
            .debugger
            .breakpoints
            .get(key)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        self.debugger.verified.remove(key);
        self.paint_breakpoints(key, cx);
        self.sync_overview_ruler(key, cx);
        if let Some(Execution::Adapter { workspace, .. }) = &self.debugger.execution
            && workspace == &key.0
            && !self.source_is_dirty(&key.1)
        {
            self.send_debug_action(
                DebugAction::Breakpoints {
                    path: key.0.join(&key.1),
                    specs,
                },
                cx,
            );
        }
    }

    fn start_editing_breakpoint(
        &mut self,
        key: SourceKey,
        line: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let spec = self
            .debugger
            .breakpoints
            .get(&key)
            .and_then(|m| m.get(&line))
            .cloned()
            .unwrap_or_else(|| BreakpointSpec::simple(line));
        let loc = self.ui_locale;
        let cond_ed = cx.new(|cx| {
            let mut e = Editor::new(loc.pick("条件表达式", "Condition"), InputMode::Single, window, cx);
            e.set_placeholder("x > 5");
            e.set_value(spec.condition.unwrap_or_default(), window, cx);
            e.font_size = FS_META;
            e
        });
        let hit_ed = cx.new(|cx| {
            let mut e = Editor::new(loc.pick("命中次数", "Hit count"), InputMode::Single, window, cx);
            e.set_placeholder(">= 3");
            e.set_value(spec.hit_condition.unwrap_or_default(), window, cx);
            e.font_size = FS_META;
            e
        });
        let log_ed = cx.new(|cx| {
            let mut e = Editor::new(loc.pick("日志消息（Logpoint）", "Logpoint message"), InputMode::Single, window, cx);
            e.set_placeholder("value = {x}");
            e.set_value(spec.log_message.unwrap_or_default(), window, cx);
            e.font_size = FS_META;
            e
        });
        for ed in [&cond_ed, &hit_ed, &log_ed] {
            cx.subscribe_in(ed, window, |this, _, ev: &EditEvent, _, cx| match *ev {
                EditEvent::Submitted => this.save_editing_breakpoint(cx),
                EditEvent::Escape => {
                    this.debugger.editing_bp = None;
                    cx.notify();
                }
                _ => {}
            })
            .detach();
        }
        cond_ed.update(cx, |e, cx| e.focus(window, cx));
        self.debugger.editing_bp = Some((key, line));
        self.debugger.bp_cond_input = Some(cond_ed);
        self.debugger.bp_hit_input = Some(hit_ed);
        self.debugger.bp_log_input = Some(log_ed);
        cx.notify();
    }

    fn save_editing_breakpoint(&mut self, cx: &mut Context<Self>) {
        let Some((key, line)) = self.debugger.editing_bp.take() else {
            return;
        };
        let cond = self
            .debugger
            .bp_cond_input
            .take()
            .map(|e| e.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty());
        let hit = self
            .debugger
            .bp_hit_input
            .take()
            .map(|e| e.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty());
        let log = self
            .debugger
            .bp_log_input
            .take()
            .map(|e| e.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(spec) = self
            .debugger
            .breakpoints
            .get_mut(&key)
            .and_then(|m| m.get_mut(&line))
        {
            spec.condition = cond;
            spec.hit_condition = hit;
            spec.log_message = log;
        }
        self.sync_file_breakpoints_to_adapter(&key, cx);
        cx.notify();
    }

    pub(crate) fn debug_run_to_cursor(&mut self, cx: &mut Context<Self>) {
        if !self.debugger_is_paused_here() {
            self.notify_toast(
                self.ui_locale.pick(
                    "请先在调试暂停状态使用“运行到光标处”。",
                    "Pause the debugger first to use Run to Cursor.",
                ),
                cx,
            );
            return;
        }
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let line = editor.read(cx).cursor_position().line + 1;
        let key = (self.panel_workspace.clone(), path);
        let already_exists = self
            .debugger
            .breakpoints
            .get(&key)
            .is_some_and(|m| m.contains_key(&line));
        if !already_exists {
            self.debugger
                .breakpoints
                .entry(key.clone())
                .or_default()
                .insert(line, BreakpointSpec::simple(line));
            self.debugger.temp_run_to_cursor = Some((key.clone(), line));
            self.sync_file_breakpoints_to_adapter(&key, cx);
        }
        self.send_debug_action(DebugAction::Continue, cx);
    }

    /// Visual Studio "Set Next Statement" (`⌃⇧F10`): move instruction pointer to active editor line.
    pub(crate) fn debug_set_next_statement(&mut self, cx: &mut Context<Self>) {
        if !self.debugger_is_paused_here() {
            self.notify_toast(
                self.ui_locale.pick(
                    "请先在调试暂停状态使用“设置下一语句”。",
                    "Pause the debugger first to use Set Next Statement.",
                ),
                cx,
            );
            return;
        }
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let line = editor.read(cx).cursor_position().line + 1;
        let abs_path = self.effective_workspace_dir().join(&path);
        if self.try_send_debug_action(
            DebugAction::GotoLine {
                path: abs_path,
                line,
            },
            cx,
        ) {
            self.notify_toast(
                format!(
                    "{} {}:{}",
                    self.ui_locale.pick("已设置下一语句 →", "Set Next Statement →"),
                    path.display(),
                    line
                ),
                cx,
            );
        }
    }

    pub(crate) fn hot_reload_enabled(&self) -> bool {
        self.debugger.hot_reload_enabled
    }

    pub(crate) fn toggle_hot_reload(&mut self, cx: &mut Context<Self>) {
        self.debugger.hot_reload_enabled = !self.debugger.hot_reload_enabled;
        let on = self.debugger.hot_reload_enabled;
        self.notify_toast(
            if on {
                self.ui_locale.pick(
                    "已开启热重载（.NET 支持 dotnet watch 进程内 IL 热补丁；原生调试支持暂停态内存热修补 + 保存增量重建）",
                    "Hot Reload enabled (.NET in-process IL delta via dotnet watch; native paused Edit & Continue + incremental rebuild)",
                )
            } else {
                self.ui_locale.pick("已关闭热重载", "Hot Reload disabled")
            },
            cx,
        );
        cx.notify();
    }

    /// Launch true zero-restart in-process .NET IL Hot Reload (`dotnet watch run --non-interactive`
    /// with `DOTNET_MODIFIABLE_ASSEMBLIES=debug`) in the integrated terminal/output.
    pub(crate) fn start_dotnet_inprocess_hot_reload(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.debugger.hot_reload_enabled = true;
        self.debugger.dotnet_watch_active = true;
        self.run_terminal_command_str(
            "DOTNET_MODIFIABLE_ASSEMBLIES=debug dotnet watch run --non-interactive",
            window,
            cx,
        );
        self.notify_toast(
            self.ui_locale.pick(
                "已启动 .NET 进程内热重载 (dotnet watch IL Delta，保存源码不重启进程)",
                "Started .NET in-process IL Hot Reload (dotnet watch — zero-restart edits)",
            ),
            cx,
        );
        cx.notify();
    }

    /// Apply a Visual Studio Edit & Continue live state patch expression (e.g. `x = 42` or `*ptr = 1`)
    /// directly inside the paused debug process without restarting.
    pub(crate) fn debug_apply_inprocess_patch(&mut self, expr: String, cx: &mut Context<Self>) {
        let trimmed = expr.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(frame) = self.debugger.paused.as_ref().and_then(|p| p.frame) else {
            self.notify_warning(
                self.ui_locale.pick(
                    "请先在断点处暂停后再应用进程内热修补。",
                    "Pause at a breakpoint first to patch live process state.",
                ),
                cx,
            );
            return;
        };
        if self.try_send_debug_action(
            DebugAction::PatchState {
                frame,
                expression: trimmed.clone(),
            },
            cx,
        ) {
            self.notify_toast(
                format!(
                    "{}: `{trimmed}`",
                    self.ui_locale
                        .pick("已应用进程内热修补 (Edit & Continue)", "Applied in-process patch")
                ),
                cx,
            );
        }
    }

    fn ensure_patch_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.debugger.patch_input.is_some() {
            return;
        }
        let loc = self.ui_locale;
        let ed = cx.new(|cx| {
            let mut e = Editor::new("Edit & Continue Patch", InputMode::Single, window, cx);
            e.set_placeholder(loc.pick(
                "进程内热修补 (Edit & Continue)：如 x = 42 或 expr -- count = 0，回车生效且不重启进程",
                "In-process Edit & Continue patch (e.g. x = 42), Enter applies without restart",
            ));
            e.font_size = FS_META;
            e
        });
        cx.subscribe_in(&ed, window, |this, ed, ev: &EditEvent, window, cx| match *ev {
            EditEvent::Changed => cx.notify(),
            EditEvent::Submitted => {
                let expr = ed.read(cx).value().to_string();
                ed.update(cx, |e, cx| e.set_value("", window, cx));
                this.debug_apply_inprocess_patch(expr, cx);
            }
            _ => {}
        })
        .detach();
        self.debugger.patch_input = Some(ed);
    }

    pub(crate) fn maybe_hot_reload_on_save(&mut self, cx: &mut Context<Self>) {
        if self.debugger.hot_reload_enabled
            && !self.debugger.dotnet_watch_active
            && self.debugger_is_running_here()
        {
            self.restart_ide_debug(cx);
        }
    }

    pub(crate) fn request_parallel_stacks(&mut self, cx: &mut Context<Self>) {
        if self.debugger_is_paused_here() {
            self.send_debug_action(DebugAction::FetchAllThreadStacks, cx);
        }
    }

    pub(crate) fn open_attach_to_process(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_ide_debugger(cx);
        self.debugger.active_subtab = DebugSubTab::Attach;
        self.ensure_attach_inputs(window, cx);
        self.refresh_attach_processes(cx);
        cx.notify();
    }

    fn ensure_attach_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        if self.debugger.attach_filter_input.is_none() {
            let ed = cx.new(|cx| {
                let mut e = Editor::new(
                    loc.pick("过滤进程名或 PID", "Filter process name or PID"),
                    InputMode::Single,
                    window,
                    cx,
                );
                e.set_placeholder(loc.pick("搜索进程名 / PID / 参数…", "Search process name, PID, or args…"));
                e.font_size = FS_META;
                e
            });
            cx.subscribe_in(&ed, window, |this, ed, ev: &EditEvent, _, cx| {
                if matches!(ev, EditEvent::Changed) {
                    this.debugger.attach_filter = ed.read(cx).value().to_string();
                    cx.notify();
                }
            })
            .detach();
            self.debugger.attach_filter_input = Some(ed);
        }
        if self.debugger.core_exe_input.is_none() {
            let exe = cx.new(|cx| {
                let mut e = Editor::new("Executable", InputMode::Single, window, cx);
                e.set_placeholder(loc.pick("可执行文件路径 (如 target/debug/app)", "Executable path (e.g. target/debug/app)"));
                e.font_size = FS_META;
                e
            });
            cx.subscribe_in(&exe, window, |this, _, ev: &EditEvent, _, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    this.submit_core_dump_inputs(cx);
                }
            })
            .detach();
            self.debugger.core_exe_input = Some(exe);
        }
        if self.debugger.core_dump_input.is_none() {
            let core = cx.new(|cx| {
                let mut e = Editor::new("Core Dump", InputMode::Single, window, cx);
                e.set_placeholder(loc.pick("Core Dump 路径 (如 /cores/core.1234)", "Core dump path (e.g. /cores/core.1234)"));
                e.font_size = FS_META;
                e
            });
            cx.subscribe_in(&core, window, |this, _, ev: &EditEvent, _, cx| {
                if matches!(ev, EditEvent::Submitted) {
                    this.submit_core_dump_inputs(cx);
                }
            })
            .detach();
            self.debugger.core_dump_input = Some(core);
        }
    }

    fn submit_core_dump_inputs(&mut self, cx: &mut Context<Self>) {
        let exe = self
            .debugger
            .core_exe_input
            .as_ref()
            .map(|e| PathBuf::from(e.read(cx).value().trim()))
            .unwrap_or_default();
        let core = self
            .debugger
            .core_dump_input
            .as_ref()
            .map(|e| PathBuf::from(e.read(cx).value().trim()))
            .unwrap_or_default();
        if !exe.as_os_str().is_empty() && !core.as_os_str().is_empty() {
            self.launch_core_dump_session(exe, core, cx);
        }
    }

    pub(crate) fn refresh_attach_processes(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let procs = cx
                .background_spawn(async move { crate::debugger::list_local_processes() })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.debugger.attach_processes = procs;
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_transient_debug_state(&mut self) {
        self.debugger.paused = None;
        self.debugger.children.clear();
        self.debugger.disassembly.clear();
        self.debugger.memory = None;
        self.debugger.verified.clear();
        self.debugger.parallel_stacks.clear();
        self.debugger.evaluation = None;
        self.debugger.output.clear();
        for item in &mut self.debugger.watch_items {
            item.pending_request = None;
        }
    }

    pub(crate) fn attach_debugger_to_pid(
        &mut self,
        pid: u32,
        process_name: String,
        adapter: DebugAdapter,
        cx: &mut Context<Self>,
    ) {
        if self.debugger.execution.is_some() {
            self.notify_warning(
                self.ui_locale.pick(
                    "请先停止当前调试会话再附加新进程。",
                    "Stop the current debug session before attaching to a process.",
                ),
                cx,
            );
            return;
        }
        let workspace = self.effective_workspace_dir();
        let target = DebugTarget::attach(pid, adapter);
        let id = Uuid::new_v4();
        let bps = self
            .debugger
            .breakpoints
            .iter()
            .filter(|((root, _), _)| root == &workspace)
            .map(|((_, path), specs)| {
                (workspace.join(path), specs.values().cloned().collect())
            })
            .collect();
        self.reset_transient_debug_state();
        self.debugger.execution = Some(Execution::Adapter {
            id,
            workspace: workspace.clone(),
            mode: self.desktop_mode,
            control: None,
            running: true,
            stopping: false,
        });
        self.debugger.process_pid = Some(pid);
        self.debugger.active_subtab = DebugSubTab::Inspect;
        self.debugger.message = Some(format!(
            "{} {process_name} (PID {pid})…",
            self.ui_locale.pick("正在附加到进程", "Attaching to process")
        ));
        self.bridge.send(KarCommand::StartDebugger {
            id,
            workspace,
            target,
            breakpoints: bps,
        });
        cx.notify();
    }

    pub(crate) fn launch_core_dump_session(
        &mut self,
        program: PathBuf,
        core_file: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.debugger.execution.is_some() {
            self.notify_warning(
                self.ui_locale.pick(
                    "请先停止当前调试会话再分析 Core Dump。",
                    "Stop the current debug session before opening a core dump.",
                ),
                cx,
            );
            return;
        }
        let workspace = self.effective_workspace_dir();
        let prog_abs = if program.is_absolute() {
            program
        } else {
            workspace.join(program)
        };
        let core_abs = if core_file.is_absolute() {
            core_file
        } else {
            workspace.join(core_file)
        };
        let target = DebugTarget::core_dump(prog_abs, core_abs.clone());
        let id = Uuid::new_v4();
        self.reset_transient_debug_state();
        self.debugger.process_pid = None;
        self.debugger.execution = Some(Execution::Adapter {
            id,
            workspace: workspace.clone(),
            mode: self.desktop_mode,
            control: None,
            running: false,
            stopping: false,
        });
        self.debugger.active_subtab = DebugSubTab::Inspect;
        self.debugger.message = Some(format!(
            "{} {}…",
            self.ui_locale.pick("正在分析 Core Dump", "Analyzing core dump"),
            core_abs.display()
        ));
        self.bridge.send(KarCommand::StartDebugger {
            id,
            workspace,
            target,
            breakpoints: BTreeMap::new(),
        });
        cx.notify();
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
            DebugUpdate::Capabilities(caps) => {
                self.debugger.capabilities = caps;
            }
            DebugUpdate::ProcessId(pid) => {
                self.debugger.process_pid = Some(pid);
            }
            DebugUpdate::Running => {
                *running = true;
                self.debugger.paused = None;
                self.debugger.children.clear();
                self.debugger.evaluation = None;
                self.debugger.disassembly.clear();
                self.debugger.parallel_stacks.clear();
                self.debugger.memory = None;
                for item in &mut self.debugger.watch_items {
                    item.pending_request = None;
                }
                self.sync_execution_line_markers(cx);
            }
            DebugUpdate::Paused(paused) => {
                *running = false;
                self.debugger.children.clear();
                self.debugger.evaluation = None;
                // Clean up one-shot Run-to-Cursor temporary breakpoint on pause.
                if let Some((temp_key, temp_line)) = self.debugger.temp_run_to_cursor.take() {
                    if let Some(map) = self.debugger.breakpoints.get_mut(&temp_key) {
                        map.remove(&temp_line);
                    }
                    self.sync_file_breakpoints_to_adapter(&temp_key, cx);
                }
                let location = paused
                    .frames
                    .iter()
                    .find(|frame| Some(frame.id) == paused.frame)
                    .and_then(|frame| debugger_location(&root, frame));
                self.debugger.paused = Some(paused);
                self.ensure_debug_evaluation_input(window, cx);
                self.ensure_watch_and_repl_inputs(window, cx);
                self.ensure_patch_input(window, cx);
                self.refresh_all_watches(cx);
                if self.debugger.active_subtab == DebugSubTab::Disassembly {
                    self.request_current_disassembly(cx);
                }
                self.sync_execution_line_markers(cx);
                if mode == self.desktop_mode && root == self.effective_workspace_dir() {
                    self.open_debugger(cx);
                    if let Some(location) = location {
                        self.open_source_at(location, window, cx);
                    }
                }
            }
            DebugUpdate::Children {
                reference,
                start,
                variables,
            } => {
                if start == 0 {
                    self.debugger.children.insert(reference, variables);
                } else {
                    self.debugger
                        .children
                        .entry(reference)
                        .or_default()
                        .extend(variables);
                }
            }
            DebugUpdate::Evaluated { request, result } => {
                if let Some(evaluation) = self
                    .debugger
                    .evaluation
                    .as_mut()
                    .filter(|evaluation| evaluation.request == request)
                {
                    evaluation.result = Some(result.clone());
                }
                if let Some(watch) = self
                    .debugger
                    .watch_items
                    .iter_mut()
                    .find(|w| w.pending_request == Some(request))
                {
                    watch.pending_request = None;
                    watch.result = Some(result.clone());
                }
                if let Some(repl) = self
                    .debugger
                    .repl_entries
                    .iter_mut()
                    .find(|r| r.request == request)
                {
                    repl.result = Some(result);
                }
            }
            DebugUpdate::VariableUpdated {
                request,
                result,
                paused,
            } => {
                if let Some(repl) = self
                    .debugger
                    .repl_entries
                    .iter_mut()
                    .find(|r| r.request == request)
                {
                    repl.result = Some(result);
                }
                if let Some(updated_pause) = paused {
                    self.debugger.paused = Some(updated_pause);
                    self.debugger.children.clear();
                    self.refresh_all_watches(cx);
                }
            }
            DebugUpdate::Disassembly(lines) => {
                self.debugger.disassembly = lines;
            }
            DebugUpdate::Memory(slice) => {
                self.debugger.memory = Some(slice);
            }
            DebugUpdate::AllThreadStacks(stacks) => {
                self.debugger.parallel_stacks = stacks;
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
                self.debugger.process_pid = None;
                self.debugger.children.clear();
                self.debugger.evaluation = None;
                self.debugger.disassembly.clear();
                self.debugger.parallel_stacks.clear();
                self.debugger.memory = None;
                for item in &mut self.debugger.watch_items {
                    item.pending_request = None;
                }
                if let Some((temp_key, temp_line)) = self.debugger.temp_run_to_cursor.take() {
                    if let Some(map) = self.debugger.breakpoints.get_mut(&temp_key) {
                        map.remove(&temp_line);
                    }
                    self.paint_breakpoints(&temp_key, cx);
                    self.sync_overview_ruler(&temp_key, cx);
                }
                self.sync_execution_line_markers(cx);
                self.debugger.message = Some(match result {
                    Ok(Some(exit)) => format!("{} {exit}", loc.pick("进程退出", "Process exited")),
                    Ok(None) => loc.pick("调试已结束。", "Debug session ended.").into(),
                    Err(error) => error,
                });
                if self.debugger.pending_restart {
                    self.debugger.pending_restart = false;
                    self.debug_or_continue(cx);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_source_breakpoint(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let line = editor.read(cx).cursor_position().line + 1;
        let key = (self.panel_workspace.clone(), path);
        let map = self.debugger.breakpoints.entry(key.clone()).or_default();
        if map.remove(&line).is_none() {
            map.insert(line, BreakpointSpec::simple(line));
        }
        self.sync_file_breakpoints_to_adapter(&key, cx);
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
            if let Some(specs) = self.debugger.breakpoints.remove(&key) {
                self.debugger
                    .breakpoints
                    .entry(destination)
                    .or_default()
                    .extend(specs);
            }
        }
    }

    pub(super) fn paint_breakpoints(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let Some(document) = self.source_documents.get(key) else {
            return;
        };
        let pal = StudioPalette::get(cx);
        let editor = document.editor.read(cx);
        let marks = self
            .debugger
            .breakpoints
            .get(key)
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(|spec| {
                let row = (spec.line.saturating_sub(1)) as usize;
                if row >= editor.text().lines_len() {
                    return None;
                }
                let start = editor.text().line_start_offset(row);
                let end = editor.text().line_end_offset(row).max(start);
                let verified = self
                    .debugger
                    .verified
                    .get(key)
                    .and_then(|states| states.get(&spec.line));
                let base_color = if !spec.enabled {
                    pal.muted.opacity(0.45)
                } else if spec.is_logpoint() {
                    pal.pro.accent_info
                } else if spec.is_conditional() {
                    pal.pro.amber_ink
                } else {
                    pal.pro.red_ink
                };
                let final_color = if spec.enabled && verified == Some(&false) {
                    base_color.opacity(0.42)
                } else {
                    base_color
                };
                Some(GutterDecoration::new(start..end).with_color(final_color))
            })
            .collect();
        document.breakpoint_markers.set(marks, cx);
    }

    pub(super) fn track_edited_breakpoints(&mut self, key: &SourceKey, cx: &App) {
        let Some(document) = self.source_documents.get(key) else {
            return;
        };
        let Some(existing) = self.debugger.breakpoints.get_mut(key) else {
            return;
        };
        let mut remaining_old: Vec<BreakpointSpec> = existing.values().cloned().collect();
        let editor = document.editor.read(cx);
        let new_lines: Vec<u32> = document
            .breakpoint_markers
            .get_ranges(cx)
            .into_iter()
            .map(|range| editor.text().offset_to_position(range.start).line + 1)
            .collect();
        let mut rebuilt = BTreeMap::new();
        for line in new_lines {
            let best_idx = remaining_old
                .iter()
                .enumerate()
                .min_by_key(|(_, spec)| spec.line.abs_diff(line))
                .map(|(i, _)| i);
            let mut spec = match best_idx {
                Some(i) => remaining_old.remove(i),
                None => BreakpointSpec::simple(line),
            };
            spec.line = line;
            rebuilt.insert(line, spec);
        }
        *existing = rebuilt;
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
        self.ide_surface.bottom_extra_panel = None;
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
            self.debugger.pending_restart = true;
            self.stop_debugger(cx);
        } else {
            self.debug_or_continue(cx);
        }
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
            self.sync_overview_ruler(&key, cx);
            if let Some(Execution::Adapter {
                workspace: active_ws,
                ..
            }) = &self.debugger.execution
                && active_ws == &key.0
            {
                self.send_debug_action(
                    DebugAction::Breakpoints {
                        path: key.0.join(&key.1),
                        specs: Vec::new(),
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
                            0u8,
                            actionable,
                        ),
                        (
                            "debug-pause",
                            ProIcon::Pause,
                            loc.pick("暂停", "Pause"),
                            1u8,
                            active,
                        ),
                        (
                            "debug-next",
                            ProIcon::ArrowRight,
                            loc.pick("单步跳过 · F10", "Step over · F10"),
                            2u8,
                            actionable,
                        ),
                        (
                            "debug-in",
                            ProIcon::ArrowDown,
                            loc.pick("单步进入 · F11", "Step in · F11"),
                            3u8,
                            actionable,
                        ),
                        (
                            "debug-out",
                            ProIcon::ArrowUp,
                            loc.pick("单步跳出 · ⇧F11", "Step out · Shift+F11"),
                            4u8,
                            actionable,
                        ),
                    ]
                    .map(|(id, icon, label, kind, enabled)| {
                        icon_button_sm(id, icon, label, s)
                            .disabled(!enabled)
                            .on_press(cx, move |this, _, cx| {
                                let act = match kind {
                                    0 => DebugAction::Continue,
                                    1 => DebugAction::Pause,
                                    2 => DebugAction::Next,
                                    3 => DebugAction::StepIn,
                                    _ => DebugAction::StepOut,
                                };
                                this.send_debug_action(act, cx)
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
        let subtab = self.debugger.active_subtab;
        let bp_count: usize = self
            .debugger
            .breakpoints
            .iter()
            .filter(|((root, _), _)| root == &workspace)
            .map(|(_, m)| m.len())
            .sum();
        let watch_count = self.debugger.watch_items.len();
        let subtab_bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(4.))
            .pb(px(4.))
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                Tactile::ghost("debug-subtab-inspect", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::Inspect)
                    .child(loc.pick("调用栈与变量", "Variables & Stack"))
                    .on_press(cx, |this, _, cx| {
                        this.debugger.active_subtab = DebugSubTab::Inspect;
                        cx.notify();
                    }),
            )
            .child(
                Tactile::ghost("debug-subtab-watch", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::Watch)
                    .child(if watch_count > 0 {
                        format!("{} ({watch_count})", loc.pick("监视", "Watch"))
                    } else {
                        loc.pick("监视", "Watch").to_string()
                    })
                    .on_press(cx, |this, window, cx| {
                        this.ensure_watch_and_repl_inputs(window, cx);
                        this.debugger.active_subtab = DebugSubTab::Watch;
                        this.refresh_all_watches(cx);
                        cx.notify();
                    }),
            )
            .child(
                Tactile::ghost("debug-subtab-breakpoints", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::Breakpoints)
                    .child(if bp_count > 0 {
                        format!("{} ({bp_count})", loc.pick("断点", "Breakpoints"))
                    } else {
                        loc.pick("断点", "Breakpoints").to_string()
                    })
                    .on_press(cx, |this, _, cx| {
                        this.debugger.active_subtab = DebugSubTab::Breakpoints;
                        cx.notify();
                    }),
            )
            .child(
                Tactile::ghost("debug-subtab-console", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::Console)
                    .child(loc.pick("即时控制台", "Console REPL"))
                    .on_press(cx, |this, window, cx| {
                        this.ensure_watch_and_repl_inputs(window, cx);
                        this.debugger.active_subtab = DebugSubTab::Console;
                        cx.notify();
                    }),
            )
            .child(
                Tactile::ghost("debug-subtab-stacks", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::ParallelStacks)
                    .child(loc.pick("并行堆栈", "Parallel Stacks"))
                    .on_press(cx, |this, _, cx| {
                        this.debugger.active_subtab = DebugSubTab::ParallelStacks;
                        this.request_parallel_stacks(cx);
                        cx.notify();
                    }),
            )
            .child(
                Tactile::ghost("debug-subtab-disasm", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::Disassembly)
                    .child(loc.pick("反汇编", "Disassembly"))
                    .on_press(cx, |this, _, cx| {
                        this.debugger.active_subtab = DebugSubTab::Disassembly;
                        if this.debugger.paused.is_some() {
                            this.request_current_disassembly(cx);
                        }
                        cx.notify();
                    }),
            )
            .child(
                Tactile::ghost("debug-subtab-memory", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::Memory)
                    .child(loc.pick("内存", "Memory"))
                    .on_press(cx, |this, window, cx| {
                        this.ensure_watch_and_repl_inputs(window, cx);
                        this.debugger.active_subtab = DebugSubTab::Memory;
                        cx.notify();
                    }),
            )
            .child(
                Tactile::ghost("debug-subtab-attach", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(subtab == DebugSubTab::Attach)
                    .child(loc.pick("附加进程 / Dump", "Attach / Core Dump"))
                    .on_press(cx, |this, window, cx| {
                        this.open_attach_to_process(window, cx);
                    }),
            )
            .child(div().flex_1())
            .when(self.debugger.dotnet.is_some(), |bar| {
                bar.child(
                    Tactile::ghost("debug-dotnet-watch-hot-reload", s)
                        .h(px(22.))
                        .px(px(7.))
                        .lit(self.debugger.dotnet_watch_active)
                        .ink(
                            if self.debugger.dotnet_watch_active {
                                s.pro.green_ink
                            } else {
                                s.primary
                            },
                            s.ink,
                        )
                        .child(loc.pick("⚡ .NET 进程内热重载", "⚡ .NET IL Hot Reload"))
                        .on_press(cx, |this, window, cx| {
                            this.start_dotnet_inprocess_hot_reload(window, cx);
                        }),
                )
            })
            .child(
                Tactile::ghost("debug-hot-reload-toggle", s)
                    .h(px(22.))
                    .px(px(7.))
                    .lit(self.debugger.hot_reload_enabled)
                    .ink(
                        if self.debugger.hot_reload_enabled {
                            s.pro.amber_ink
                        } else {
                            s.muted
                        },
                        s.ink,
                    )
                    .child(if self.debugger.hot_reload_enabled {
                        loc.pick("热重载 ●", "Hot Reload ●")
                    } else {
                        loc.pick("热重载", "Hot Reload")
                    })
                    .on_press(cx, |this, _, cx| this.toggle_hot_reload(cx)),
            );
        content = content.child(subtab_bar);

        match subtab {
            DebugSubTab::Inspect => {
                if let Some(paused) = &self.debugger.paused {
                    content = content.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(div().text_color(s.muted).child(format!(
                                "{} · {}",
                                loc.pick("暂停原因", "Stopped"),
                                paused.reason
                            )))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        soft_button_sm(
                                            "debug-set-next-stmt-btn",
                                            loc.pick("设置下一语句", "Set Next Stmt"),
                                            s,
                                        )
                                        .on_press(cx, |this, _, cx| {
                                            this.debug_set_next_statement(cx)
                                        }),
                                    )
                                    .child(
                                        soft_button_sm(
                                            "debug-run-to-cursor-btn",
                                            loc.pick("运行到光标", "Run to Cursor"),
                                            s,
                                        )
                                        .on_press(cx, |this, _, cx| this.debug_run_to_cursor(cx)),
                                    ),
                            ),
                    );
                    if paused.frame.is_some()
                        && let Some(input) = &self.debugger.evaluation_input
                    {
                        content = content.child(self.render_debug_evaluation(input, s, cx));
                    }
                    if paused.frame.is_some()
                        && let Some(patch_input) = &self.debugger.patch_input
                    {
                        let patch_ed = patch_input.clone();
                        let patch_empty = patch_input.read(cx).value().trim().is_empty();
                        content = content.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .mb(px(3.))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.pro.amber_ink)
                                        .child(loc.pick("热修补:", "Patch:")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(26.))
                                        .px(px(7.))
                                        .flex()
                                        .items_center()
                                        .bg(s.card)
                                        .border_1()
                                        .border_color(s.line_soft)
                                        .rounded(px(5.))
                                        .child(div().flex_1().min_w_0().h_full().child(patch_input.clone())),
                                )
                                .child(
                                    soft_button_sm(
                                        "debug-inprocess-patch-apply",
                                        loc.pick("⚡ 进程内应用", "⚡ Patch Live"),
                                        s,
                                    )
                                    .disabled(patch_empty)
                                    .on_press(cx, move |this, window, cx| {
                                        let expr = patch_ed.read(cx).value().to_string();
                                        patch_ed.update(cx, |e, cx| e.set_value("", window, cx));
                                        this.debug_apply_inprocess_patch(expr, cx);
                                    }),
                                ),
                        );
                    }
                    if paused.threads.len() > 1 {
                        let mut thread_row = div().flex().flex_wrap().gap(px(4.));
                        for thread in &paused.threads {
                            let id = thread.id;
                            thread_row = thread_row.child(
                                soft_button_sm(
                                    ("debug-thread", id as usize),
                                    thread.name.clone(),
                                    s,
                                )
                                .lit(paused.thread == Some(id))
                                .on_press(cx, move |this, _, cx| {
                                    this.send_debug_action(DebugAction::Thread(id), cx)
                                }),
                            );
                        }
                        content = content.child(thread_row);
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
                                format!(
                                    "{} · {}:{}",
                                    frame.name,
                                    file.to_string_lossy(),
                                    frame.line
                                )
                            }
                            None => frame.name.clone(),
                        };
                        let frame_loc = debugger_location(&workspace, frame);
                        content = content.child(
                            Tactile::ghost(("debug-frame", id as usize), s)
                                .w_full()
                                .justify_start()
                                .px(px(8.))
                                .h(px(24.))
                                .lit(paused.frame == Some(id))
                                .aria(label.clone())
                                .child(div().min_w_0().truncate().child(label))
                                .on_press(cx, move |this, window, cx| {
                                    this.send_debug_action(DebugAction::Frame(id), cx);
                                    if let Some(loc_jump) = frame_loc.clone() {
                                        this.open_source_at(loc_jump, window, cx);
                                    }
                                }),
                        );
                    }
                    for (scope_index, (scope, variables)) in paused.scopes.iter().enumerate() {
                        content = content
                            .child(
                                div()
                                    .pt(px(4.))
                                    .text_color(s.muted)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(scope.clone()),
                            )
                            .children(self.render_debug_variables(
                                variables,
                                scope_index.to_string(),
                                0,
                                s,
                                cx,
                            ));
                    }
                    for (lazy_idx, (scope_name, scope_ref)) in paused.lazy_scopes.iter().enumerate()
                    {
                        let reference = *scope_ref;
                        let loaded = self.debugger.children.get(&reference);
                        content = content.child(
                            Tactile::ghost(("debug-lazy-scope", lazy_idx), s)
                                .h(px(22.))
                                .w_full()
                                .justify_start()
                                .child(pro_icon(
                                    if loaded.is_some() {
                                        ProIcon::ChevronDown
                                    } else {
                                        ProIcon::ChevronRight
                                    },
                                    10.,
                                    s.muted,
                                ))
                                .child(div().text_color(s.muted).child(scope_name.clone()))
                                .on_press(cx, move |this, _, cx| {
                                    if this.debugger.children.remove(&reference).is_some() {
                                        cx.notify();
                                    } else {
                                        this.send_debug_action(
                                            DebugAction::Expand {
                                                reference,
                                                start: 0,
                                                count: 100,
                                            },
                                            cx,
                                        );
                                    }
                                }),
                        );
                        if let Some(items) = loaded {
                            content = content.children(self.render_debug_variables(
                                items,
                                format!("lazy-{lazy_idx}"),
                                1,
                                s,
                                cx,
                            ));
                        }
                    }
                }
                if !self.debugger.output.is_empty() {
                    content = content
                        .child(
                            div()
                                .pt(px(6.))
                                .text_color(s.muted)
                                .child(loc.pick("调试输出", "Debug output")),
                        )
                        .child(
                            div()
                                .font_family(mono_font(cx))
                                .child(self.debugger.output.clone()),
                        );
                }
            }
            DebugSubTab::Watch => {
                content = content.child(self.render_debug_watch_tab(s, cx));
            }
            DebugSubTab::Breakpoints => {
                content = content.child(self.render_debug_breakpoints_tab(&workspace, s, cx));
            }
            DebugSubTab::Console => {
                content = content.child(self.render_debug_console_tab(s, cx));
            }
            DebugSubTab::ParallelStacks => {
                content = content.child(self.render_debug_parallel_stacks_tab(s, cx));
            }
            DebugSubTab::Disassembly => {
                content = content.child(self.render_debug_disassembly_tab(s, cx));
            }
            DebugSubTab::Memory => {
                content = content.child(self.render_debug_memory_tab(s, cx));
            }
            DebugSubTab::Attach => {
                content = content.child(self.render_debug_attach_tab(s, cx));
            }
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

    fn render_debug_parallel_stacks_tab(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let active_tid = self.debugger.paused.as_ref().and_then(|p| p.thread);
        let columns = crate::debugger::group_parallel_stacks(&self.debugger.parallel_stacks);
        let mut root = div().flex().flex_col().gap(px(8.)).pt(px(4.));
        root = root.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(format!(
                            "{}: {} {}",
                            loc.pick("并行线程堆栈视图", "Parallel Stacks"),
                            self.debugger.parallel_stacks.len(),
                            loc.pick("个线程", "threads")
                        )),
                )
                .child(
                    soft_button_sm(
                        "debug-refresh-parallel-stacks",
                        loc.pick("刷新全部线程栈", "Refresh All Thread Stacks"),
                        s,
                    )
                    .disabled(self.debugger.paused.is_none())
                    .on_press(cx, |this, _, cx| this.request_parallel_stacks(cx)),
                ),
        );
        if columns.is_empty() {
            return root.child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "在断点暂停时点击“刷新全部线程栈”，按相同调用前缀聚合所有并发线程。",
                        "Pause at a breakpoint and click Refresh to cluster concurrent threads by shared call frames.",
                    )),
            );
        }
        let mut grid = div()
            .id("parallel-stacks-columns")
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(8.))
            .overflow_x_scroll();
        let ws_root = self.effective_workspace_dir();
        for (col_idx, col) in columns.into_iter().enumerate() {
            let contains_active = active_tid.is_some_and(|t| col.thread_ids.contains(&t));
            let first_tid = col.thread_ids.first().copied().unwrap_or(1);
            let mut card = div()
                .w(px(240.))
                .flex_none()
                .rounded(px(6.))
                .border_1()
                .border_color(if contains_active {
                    s.primary
                } else {
                    s.line_soft
                })
                .bg(s.card)
                .p(px(7.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if contains_active { s.primary } else { s.ink })
                                .child(format!(
                                    "{} {} · {}",
                                    col.thread_ids.len(),
                                    loc.pick("线程", "thr"),
                                    col.top_frame_label
                                )),
                        )
                        .child(
                            div()
                                .flex_none()
                                .max_w(px(90.))
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(s.muted)
                                .child(col.thread_names.join(", ")),
                        ),
                );
            for (f_idx, frame) in col.frames.iter().take(12).enumerate() {
                let fid = frame.id;
                let fname = frame.name.clone();
                let jump_loc = debugger_location(&ws_root, frame);
                let loc_lbl = frame
                    .path()
                    .and_then(Path::file_name)
                    .map(|n| format!("{}:{}", n.to_string_lossy(), frame.line))
                    .unwrap_or_else(|| format!("L{}", frame.line));
                card = card.child(
                    Tactile::ghost(("pstack-frame", col_idx * 100 + f_idx), s)
                        .w_full()
                        .h(px(22.))
                        .px(px(5.))
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(px(11.))
                                .text_color(s.ink)
                                .child(fname),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(mono_font(cx))
                                .text_size(px(10.))
                                .text_color(s.muted)
                                .child(loc_lbl),
                        )
                        .on_press(cx, move |this, window, cx| {
                            this.send_debug_action(DebugAction::Thread(first_tid), cx);
                            this.send_debug_action(DebugAction::Frame(fid), cx);
                            if let Some(loc) = jump_loc.clone() {
                                this.open_source_at(loc, window, cx);
                            }
                            this.debugger.active_subtab = DebugSubTab::Inspect;
                            cx.notify();
                        }),
                );
            }
            grid = grid.child(card);
        }
        root.child(grid)
    }

    fn render_debug_attach_tab(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = self.ui_locale;
        let adapter = self.debugger.attach_adapter.unwrap_or(DebugAdapter::Lldb);
        let q = self.debugger.attach_filter.trim().to_ascii_lowercase();
        let filtered: Vec<&crate::debugger::ProcessEntry> = self
            .debugger
            .attach_processes
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_ascii_lowercase().contains(&q)
                    || p.pid.to_string().contains(&q)
                    || p.args.to_ascii_lowercase().contains(&q)
            })
            .take(40)
            .collect();

        let mut col = div().flex().flex_col().gap(px(8.)).pt(px(4.));
        // Header: search + adapter toggle + refresh
        let mut bar = div().flex().items_center().flex_wrap().gap(px(6.));
        if let Some(ed) = self.debugger.attach_filter_input.clone() {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w(px(140.))
                    .h(px(26.))
                    .px(px(7.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(s.line_soft)
                    .bg(s.card)
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().h_full().child(ed)),
            );
        }
        bar = bar
            .child(
                soft_button_sm("attach-adapter-lldb", "LLDB (Native)", s)
                    .lit(adapter == DebugAdapter::Lldb)
                    .on_press(cx, |this, _, cx| {
                        this.debugger.attach_adapter = Some(DebugAdapter::Lldb);
                        cx.notify();
                    }),
            )
            .child(
                soft_button_sm("attach-adapter-dotnet", ".NET CoreDbg", s)
                    .lit(adapter == DebugAdapter::NetCoreDbg)
                    .on_press(cx, |this, _, cx| {
                        this.debugger.attach_adapter = Some(DebugAdapter::NetCoreDbg);
                        cx.notify();
                    }),
            )
            .child(
                soft_button_sm("attach-refresh-procs", loc.pick("刷新进程", "Refresh"), s)
                    .on_press(cx, |this, _, cx| this.refresh_attach_processes(cx)),
            );
        col = col.child(bar);

        // Live process table
        let mut list = div().flex().flex_col().gap(px(2.));
        for (idx, proc_row) in filtered.into_iter().enumerate() {
            let pid = proc_row.pid;
            let pname = proc_row.name.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .px(px(7.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .bg(s.card)
                    .child(
                        div()
                            .w(px(60.))
                            .flex_none()
                            .font_family(mono_font(cx))
                            .text_size(px(11.))
                            .text_color(s.primary)
                            .child(format!("{pid}")),
                    )
                    .child(
                        div()
                            .w(px(150.))
                            .flex_none()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(11.5))
                            .text_color(s.ink)
                            .child(proc_row.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font(cx))
                            .text_size(px(10.5))
                            .text_color(s.muted)
                            .child(proc_row.args.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(mono_font(cx))
                            .text_size(px(10.5))
                            .text_color(s.muted)
                            .child(format!("{:.1}% · {:.0}MB", proc_row.cpu_pct, proc_row.rss_mb)),
                    )
                    .child(
                        soft_button_sm(("attach-pid-btn", idx), loc.pick("附加", "Attach"), s)
                            .disabled(self.debugger.execution.is_some())
                            .on_press(cx, move |this, _, cx| {
                                this.attach_debugger_to_pid(pid, pname.clone(), adapter, cx);
                            }),
                    ),
            );
        }
        col = col.child(list);

        // Core Dump Post-Mortem Analysis launcher
        if let (Some(exe_ed), Some(core_ed)) = (
            self.debugger.core_exe_input.clone(),
            self.debugger.core_dump_input.clone(),
        ) {
            let exe_ref = exe_ed.clone();
            let core_ref = core_ed.clone();
            col = col.child(
                div()
                    .mt(px(4.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(s.line_soft)
                    .bg(s.card)
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick(
                                "Core Dump 事后崩溃分析 (LLDB)",
                                "Core Dump Post-Mortem Analysis (LLDB)",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .h(px(26.))
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(s.line_soft)
                                    .bg(s.surface)
                                    .flex()
                                    .items_center()
                                    .child(div().flex_1().min_w_0().h_full().child(exe_ed)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .h(px(26.))
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(s.line_soft)
                                    .bg(s.surface)
                                    .flex()
                                    .items_center()
                                    .child(div().flex_1().min_w_0().h_full().child(core_ed)),
                            )
                            .child(
                                soft_button_sm(
                                    "debug-open-coredump",
                                    loc.pick("分析 Dump", "Open Dump"),
                                    s,
                                )
                                .disabled(self.debugger.execution.is_some())
                                .on_press(cx, move |this, _, cx| {
                                    let exe = PathBuf::from(exe_ref.read(cx).value().trim());
                                    let core = PathBuf::from(core_ref.read(cx).value().trim());
                                    if !exe.as_os_str().is_empty() && !core.as_os_str().is_empty() {
                                        this.launch_core_dump_session(exe, core, cx);
                                    }
                                }),
                            ),
                    ),
            );
        }
        col
    }

    fn render_debug_watch_tab(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = self.ui_locale;
        let mut col = div().flex().flex_col().gap(px(6.)).pt(px(4.));
        if let Some(input) = &self.debugger.watch_input {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(26.))
                            .px(px(7.))
                            .flex()
                            .items_center()
                            .bg(s.card)
                            .border_1()
                            .border_color(s.line_soft)
                            .rounded(px(5.))
                            .child(div().flex_1().min_w_0().h_full().child(input.clone())),
                    )
                    .child(
                        soft_button_sm("debug-watch-add", loc.pick("+ 添加监视", "+ Add Watch"), s)
                            .on_press(cx, |this, window, cx| this.add_watch_from_input(window, cx)),
                    )
                    .child(
                        soft_button_sm("debug-watch-refresh", loc.pick("刷新", "Refresh"), s)
                            .disabled(self.debugger.paused.is_none())
                            .on_press(cx, |this, _, cx| this.refresh_all_watches(cx)),
                    ),
            );
        }
        if self.debugger.watch_items.is_empty() {
            col = col.child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "暂无监视表达式。添加后每次断点暂停或切换栈帧会自动刷新求值。",
                        "No watch expressions. Added watches auto-refresh on every stop and frame change.",
                    )),
            );
        } else {
            for (idx, item) in self.debugger.watch_items.iter().enumerate() {
                let watch_id = item.id;
                let row_head = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .bg(s.card)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono_font(cx))
                            .text_size(px(FS_META))
                            .truncate()
                            .child(match (&item.pending_request, &item.result) {
                                (Some(_), _) => format!("{} = …", item.expression),
                                (None, Some(Ok(v))) => {
                                    let ty = v
                                        .type_name
                                        .as_deref()
                                        .map(|t| format!(" ({t})"))
                                        .unwrap_or_default();
                                    format!("{} = {}{ty}", item.expression, v.value)
                                }
                                (None, Some(Err(err))) => format!("{} -> {err}", item.expression),
                                (None, None) => format!(
                                    "{} ({})",
                                    item.expression,
                                    loc.pick("等待暂停", "not paused")
                                ),
                            }),
                    )
                    .child(
                        Tactile::ghost(("watch-rm", idx), s)
                            .size(px(20.))
                            .justify_center()
                            .child(pro_icon(ProIcon::Close, 10., s.muted))
                            .on_press(cx, move |this, _, cx| this.remove_watch(watch_id, cx)),
                    );
                col = col.child(row_head);
                if let Some(Ok(v)) = &item.result
                    && v.variables_reference > 0
                {
                    col = col.children(self.render_debug_variables(
                        std::slice::from_ref(v),
                        format!("watch-{idx}"),
                        1,
                        s,
                        cx,
                    ));
                }
            }
        }
        col
    }

    fn render_debug_breakpoints_tab(
        &self,
        workspace: &Path,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let mut col = div().flex().flex_col().gap(px(6.)).pt(px(4.));

        // Exception breakpoints toggles (when adapter advertises filters).
        if !self.debugger.capabilities.exception_filters.is_empty() {
            let mut ex_row = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick("异常中断:", "Break on exceptions:")),
                );
            for (idx, (filter_id, label)) in
                self.debugger.capabilities.exception_filters.iter().enumerate()
            {
                let active = self.debugger.exception_filters_enabled.contains(filter_id);
                let fid = filter_id.clone();
                ex_row = ex_row.child(
                    soft_button_sm(
                        ("debug-ex-filter", idx),
                        if label.is_empty() {
                            filter_id.clone()
                        } else {
                            label.clone()
                        },
                        s,
                    )
                    .lit(active)
                    .on_press(cx, move |this, _, cx| {
                        if !this.debugger.exception_filters_enabled.remove(&fid) {
                            this.debugger.exception_filters_enabled.insert(fid.clone());
                        }
                        let filters: Vec<String> = this
                            .debugger
                            .exception_filters_enabled
                            .iter()
                            .cloned()
                            .collect();
                        this.send_debug_action(DebugAction::SetExceptionBreakpoints(filters), cx);
                        cx.notify();
                    }),
                );
            }
            col = col.child(ex_row);
        }

        let entries: Vec<(SourceKey, BreakpointSpec)> = self
            .debugger
            .breakpoints
            .iter()
            .filter(|((root, _), _)| root == workspace)
            .flat_map(|(k, map)| map.values().map(move |spec| (k.clone(), spec.clone())))
            .collect();

        if entries.is_empty() {
            col = col.child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "当前工作区尚无断点。按 F9 / ⌘F8 在代码行添加，支持条件断点、命中次数与日志点。",
                        "No breakpoints in this workspace. Press F9 / ⌘F8 to add one, then configure conditions, hit counts, or logpoints here.",
                    )),
            );
            return col;
        }

        col = col.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(format!("{} {}", entries.len(), loc.pick("个断点", "breakpoints"))),
                )
                .child(
                    soft_button_sm("debug-bp-clear-all", loc.pick("清除全部", "Clear All"), s)
                        .on_press(cx, |this, _, cx| this.clear_workspace_breakpoints(cx)),
                ),
        );

        for (idx, (key, spec)) in entries.into_iter().enumerate() {
            let line = spec.line;
            let k_toggle = key.clone();
            let k_jump = key.clone();
            let k_edit = key.clone();
            let k_del = key.clone();
            let dot_color = if !spec.enabled {
                s.muted.opacity(0.45)
            } else if spec.is_logpoint() {
                s.pro.accent_info
            } else if spec.is_conditional() {
                s.pro.amber_ink
            } else {
                s.pro.red_ink
            };
            let mut meta_parts = Vec::new();
            if let Some(c) = spec.condition.as_deref() {
                meta_parts.push(format!("if {c}"));
            }
            if let Some(h) = spec.hit_condition.as_deref() {
                meta_parts.push(format!("hit {h}"));
            }
            if let Some(l) = spec.log_message.as_deref() {
                meta_parts.push(format!("log \"{l}\""));
            }
            let meta = meta_parts.join(" · ");
            let is_editing = self.debugger.editing_bp.as_ref() == Some(&(key.clone(), line));

            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .bg(s.card)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Tactile::ghost(("bp-enable", idx), s)
                                    .size(px(20.))
                                    .justify_center()
                                    .child(div().size(px(8.)).rounded_full().bg(dot_color))
                                    .on_press(cx, move |this, _, cx| {
                                        if let Some(sp) = this
                                            .debugger
                                            .breakpoints
                                            .get_mut(&k_toggle)
                                            .and_then(|m| m.get_mut(&line))
                                        {
                                            sp.enabled = !sp.enabled;
                                        }
                                        this.sync_file_breakpoints_to_adapter(&k_toggle, cx);
                                        cx.notify();
                                    }),
                            )
                            .child(
                                Tactile::ghost(("bp-jump", idx), s)
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(22.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_font(cx))
                                            .text_size(px(FS_META))
                                            .child(format!("{}:{}", key.1.display(), line)),
                                    )
                                    .on_press(cx, move |this, window, cx| {
                                        this.open_source_at(
                                            SourceLocation {
                                                path: k_jump.1.clone(),
                                                line: line.saturating_sub(1) as usize,
                                                column: 0,
                                                utf16_column: false,
                                            },
                                            window,
                                            cx,
                                        );
                                    }),
                            )
                            .when(!meta.is_empty(), |r| {
                                r.child(
                                    div()
                                        .max_w(px(200.))
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(s.pro.amber_ink)
                                        .child(meta),
                                )
                            })
                            .child(
                                soft_button_sm(("bp-edit", idx), loc.pick("条件", "Edit"), s)
                                    .on_press(cx, move |this, window, cx| {
                                        this.start_editing_breakpoint(k_edit.clone(), line, window, cx);
                                    }),
                            )
                            .child(
                                Tactile::ghost(("bp-del", idx), s)
                                    .size(px(20.))
                                    .justify_center()
                                    .child(pro_icon(ProIcon::Close, 10., s.muted))
                                    .on_press(cx, move |this, _, cx| {
                                        if let Some(m) = this.debugger.breakpoints.get_mut(&k_del) {
                                            m.remove(&line);
                                        }
                                        if this.debugger.editing_bp.as_ref()
                                            == Some(&(k_del.clone(), line))
                                        {
                                            this.debugger.editing_bp = None;
                                        }
                                        this.sync_file_breakpoints_to_adapter(&k_del, cx);
                                        cx.notify();
                                    }),
                            ),
                    )
                    .when(is_editing, |card| {
                        let cond_ed = self.debugger.bp_cond_input.clone();
                        let hit_ed = self.debugger.bp_hit_input.clone();
                        let log_ed = self.debugger.bp_log_input.clone();
                        card.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .pt(px(4.))
                                .border_t_1()
                                .border_color(s.line_soft)
                                .when_some(cond_ed, |c, ed| {
                                    c.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(div().flex_none().w(px(72.)).text_size(px(11.)).text_color(s.muted).child(loc.pick("条件:", "Condition:")))
                                            .child(div().flex_1().min_w_0().h(px(26.)).px(px(6.)).flex().items_center().bg(s.surface).rounded(px(4.)).border_1().border_color(s.line_soft).child(div().flex_1().min_w_0().h_full().child(ed))),
                                    )
                                })
                                .when_some(hit_ed, |c, ed| {
                                    c.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(div().flex_none().w(px(72.)).text_size(px(11.)).text_color(s.muted).child(loc.pick("命中次数:", "Hit Count:")))
                                            .child(div().flex_1().min_w_0().h(px(26.)).px(px(6.)).flex().items_center().bg(s.surface).rounded(px(4.)).border_1().border_color(s.line_soft).child(div().flex_1().min_w_0().h_full().child(ed))),
                                    )
                                })
                                .when_some(log_ed, |c, ed| {
                                    c.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(div().flex_none().w(px(72.)).text_size(px(11.)).text_color(s.muted).child(loc.pick("日志点:", "Logpoint:")))
                                            .child(div().flex_1().min_w_0().h(px(26.)).px(px(6.)).flex().items_center().bg(s.surface).rounded(px(4.)).border_1().border_color(s.line_soft).child(div().flex_1().min_w_0().h_full().child(ed))),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap(px(6.))
                                        .child(
                                            soft_button_sm("bp-edit-cancel", loc.pick("取消", "Cancel"), s)
                                                .on_press(cx, |this, _, cx| {
                                                    this.debugger.editing_bp = None;
                                                    cx.notify();
                                                }),
                                        )
                                        .child(
                                            soft_button_sm("bp-edit-save", loc.pick("保存断点", "Save"), s)
                                                .on_press(cx, |this, _, cx| this.save_editing_breakpoint(cx)),
                                        ),
                                ),
                        )
                    }),
            );
        }
        col
    }

    fn render_debug_console_tab(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = self.ui_locale;
        let mut col = div().flex().flex_col().gap(px(6.)).pt(px(4.));
        if let Some(input) = &self.debugger.repl_input {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(26.))
                            .px(px(7.))
                            .flex()
                            .items_center()
                            .bg(s.card)
                            .border_1()
                            .border_color(s.line_soft)
                            .rounded(px(5.))
                            .child(div().flex_1().min_w_0().h_full().child(input.clone())),
                    )
                    .child(
                        soft_button_sm("debug-repl-run", loc.pick("执行", "Eval"), s)
                            .disabled(self.debugger.paused.is_none())
                            .on_press(cx, |this, window, cx| this.submit_debug_repl(window, cx)),
                    ),
            );
        }
        for (idx, entry) in self.debugger.repl_entries.iter().rev().enumerate() {
            let mut block = div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(4.))
                .bg(s.card)
                .font_family(mono_font(cx))
                .text_size(px(FS_META))
                .child(div().text_color(s.pro.accent_info).child(format!("> {}", entry.input)));
            match &entry.result {
                None => {
                    block = block.child(div().text_color(s.muted).child("…"));
                }
                Some(Ok(var)) => {
                    block = block.child(div().text_color(s.ink).child(var.value.clone()));
                    if var.variables_reference > 0 {
                        block = block.children(self.render_debug_variables(
                            std::slice::from_ref(var),
                            format!("repl-{idx}"),
                            1,
                            s,
                            cx,
                        ));
                    }
                }
                Some(Err(err)) => {
                    block = block.child(div().text_color(s.pro.red_ink).child(err.clone()));
                }
            }
            col = col.child(block);
        }
        if !self.debugger.output.is_empty() {
            col = col
                .child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick("进程输出", "Program Output")),
                )
                .child(
                    div()
                        .font_family(mono_font(cx))
                        .text_size(px(FS_META))
                        .child(self.debugger.output.clone()),
                );
        }
        col
    }

    fn render_debug_disassembly_tab(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = self.ui_locale;
        let mut col = div().flex().flex_col().gap(px(6.)).pt(px(4.)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick("当前栈帧指令反汇编", "Disassembly at current instruction pointer")),
                )
                .child(
                    soft_button_sm("debug-disasm-refresh", loc.pick("刷新反汇编", "Disassemble"), s)
                        .disabled(self.debugger.paused.is_none())
                        .on_press(cx, |this, _, cx| this.request_current_disassembly(cx)),
                ),
        );
        if self.debugger.disassembly.is_empty() {
            col = col.child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "调试暂停后点击“刷新反汇编”即可查看机器指令。",
                        "Pause the debugger and click Disassemble to inspect instructions.",
                    )),
            );
        } else {
            for line in &self.debugger.disassembly {
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .font_family(mono_font(cx))
                        .text_size(px(11.5))
                        .child(div().w(px(130.)).text_color(s.muted).child(line.address.clone()))
                        .child(div().flex_1().text_color(s.ink).child(line.instruction.clone()))
                        .when_some(line.symbol.clone(), |r, sym| {
                            r.child(div().text_color(s.pro.accent_info).child(sym))
                        }),
                );
            }
        }
        col
    }

    fn render_debug_memory_tab(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = self.ui_locale;
        let mut col = div().flex().flex_col().gap(px(6.)).pt(px(4.));
        if let Some(input) = &self.debugger.memory_addr_input {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(26.))
                            .px(px(7.))
                            .flex()
                            .items_center()
                            .bg(s.card)
                            .border_1()
                            .border_color(s.line_soft)
                            .rounded(px(5.))
                            .child(div().flex_1().min_w_0().h_full().child(input.clone())),
                    )
                    .child(
                        soft_button_sm("debug-mem-prev", "-64B", s)
                            .disabled(self.debugger.paused.is_none())
                            .on_press(cx, |this, _, cx| {
                                this.debugger.memory_offset -= 64;
                                this.request_memory_from_input(false, cx);
                            }),
                    )
                    .child(
                        soft_button_sm("debug-mem-read", loc.pick("读取内存", "Read"), s)
                            .disabled(self.debugger.paused.is_none())
                            .on_press(cx, |this, _, cx| this.request_memory_from_input(true, cx)),
                    )
                    .child(
                        soft_button_sm("debug-mem-next", "+64B", s)
                            .disabled(self.debugger.paused.is_none())
                            .on_press(cx, |this, _, cx| {
                                this.debugger.memory_offset += 64;
                                this.request_memory_from_input(false, cx);
                            }),
                    ),
            );
        }
        if let Some(slice) = &self.debugger.memory {
            let trimmed_addr = slice.address.trim();
            let hex_digits = trimmed_addr
                .strip_prefix("0x")
                .or_else(|| trimmed_addr.strip_prefix("0X"))
                .unwrap_or(trimmed_addr);
            let base = u64::from_str_radix(hex_digits, 16).unwrap_or(0);
            let mut rows = div()
                .id("debug-memory-scroll")
                .w_full()
                .min_w_0()
                .overflow_x_scroll()
                .flex()
                .flex_col()
                .gap(px(2.));
            for (row_idx, chunk) in slice.bytes.chunks(16).enumerate() {
                let addr = format!("0x{:016x}", base.wrapping_add((row_idx * 16) as u64));
                let hex: String = chunk
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                let ascii: String = chunk
                    .iter()
                    .map(|&b| if (0x20..=0x7E).contains(&b) { b as char } else { '.' })
                    .collect();
                rows = rows.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .font_family(mono_font(cx))
                        .text_size(px(11.5))
                        .whitespace_nowrap()
                        .child(div().flex_none().text_color(s.muted).child(addr))
                        .child(div().flex_none().w(px(330.)).text_color(s.ink).child(hex))
                        .child(div().flex_none().text_color(s.pro.accent_info).child(ascii)),
                );
            }
            col = col.child(rows);
        } else {
            col = col.child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "输入内存地址（或在变量行点击 Mem）查看十六进制与 ASCII 内存视图。",
                        "Enter a memory address (or click Mem on a variable) to inspect Hex + ASCII bytes.",
                    )),
            );
        }
        col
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
                        .h(px(28.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line_soft)
                        .rounded(px(5.))
                        .child(div().flex_1().min_w_0().h_full().child(input.clone())),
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
        let loc = self.ui_locale;
        for (index, variable) in variables.iter().enumerate() {
            let id = format!("debug-var-{parent}-{index}");
            let type_hint = variable
                .type_name
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| format!(": {t}"))
                .unwrap_or_default();
            let label = format!("{}{type_hint} = {}", variable.name, variable.value);
            let watch_expr = variable
                .evaluate_name
                .clone()
                .unwrap_or_else(|| variable.name.clone());
            let copy_val = variable.value.clone();
            let mem_ref = variable.memory_reference.clone();

            let actions = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    Tactile::ghost(SharedString::from(format!("{id}-watch")), s)
                        .h(px(18.))
                        .px(px(4.))
                        .tip(loc.pick("添加到监视", "Add to Watch"))
                        .child(div().text_size(px(10.)).text_color(s.muted).child("+W"))
                        .on_press(cx, move |this, _, cx| {
                            this.add_watch_expression(watch_expr.clone(), cx);
                        }),
                )
                .child(
                    Tactile::ghost(SharedString::from(format!("{id}-copy")), s)
                        .h(px(18.))
                        .px(px(4.))
                        .tip(loc.pick("复制值", "Copy value"))
                        .child(pro_icon(ProIcon::Copy, 10., s.muted))
                        .on_press(cx, move |this, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                            this.notify_toast(loc.pick("已复制变量值", "Copied variable value"), cx);
                        }),
                )
                .when_some(mem_ref, |row, mr| {
                    row.child(
                        Tactile::ghost(SharedString::from(format!("{id}-mem")), s)
                            .h(px(18.))
                            .px(px(4.))
                            .tip(loc.pick("查看内存", "Inspect Memory"))
                            .child(div().text_size(px(10.)).text_color(s.pro.accent_info).child("Mem"))
                            .on_press(cx, move |this, window, cx| {
                                this.inspect_memory_reference(mr.clone(), window, cx);
                            }),
                    )
                });

            if variable.variables_reference > 0 && depth < 12 {
                let reference = variable.variables_reference;
                let expanded = self.debugger.children.get(&reference);
                let total_known = variable
                    .indexed_variables
                    .unwrap_or(0)
                    .saturating_add(variable.named_variables.unwrap_or(0));
                nodes.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .pl(px((depth * 12) as f32))
                        .child(
                            Tactile::ghost(SharedString::from(id.clone()), s)
                                .h(px(22.))
                                .flex_1()
                                .min_w_0()
                                .justify_start()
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
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(mono_font(cx))
                                        .text_size(px(11.5))
                                        .child(label),
                                )
                                .on_press(cx, move |this, _, cx| {
                                    if this.debugger.children.remove(&reference).is_some() {
                                        cx.notify();
                                    } else {
                                        this.send_debug_action(
                                            DebugAction::Expand {
                                                reference,
                                                start: 0,
                                                count: 100,
                                            },
                                            cx,
                                        );
                                    }
                                }),
                        )
                        .child(actions)
                        .into_any_element(),
                );
                if let Some(items) = expanded {
                    nodes.extend(self.render_debug_variables(items, id.clone(), depth + 1, s, cx));
                    if total_known > items.len() as u64 {
                        let next_start = items.len() as u64;
                        nodes.push(
                            div()
                                .pl(px(((depth + 1) * 12) as f32))
                                .child(
                                    soft_button_sm(
                                        SharedString::from(format!("{id}-more")),
                                        format!(
                                            "{} ({}/{total_known})",
                                            loc.pick("加载更多", "Load more"),
                                            items.len()
                                        ),
                                        s,
                                    )
                                    .on_press(cx, move |this, _, cx| {
                                        this.send_debug_action(
                                            DebugAction::Expand {
                                                reference,
                                                start: next_start,
                                                count: 100,
                                            },
                                            cx,
                                        );
                                    }),
                                )
                                .into_any_element(),
                        );
                    }
                }
            } else {
                nodes.push(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .pl(px((depth * 12 + 12) as f32))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(px(11.5))
                                .child(label),
                        )
                        .child(actions)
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
