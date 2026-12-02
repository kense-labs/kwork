//! K source settings and native toolchain actions.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Once,
};

use gpui::Context;
use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};

use super::{
    KarWorkbench,
    build_tasks::{BuildOutput, BuildTaskDiagnostics},
};
use crate::{
    ide_language::Language,
    ide_project::{default_k_entry, workspace_cache},
    launch_profiles::{TargetId, Toolchain, relative_target},
};

pub(super) fn register_grammar() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        LanguageRegistry::singleton().register(
            "klang",
            &GrammarConfig::new(
                "klang",
                tree_sitter_klang::LANGUAGE.into(),
                Vec::new(),
                tree_sitter_klang::HIGHLIGHTS,
                "",
                "",
            ),
        );
    });
}

#[derive(Clone, Copy)]
pub(super) enum KTask {
    Check,
    Build,
    Run,
    RunNative,
    Test,
}

impl KTask {
    fn command(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Build | Self::RunNative => "build",
            Self::Run => "run",
            Self::Test => "test",
        }
    }
}

impl KarWorkbench {
    pub(super) fn prefers_klang_project(&self) -> bool {
        let root = self.effective_workspace_dir();
        self.active_k_source().is_some()
            || (!self.active_source_path().is_some_and(|p| {
                Language::for_path(&p).is_some()
                    || crate::dotnet_project::is_project(&p)
                    || crate::dotnet_project::is_solution(&p)
            }) && !root.join("Cargo.toml").is_file()
                && !root.join("CMakeLists.txt").is_file()
                && !crate::dotnet_project::has_manifest(&root)
                && self.k_entry(&root).is_some())
    }

    fn active_k_source(&self) -> Option<PathBuf> {
        self.active_source_path()
            .filter(|path| Language::for_path(path) == Some(Language::K))
    }

    pub(super) fn configured_k_entry(&self, workspace: &Path) -> Option<PathBuf> {
        let profiles = self.prefs.launch_profiles.get(workspace)?;
        let TargetId::K { entry } = profiles.startup_targets.get(&Toolchain::K)? else {
            return None;
        };
        let path = workspace.join(entry);
        path.is_file().then_some(path)
    }

    pub(super) fn k_entry(&self, workspace: &Path) -> Option<PathBuf> {
        self.configured_k_entry(workspace)
            .or_else(|| default_k_entry(workspace))
            .or_else(|| {
                self.active_k_source()
                    .map(|path| workspace.join(path))
                    .filter(|path| path.is_file())
            })
    }

    pub(super) fn select_k_entry(&mut self, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        let root = self.effective_workspace_dir();
        let Some(path) = self.active_k_source() else {
            self.notify_warning(
                loc.pick(
                    "请先打开要作为入口的 .k 文件。",
                    "Open the .k file you want to use as the entry point.",
                ),
                cx,
            );
            return;
        };
        let entry = root.join(&path);
        self.remember_launch_target(
            &root,
            TargetId::K {
                entry: path.clone(),
            },
        );
        self.close_launch_profiles();
        self.configure_k_language_entry(&root, entry);
        let name = path.display();
        self.notify_toast(
            loc.pick(
                &format!("K 程序入口已设为 {name}"),
                &format!("K program entry point set to {name}"),
            )
            .to_owned(),
            cx,
        );
    }

    pub(super) fn require_k_entry(
        &mut self,
        workspace: &Path,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        let selected = self.k_entry(workspace);
        if selected.is_none() {
            self.notify_warning(
                self.ui_locale.pick(
                    "请打开 K 项目的 main.k 或要执行的 .k 文件。",
                    "Open your K project's main.k or the .k file you want to run.",
                ),
                cx,
            );
        }
        selected
    }

    pub(super) fn start_k_task(&mut self, task: KTask, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        if !self.can_start_build_task(&root, None, cx) {
            return;
        }
        if matches!(task, KTask::Run | KTask::RunNative) && self.launch_in_progress() {
            return;
        }
        let command = task.command();
        let mut args = vec![OsString::from(command)];
        if matches!(task, KTask::Test) {
            args.push(".".into());
            self.enqueue_build_task(
                BuildOutput::CompilerText,
                "k test .".into(),
                "k".into(),
                args,
                cx,
            );
            self.show_build_terminal(cx);
            return;
        }
        let Some(entry) = self.require_k_entry(&root, cx) else {
            return;
        };
        let relative = entry.strip_prefix(&root).unwrap_or(&entry);
        let label = format!("k {command} {}", relative.display());
        args.extend([
            entry.as_os_str().to_owned(),
            "--color".into(),
            "never".into(),
        ]);
        let output_mode = if matches!(task, KTask::Check | KTask::Build | KTask::RunNative) {
            args.extend(["--diagnostics".into(), "json".into()]);
            BuildOutput::K
        } else {
            BuildOutput::CompilerText
        };
        let target = TargetId::K {
            entry: relative_target(&root, &entry),
        };
        if matches!(task, KTask::Run) && self.active_launch_options(&root, &target).is_some() {
            let Some(launch) = self.resolve_launch(&root, &target, &root, cx) else {
                return;
            };
            if !launch.args.is_empty() {
                args.push("--".into());
            }
            let id = self.enqueue_profile_program(root, "k".into(), label, args, launch, cx);
            self.build_task_diagnostics
                .insert(id, BuildTaskDiagnostics::new(BuildOutput::CompilerText));
            self.show_build_terminal(cx);
            return;
        }

        let mut follow_up = None;
        if matches!(task, KTask::Build | KTask::RunNative) {
            let output = workspace_cache(&entry, "klang");
            if let Err(error) = std::fs::create_dir_all(&output) {
                self.notify_warning(format!("{}: {error}", output.display()), cx);
                return;
            }
            let mut filename = entry
                .file_stem()
                .unwrap_or_else(|| "program".as_ref())
                .to_owned();
            filename.push(std::env::consts::EXE_SUFFIX);
            let program = output.join(filename);
            args.extend(["-o".into(), program.as_os_str().to_owned()]);
            if matches!(task, KTask::RunNative) {
                let Some(launch) = self.resolve_launch(&root, &target, &root, cx) else {
                    return;
                };
                follow_up = Some((program, launch));
            }
        }
        let id = self.enqueue_build_task(output_mode, label, "k".into(), args, cx);
        if let Some((program, launch)) = follow_up {
            self.run_after_build(id, root, program, launch, cx);
        }
        self.show_build_terminal(cx);
    }
}
