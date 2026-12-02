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
    let path = if file.is_absolute() {
        file.strip_prefix(workspace).ok()?
    } else {
        file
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
}

impl ProjectSystem {
    pub(super) fn manifest(self) -> &'static str {
        match self {
            Self::Cargo => "Cargo.toml",
            Self::Cmake => "CMakeLists.txt",
        }
    }

    pub(super) fn detect(root: &Path, active: Option<&Path>) -> Option<Self> {
        let cargo = root.join(Self::Cargo.manifest()).is_file();
        let cmake = root.join(Self::Cmake.manifest()).is_file();
        match (
            cargo,
            cmake,
            active.and_then(crate::ide_language::Language::for_path),
        ) {
            (_, true, Some(crate::ide_language::Language::Cpp)) | (false, true, _) => {
                Some(Self::Cmake)
            }
            (true, _, _) => Some(Self::Cargo),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum BuildOutput {
    Cargo,
    CompilerText,
}

pub(crate) struct BuildTaskDiagnostics {
    output: BuildOutput,
    pub(crate) items: Vec<BuildDiagnostic>,
}

impl BuildTaskDiagnostics {
    fn add(&mut self, item: Option<BuildDiagnostic>) {
        if let Some(item) = item
            && self.items.len() < 100
            && !self.items.contains(&item)
        {
            self.items.push(item);
        }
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

impl KarWorkbench {
    pub(super) fn start_cargo_task(&mut self, task: CargoTask, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        if !self.can_start_build_task(&root, Some(ProjectSystem::Cargo.manifest()), cx) {
            return;
        }
        let command = task.command();
        let args = command
            .split_ascii_whitespace()
            .skip(1)
            .map(OsString::from)
            .collect();
        self.enqueue_build_task(BuildOutput::Cargo, command.into(), "cargo".into(), args, cx);
        self.show_build_terminal(cx);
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
        self.build_task_diagnostics.insert(
            id,
            BuildTaskDiagnostics {
                output,
                items: Vec::new(),
            },
        );
        self.reveal_build_task = true;
        id
    }

    pub(super) fn show_build_terminal(&mut self, cx: &mut Context<Self>) {
        self.show_terminal_instead_of_debugger();
        self.main_stage_view = MainStageView::Conversation;
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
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
        if self.terminal_runs.iter().any(|run| {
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
        if matches!(diagnostics.output, BuildOutput::CompilerText) {
            diagnostics.add(workspace.and_then(|root| text_diagnostic(root, &chunk)));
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
}
