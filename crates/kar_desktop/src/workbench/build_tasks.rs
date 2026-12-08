//! Workspace builds and compiler diagnostics in the integrated terminal.

use std::{
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

use gpui::Context;
use serde_json::Value;
use uuid::Uuid;

use super::{KarWorkbench, MainStageView};

#[derive(Clone, Copy)]
pub(super) enum CargoTask {
    Check,
    Build,
    Test,
}

impl CargoTask {
    fn command(self) -> &'static str {
        match self {
            Self::Check => "cargo check --workspace --color never --message-format=json",
            Self::Build => "cargo build --workspace --color never --message-format=json",
            Self::Test => "cargo test --workspace --color never --message-format=json",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceLocation {
    pub(crate) path: PathBuf,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) utf16_column: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BuildDiagnostic {
    pub(crate) message: String,
    pub(crate) is_warning: bool,
    pub(crate) location: SourceLocation,
}

pub(super) fn workspace_relative(workspace: &Path, file: &str) -> Option<PathBuf> {
    let file = Path::new(file);
    let canonical_file;
    let canonical_workspace;
    let path = if !file.is_absolute() {
        file
    } else if let Ok(relative) = file.strip_prefix(workspace) {
        relative
    } else {
        canonical_file = file.canonicalize().ok()?;
        canonical_workspace = workspace.canonicalize().ok()?;
        canonical_file.strip_prefix(&canonical_workspace).ok()?
    };
    (!path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)))
    .then(|| path.to_owned())
}

fn compiler_diagnostic(workspace: &Path, message: &Value) -> Option<BuildDiagnostic> {
    let level = message["level"].as_str()?;
    if !matches!(level, "error" | "warning") {
        return None;
    }
    let spans = message["spans"].as_array()?;
    let location = spans
        .iter()
        .filter(|span| span["is_primary"] == true)
        .find_map(|span| {
            Some(SourceLocation {
                path: workspace_relative(workspace, span["file_name"].as_str()?)?,
                line: usize::try_from(span["line_start"].as_u64()?)
                    .ok()?
                    .checked_sub(1)?,
                column: usize::try_from(span["column_start"].as_u64()?)
                    .ok()?
                    .checked_sub(1)?,
                utf16_column: false,
            })
        })?;
    Some(BuildDiagnostic {
        message: message["message"].as_str()?.to_owned(),
        is_warning: level == "warning",
        location,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ProjectSystem {
    Cargo,
    Cmake,
    Dotnet,
    K,
}

impl ProjectSystem {
    pub(super) fn manifest(self) -> Option<&'static str> {
        match self {
            Self::Cargo => Some("Cargo.toml"),
            Self::Cmake => Some("CMakeLists.txt"),
            Self::Dotnet | Self::K => None,
        }
    }

    pub(super) fn detect(root: &Path, active: Option<&Path>) -> Option<Self> {
        use crate::ide_language::Language;
        let cargo = root.join("Cargo.toml").is_file();
        let cmake = root.join("CMakeLists.txt").is_file();
        if active.is_some_and(|file| Language::for_path(file) == Some(Language::K)) {
            return Some(Self::K);
        }
        if active.is_some_and(|file| {
            Language::for_path(file) == Some(Language::Csharp)
                || crate::dotnet_project::is_solution(file)
                || crate::dotnet_project::is_project(file)
        }) {
            return Some(Self::Dotnet);
        }
        match (cargo, cmake, active.and_then(Language::for_path)) {
            (_, true, Some(Language::Cpp)) | (false, true, _) => Some(Self::Cmake),
            (true, _, _) => Some(Self::Cargo),
            _ if crate::dotnet_project::has_manifest(root) => Some(Self::Dotnet),
            _ if root.join("k.toml").is_file()
                || crate::ide_project::default_k_entry(root).is_some() =>
            {
                Some(Self::K)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum BuildOutput {
    Cargo,
    K,
    CompilerText,
    Dotnet,
    WindowsRemote,
}

pub(crate) struct BuildTaskDiagnostics {
    output: BuildOutput,
    pub(crate) items: Vec<BuildDiagnostic>,
    pub(crate) remote_root: Option<String>,
    pub(crate) artifact: Option<PathBuf>,
}

impl BuildTaskDiagnostics {
    pub(super) fn new(output: BuildOutput) -> Self {
        Self {
            output,
            items: Vec::new(),
            remote_root: None,
            artifact: None,
        }
    }

    fn add(&mut self, item: Option<BuildDiagnostic>) {
        if let Some(item) = item
            && self.items.len() < 100
            && !self.items.contains(&item)
        {
            self.items.push(item);
        }
    }

    pub(super) fn local(&self) -> bool {
        !matches!(self.output, BuildOutput::WindowsRemote)
    }
}

#[derive(serde::Deserialize)]
struct KDiagnostic {
    severity: String,
    message: String,
    file: Option<String>,
    line: Option<usize>,
    col: Option<usize>,
    text: String,
}

impl KDiagnostic {
    fn source(&self, workspace: &Path) -> Option<BuildDiagnostic> {
        if !matches!(self.severity.as_str(), "error" | "warning") {
            return None;
        }
        let byte = self.col.unwrap_or(1).saturating_sub(1);
        let column = self.text.lines().nth(1)
            .and_then(|source| source.get(..byte))
            .map_or(0, |prefix| prefix.encode_utf16().count());
        Some(BuildDiagnostic {
            message: self.message.clone(),
            is_warning: self.severity == "warning",
            location: SourceLocation {
                path: workspace_relative(workspace, self.file.as_deref()?)?,
                line: self.line?.checked_sub(1)?,
                column,
                utf16_column: true,
            },
        })
    }
}

fn text_diagnostic(workspace: &Path, line: &str) -> Option<BuildDiagnostic> {
    let (prefix, level, message) = [": fatal error: ", ": error: ", ": warning: "]
        .into_iter()
        .find_map(|marker| {
            line.split_once(marker)
                .map(|(prefix, message)| (prefix, marker, message))
        })?;
    let (prefix, last_number) = prefix.rsplit_once(':')?;
    let last_number = last_number.parse::<usize>().ok()?.checked_sub(1)?;
    let (file, line, column) = match prefix.rsplit_once(':') {
        Some((file, line)) if line.bytes().all(|byte| byte.is_ascii_digit()) => (
            file,
            line.parse::<usize>().ok()?.checked_sub(1)?,
            last_number,
        ),
        _ => (prefix, last_number, 0),
    };
    Some(BuildDiagnostic {
        message: message.trim_end().to_owned(),
        is_warning: level == ": warning: ",
        location: SourceLocation {
            path: workspace_relative(workspace, file)?,
            line,
            column,
            utf16_column: false,
        },
    })
}

fn parse_msbuild_diagnostic(
    output: &str,
    resolve: impl FnOnce(&str, Option<&str>) -> Option<PathBuf>,
) -> Option<BuildDiagnostic> {
    let output = output.trim();
    let (message, project) = output
        .strip_suffix(']')
        .and_then(|line| line.rsplit_once(" ["))
        .filter(|(_, project)| crate::remote_windows::is_build_file(Path::new(project)))
        .map_or((output, None), |(line, project)| (line, Some(project)));
    let (place, level, message) = ["): fatal error ", "): error ", "): warning "]
        .into_iter()
        .find_map(|marker| {
            message
                .split_once(marker)
                .map(|(place, text)| (place, marker, text))
        })?;
    let (filename, coordinates) = place.rsplit_once('(')?;
    let mut coordinates = coordinates.split(',');
    let line = coordinates.next()?.parse::<usize>().ok()?.checked_sub(1)?;
    let column = coordinates
        .next()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(1)
        .saturating_sub(1);
    Some(BuildDiagnostic {
        message: message.to_owned(),
        is_warning: level == "): warning ",
        location: SourceLocation {
            path: resolve(filename, project)?,
            line,
            column,
            utf16_column: true,
        },
    })
}

fn msbuild_diagnostic(workspace: &Path, output: &str) -> Option<BuildDiagnostic> {
    parse_msbuild_diagnostic(output, |filename, project| {
        let file = Path::new(filename);
        let absolute = if file.is_absolute() {
            file.to_owned()
        } else if let Some(parent) = project.and_then(|path| Path::new(path).parent()) {
            workspace.join(parent).join(file)
        } else {
            workspace.join(file)
        };
        workspace_relative(workspace, absolute.to_str()?)
    })
}

impl KarWorkbench {
    pub(crate) fn set_unified_build_release(&mut self, release: bool, cx: &mut Context<Self>) {
        self.prefs.ide_build_release = release;
        let ws = self.effective_workspace_dir();
        let cfg = if release {
            crate::dotnet_project::Configuration::Release
        } else {
            crate::dotnet_project::Configuration::Debug
        };
        self.debugger
            .dotnet_settings
            .entry(ws.clone())
            .or_default()
            .configuration = cfg;
        let entry = self.prefs.launch_profiles.entry(ws).or_default();
        entry.dotnet_configuration = cfg;
        self.save_prefs();
        cx.notify();
    }

    pub(crate) fn check_selected_workspace(&mut self, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        match ProjectSystem::detect(&root, self.active_source_path().as_deref()) {
            Some(ProjectSystem::Cargo) => self.start_cargo_task(CargoTask::Check, cx),
            Some(ProjectSystem::Dotnet) => self.build_dotnet(false, cx),
            Some(ProjectSystem::Cmake) => self.build_cmake(false, cx),
            Some(ProjectSystem::K) => self.start_k_task(super::klang::KTask::Check, cx),
            None => self.missing_build_manifest(cx),
        }
    }

    pub(super) fn start_cargo_task(&mut self, task: CargoTask, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        if !self.can_start_build_task(&root, ProjectSystem::Cargo.manifest(), cx) {
            return;
        }
        let release = self.ide_active() && self.prefs.ide_build_release;
        let command = if release {
            format!("{} --release", task.command())
        } else {
            task.command().to_owned()
        };
        let args = command
            .split_ascii_whitespace()
            .skip(1)
            .map(OsString::from)
            .collect();
        self.enqueue_build_task(BuildOutput::Cargo, command, "cargo".into(), args, cx);
        self.show_build_terminal(cx);
    }

    pub(super) fn clean_selected_workspace(&mut self, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        if !self.can_start_build_task(&root, None, cx) {
            return;
        }
        match ProjectSystem::detect(&root, self.active_source_path().as_deref()) {
            Some(ProjectSystem::Cargo) => {
                self.enqueue_build_task(
                    BuildOutput::Cargo,
                    "cargo clean".into(),
                    "cargo".into(),
                    vec![OsString::from("clean")],
                    cx,
                );
                self.show_build_terminal(cx);
            }
            Some(ProjectSystem::Dotnet) => {
                self.enqueue_build_task(
                    BuildOutput::Dotnet,
                    "dotnet clean".into(),
                    "dotnet".into(),
                    vec![OsString::from("clean")],
                    cx,
                );
                self.show_build_terminal(cx);
            }
            _ => {
                self.notify_toast(
                    self.ui_locale
                        .pick("当前项目不支持自动清理构建目录", "No clean task detected for this workspace"),
                    cx,
                );
            }
        }
    }

    pub(super) fn is_build_task_running_here(&self) -> bool {
        let root = self.effective_workspace_dir();
        self.terminal_runs.iter().any(|run| {
            run.cwd == root && run.running && self.build_task_diagnostics.contains_key(&run.id)
        })
    }

    pub(super) fn enqueue_build_task(
        &mut self,
        output: BuildOutput,
        label: String,
        program: PathBuf,
        arguments: Vec<OsString>,
        cx: &mut Context<Self>,
    ) -> Uuid {
        let id = self.enqueue_terminal_command(
            self.effective_workspace_dir(),
            label,
            Some((program, arguments)),
            cx,
        );
        self.build_task_diagnostics
            .insert(id, BuildTaskDiagnostics::new(output));
        self.reveal_build_task = true;
        id
    }

    pub(super) fn show_build_terminal(&mut self, cx: &mut Context<Self>) {
        self.hide_test_explorer();
        if self.ide_active() {
            self.ide_surface.bottom_extra_panel = None;
            self.ide_surface.problems.visible = false;
            self.ide_surface.output_visible = true;
        } else {
            self.windows_build_form = None;
        }
        self.show_terminal_instead_of_debugger();
        self.main_stage_view = MainStageView::Conversation;
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(super) fn is_workspace_build_busy(&self, root: &Path) -> bool {
        self.test_explorer_busy(root)
            || self.terminal_runs.iter().any(|run| {
                run.cwd == root && run.running && self.build_task_diagnostics.contains_key(&run.id)
            })
    }

    pub(super) fn can_start_build_task(
        &mut self,
        root: &Path,
        manifest: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let loc = self.ui_locale;
        if let Some(name) = manifest
            && !root.join(name).is_file()
        {
            self.notify_warning(
                loc.pick(
                    &format!("当前工作区没有 {name}。"),
                    &format!("This workspace has no {name}."),
                )
                .to_owned(),
                cx,
            );
            return false;
        }
        if self.test_explorer_busy(root) || self.terminal_runs.iter().any(|run| {
            run.cwd == root && run.running && self.build_task_diagnostics.contains_key(&run.id)
        }) {
            self.notify_toast(
                loc.pick(
                    "此工作区已有构建任务在运行。",
                    "A build task is already running in this workspace.",
                ),
                cx,
            );
            return false;
        }
        if self.source_workspace_has_unsaved_files(root) {
            self.notify_warning(
                loc.pick(
                    "请先保存工作区源码，再运行构建任务。",
                    "Save the workspace source files before running a build task.",
                ),
                cx,
            );
            return false;
        }
        true
    }

    pub(super) fn build_task_output(&mut self, id: Uuid, chunk: String) -> String {
        let Some(diagnostics) = self.build_task_diagnostics.get_mut(&id) else {
            return chunk;
        };
        let workspace = self
            .terminal_runs
            .iter()
            .find(|run| run.id == id)
            .map(|run| run.cwd.as_path());
        if matches!(diagnostics.output, BuildOutput::WindowsRemote) {
            let item =
                workspace
                    .zip(diagnostics.remote_root.as_deref())
                    .and_then(|(local, remote)| {
                        parse_msbuild_diagnostic(&chunk, |file, project| {
                            let file =
                                crate::remote_windows::local_source_path(remote, file, project)?;
                            local.join(&file).is_file().then_some(file)
                        })
                    });
            diagnostics.add(item);
            return chunk;
        }
        if matches!(diagnostics.output, BuildOutput::K) {
            let line = chunk.trim();
            if matches!(line, "[" | "]" | "[]") {
                return String::new();
            }
            if let Ok(record) = serde_json::from_str::<KDiagnostic>(line.trim_end_matches(',')) {
                diagnostics.add(workspace.and_then(|root| record.source(root)));
                return format!("{}\n", record.text.trim_end());
            }
        }
        let parser = match diagnostics.output {
            BuildOutput::Cargo | BuildOutput::WindowsRemote => None,
            BuildOutput::CompilerText | BuildOutput::K => {
                Some(text_diagnostic as fn(&Path, &str) -> Option<BuildDiagnostic>)
            }
            BuildOutput::Dotnet => {
                Some(msbuild_diagnostic as fn(&Path, &str) -> Option<BuildDiagnostic>)
            }
        };
        if let Some(parse) = parser {
            diagnostics.add(workspace.and_then(|root| parse(root, &chunk)));
            return chunk;
        }
        let Ok(event) = serde_json::from_str::<Value>(&chunk) else {
            return chunk;
        };
        match event["reason"].as_str() {
            Some("compiler-message") => {
                let message = &event["message"];
                diagnostics.add(workspace.and_then(|root| compiler_diagnostic(root, message)));
                message["rendered"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| message["message"].as_str().map(|text| format!("{text}\n")))
                    .unwrap_or(chunk)
            }
            Some("compiler-artifact") => {
                self.debug_artifact(id, &event);
                String::new()
            }
            Some("build-script-executed" | "build-finished") => String::new(),
            _ => chunk,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_diagnostic_links_to_primary_span_in_the_workspace() {
        let root = Path::new("/repo");
        let message = serde_json::json!({"message":"unknown name","level":"error","spans":[
            {"file_name":"/dependency/lib.rs","line_start":9,"column_start":2,"is_primary":true},
            {"file_name":"crates/app/src/main.rs","line_start":4,"column_start":6,"is_primary":true},
            {"file_name":"src/reference.rs","line_start":2,"column_start":1,"is_primary":false}
        ]});
        let diagnostic = compiler_diagnostic(root, &message).unwrap();
        assert_eq!(
            diagnostic.location.path,
            Path::new("crates/app/src/main.rs")
        );
        assert_eq!(
            (diagnostic.location.line, diagnostic.location.column),
            (3, 5)
        );
        assert_eq!(diagnostic.message, "unknown name");
        assert!(!diagnostic.is_warning);
        assert!(workspace_relative(root, "../sibling.rs").is_none());
    }
    #[test]
    fn msbuild_error_uses_the_project_directory_and_source_coordinates() {
        let root = Path::new("/repo");
        let item = msbuild_diagnostic(
            root,
            "Source (copy).cs(6,8): error CS0103: Unknown name [/repo/App With Spaces/App.csproj]",
        )
        .unwrap();
        assert_eq!(
            item.location.path,
            Path::new("App With Spaces/Source (copy).cs")
        );
        assert_eq!((item.location.line, item.location.column), (5, 7));
        assert!(item.location.utf16_column);
        assert_eq!(item.message, "CS0103: Unknown name");
        assert!(
            msbuild_diagnostic(root, "/outside/Bad.cs(1,1): warning CS0001: skipped").is_none()
        );
    }

    #[test]
    fn windows_build_errors_resolve_to_the_local_source() {
        let root = r"C:\Users\dev\Temp\kwrok-build-123\workspace";
        let diagnostic = parse_msbuild_diagnostic(
            r"main.cpp(4,12): error C2065: 'missing': undeclared identifier [C:\Users\dev\Temp\kwrok-build-123\workspace\Native App\App.vcxproj]",
            |path, project| crate::remote_windows::local_source_path(root, path, project),
        )
        .unwrap();

        assert_eq!(diagnostic.location.path, Path::new("Native App/main.cpp"));
        assert_eq!(
            (diagnostic.location.line, diagnostic.location.column),
            (3, 11)
        );
        assert_eq!(
            diagnostic.message,
            "C2065: 'missing': undeclared identifier"
        );
    }

    #[test]
    fn project_system_detects_k_language_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("main.k"), "fn main() {}\n").unwrap();
        assert_eq!(
            ProjectSystem::detect(root, Some(Path::new("main.k"))),
            Some(ProjectSystem::K)
        );
        assert_eq!(ProjectSystem::detect(root, None), Some(ProjectSystem::K));
    }
}
