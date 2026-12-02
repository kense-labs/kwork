//! Cargo tasks use the terminal's existing process lifecycle and turn compiler
//! messages into source locations.

use std::path::{Component, Path, PathBuf};

use gpui::{Context, Window};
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

impl KarWorkbench {
    pub(super) fn start_cargo_task(
        &mut self,
        task: CargoTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.effective_workspace_dir();
        if !self.can_start_cargo_task(&root, cx) {
            return;
        }
        if let Some(id) = self.run_terminal_command_str(task.command(), window, cx) {
            self.cargo_task_diagnostics.insert(id, Vec::new());
            self.reveal_cargo_task = true;
            self.show_terminal_instead_of_debugger();
            self.main_stage_view = MainStageView::Conversation;
            self.set_bottom_terminal_open(true, cx);
            cx.notify();
        }
    }

    pub(super) fn can_start_cargo_task(&mut self, root: &Path, cx: &mut Context<Self>) -> bool {
        let loc = self.ui_locale;
        if !root.join("Cargo.toml").is_file() {
            self.notify_warning(
                loc.pick(
                    "当前工作区没有 Cargo.toml。",
                    "This workspace has no Cargo.toml.",
                ),
                cx,
            );
            return false;
        }
        if self.terminal_runs.iter().any(|run| {
            run.cwd == root && run.running && self.cargo_task_diagnostics.contains_key(&run.id)
        }) {
            self.notify_toast(
                loc.pick(
                    "此工作区已有 Cargo 任务在运行。",
                    "A Cargo task is already running in this workspace.",
                ),
                cx,
            );
            return false;
        }
        if self.source_workspace_has_unsaved_files(root) {
            self.notify_warning(
                loc.pick(
                    "请先保存工作区源码，再运行 Cargo 任务。",
                    "Save the workspace source files before running a Cargo task.",
                ),
                cx,
            );
            return false;
        }
        true
    }

    pub(super) fn cargo_task_output(&mut self, id: Uuid, chunk: String) -> String {
        let Some(diagnostics) = self.cargo_task_diagnostics.get_mut(&id) else {
            return chunk;
        };
        let Ok(event) = serde_json::from_str::<Value>(&chunk) else {
            return chunk;
        };
        match event["reason"].as_str() {
            Some("compiler-message") => {
                let message = &event["message"];
                if let Some(run) = self.terminal_runs.iter().find(|run| run.id == id)
                    && diagnostics.len() < 100
                    && let Some(diagnostic) = compiler_diagnostic(&run.cwd, message)
                    && !diagnostics.contains(&diagnostic)
                {
                    diagnostics.push(diagnostic);
                }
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
