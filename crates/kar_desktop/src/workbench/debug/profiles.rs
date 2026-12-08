//! Native editor and launcher wiring for saved startup profiles.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use gpui::{prelude::*, *};
use kui::{
    components::{input::Input, textarea::Textarea},
    primitives::pro_icons::ProIcon,
};
use uuid::Uuid;

use super::{KarWorkbench, LaunchTarget, ProjectSystem};
use crate::{
    kar_bridge::KarCommand,
    launch_profiles::{LaunchOptions, ResolvedLaunch, TargetId, Toolchain, relative_target},
    ui_motion::{Tactile, icon_button_sm, primary_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette},
};

pub(super) struct ProfileEditor {
    workspace: PathBuf,
    target: LaunchTarget,
    original: Option<String>,
    name: Entity<Input>,
    args: Entity<Input>,
    cwd: Entity<Input>,
    env: Entity<Textarea>,
}

impl KarWorkbench {
    pub(in crate::workbench) fn relocate_launch_paths(
        &mut self,
        root: &Path,
        old: &Path,
        new: &Path,
    ) {
        let Some(profiles) = self.prefs.launch_profiles.get_mut(root) else {
            return;
        };
        let relocate = |path: &mut PathBuf| {
            let relative = if path.is_absolute() {
                let Ok(relative) = path.strip_prefix(root) else {
                    return false;
                };
                relative
            } else {
                path.as_path()
            };
            let Some(destination) = crate::ide_files::relocated(relative, old, new) else {
                return false;
            };
            *path = if path.is_absolute() {
                root.join(destination)
            } else {
                destination
            };
            true
        };
        let relocate_target = |target: &mut TargetId| match target {
            TargetId::Cargo { package, .. } => relocate(package),
            TargetId::K { entry } => relocate(entry),
            TargetId::Dotnet { project, .. } => relocate(project),
            TargetId::Cmake { .. } => false,
        };
        let mut changed = false;
        for target in profiles.startup_targets.values_mut() {
            changed |= relocate_target(target);
        }
        for entry in &mut profiles.targets {
            changed |= relocate_target(&mut entry.target);
            for options in entry.profiles.values_mut() {
                if let Some(cwd) = &mut options.cwd {
                    changed |= relocate(cwd);
                }
            }
        }
        if let Some(scope) = &mut profiles.dotnet_scope {
            changed |= relocate(scope);
        }
        if changed {
            self.close_launch_profiles();
            self.save_prefs();
            if let Some(entry) = self.configured_k_entry(root) {
                self.configure_k_language_entry(root, entry);
            }
        }
    }

    pub(in crate::workbench) fn open_launch_profiles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.launch_in_progress() {
            self.notify_warning(
                self.ui_locale.pick(
                    "请先结束当前运行或调试。",
                    "Finish the current run or debug session first.",
                ),
                cx,
            );
            return;
        }
        let workspace = self.effective_workspace_dir();
        let Some(system) = self.workspace_project_system() else {
            self.missing_build_manifest(cx);
            return;
        };
        let key = (workspace, system);
        if system != ProjectSystem::K
            && self.debugger.inventory.as_ref() == Some(&key)
            && let Some(target) = self.debugger.selected.get(&key).cloned()
            && !self.debugger.loading.contains(&key)
        {
            self.edit_launch_profiles(target, window, cx);
        } else {
            self.debugger.profile_request = Some(key);
            self.discover_targets(system, None, cx);
            self.open_requested_launch_profile(window, cx);
        }
    }

    pub(in crate::workbench) fn open_requested_launch_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.debugger.profile_request.as_ref() else {
            return;
        };
        if key.0 != self.effective_workspace_dir()
            || self.debugger.inventory.as_ref() != Some(key)
            || self.debugger.loading.contains(key)
            || !self.debugger_visible()
        {
            return;
        }
        if let Some(target) = self.debugger.selected.get(key).cloned() {
            self.debugger.profile_request = None;
            self.edit_launch_profiles(target, window, cx);
        }
    }

    pub(in crate::workbench) fn selected_launch_profile_name(&self) -> Option<&str> {
        let workspace = self.effective_workspace_dir();
        let saved = self.prefs.launch_profiles.get(&workspace)?;
        let system = self.workspace_project_system()?;
        let toolchain = match system {
            ProjectSystem::Cargo => Toolchain::Cargo,
            ProjectSystem::Cmake => Toolchain::Cmake,
            ProjectSystem::Dotnet => Toolchain::Dotnet,
            ProjectSystem::K => {
                let entry = relative_target(&workspace, &self.k_entry(&workspace)?);
                return saved.profiles(&TargetId::K { entry })?.active.as_deref();
            }
        };
        let current = self
            .debugger
            .selected
            .get(&(workspace.clone(), system))
            .map(|target| target.identity(&workspace));
        let target = current
            .as_ref()
            .or_else(|| saved.startup_targets.get(&toolchain))?;
        saved.profiles(target)?.active.as_deref()
    }

    pub(in crate::workbench) fn close_launch_profiles(&mut self) {
        self.debugger.profile_request = None;
        self.debugger.profile_editor = None;
    }

    pub(in crate::workbench) fn remember_launch_target(
        &mut self,
        workspace: &Path,
        target: TargetId,
    ) {
        let selected = &mut self
            .prefs
            .launch_profiles
            .entry(workspace.to_owned())
            .or_default()
            .startup_targets;
        let toolchain = target.toolchain();
        if selected.get(&toolchain) != Some(&target) {
            selected.insert(toolchain, target);
            self.save_prefs();
        }
    }

    pub(in crate::workbench) fn active_launch_options(
        &self,
        workspace: &Path,
        target: &TargetId,
    ) -> Option<&LaunchOptions> {
        self.prefs
            .launch_profiles
            .get(workspace)?
            .profiles(target)?
            .active_options()
    }

    pub(in crate::workbench) fn resolve_launch(
        &mut self,
        workspace: &Path,
        target: &TargetId,
        default_cwd: &Path,
        cx: &mut Context<Self>,
    ) -> Option<ResolvedLaunch> {
        let options = self.active_launch_options(workspace, target);
        match options.map_or_else(
            || Ok(ResolvedLaunch::defaults(default_cwd.to_owned())),
            |options| options.resolve(workspace, default_cwd),
        ) {
            Ok(launch) => Some(launch),
            Err(error) => {
                self.notify_warning(error.to_string(), cx);
                None
            }
        }
    }

    pub(in crate::workbench) fn enqueue_profile_program(
        &mut self,
        workspace: PathBuf,
        program: PathBuf,
        label: String,
        mut arguments: Vec<OsString>,
        launch: ResolvedLaunch,
        cx: &mut Context<Self>,
    ) -> Uuid {
        let id = self.register_terminal_run(workspace, label.clone(), cx);
        arguments.extend(launch.args.into_iter().map(OsString::from));
        self.bridge.send(KarCommand::RunBuildCommand {
            id,
            cwd: launch.cwd,
            command: label,
            program,
            args: arguments,
            env: launch.env,
        });
        self.reveal_build_task = true;
        id
    }

    pub(super) fn edit_launch_profiles(
        &mut self,
        target: LaunchTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.debugger.execution.is_some() {
            return;
        }
        self.debugger.profile_request = None;
        let workspace = self.effective_workspace_dir();
        let id = target.identity(&workspace);
        let selected = self
            .prefs
            .launch_profiles
            .get(&workspace)
            .and_then(|store| store.profiles(&id))
            .and_then(|profiles| {
                Some((profiles.active.clone()?, profiles.active_options()?.clone()))
            });
        let loc = self.ui_locale;
        let (original, values) = selected.map_or_else(
            || (None, LaunchOptions::default()),
            |(name, options)| (Some(name), options),
        );
        let name = cx.new(|cx| {
            Input::new(
                "profile-name",
                loc.pick("配置名称", "Profile name"),
                window,
                cx,
            )
        });
        let args = cx.new(|cx| {
            Input::new(
                "profile-args",
                loc.pick("程序参数", "Program arguments"),
                window,
                cx,
            )
            .with_placeholder(r#"--input "file with spaces.txt""#, cx)
        });
        let cwd = cx.new(|cx| {
            Input::new(
                "profile-cwd",
                loc.pick("工作目录", "Working directory"),
                window,
                cx,
            )
            .with_placeholder(
                loc.pick(
                    "默认目录，或填写工作区相对路径",
                    "Default, or a path relative to the workspace",
                ),
                cx,
            )
        });
        let env = cx.new(|cx| {
            Textarea::new(
                "profile-env",
                loc.pick("环境变量", "Environment variables"),
                window,
                cx,
            )
            .with_placeholder("APP_MODE=development", cx)
        });
        for field in [&name, &args, &cwd] {
            cx.subscribe_in(
                &field.read(cx).editor(),
                window,
                |this, _, ev: &kui::primitives::editor::EditEvent, window, cx| match *ev {
                    kui::primitives::editor::EditEvent::Submitted => {
                        this.save_launch_profile(window, cx);
                    }
                    kui::primitives::editor::EditEvent::Escape => {
                        this.close_launch_profiles();
                        cx.notify();
                    }
                    _ => {}
                },
            )
            .detach();
        }
        name.read(cx)
            .editor()
            .update(cx, |ed, cx| ed.focus(window, cx));
        self.debugger.profile_editor = Some(ProfileEditor {
            workspace,
            target,
            original: None,
            name,
            args,
            cwd,
            env,
        });
        self.fill_launch_profile(
            original.clone(),
            original.as_deref().unwrap_or_default(),
            &values,
            window,
            cx,
        );
        self.open_debugger(cx);
        self.pty_needs_focus = false;
    }

    fn fill_launch_profile(
        &mut self,
        original: Option<String>,
        name: &str,
        values: &LaunchOptions,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.debugger.profile_editor.as_mut() else {
            return;
        };
        editor.original = original;
        editor
            .name
            .update(cx, |field, cx| field.set_value(name, window, cx));
        editor.args.update(cx, |field, cx| {
            field.set_value(shell_words::join(&values.args), window, cx)
        });
        editor.cwd.update(cx, |field, cx| {
            field.set_value(
                values
                    .cwd
                    .as_deref()
                    .map_or_else(String::new, |path| path.to_string_lossy().into_owned()),
                window,
                cx,
            );
        });
        editor.env.update(cx, |field, cx| {
            let values = values
                .env
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("\n");
            field.set_value(values, window, cx);
        });
        cx.notify();
    }

    fn save_launch_profile(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = self
            .debugger
            .profile_editor
            .as_ref()
            .filter(|editor| editor.workspace == self.effective_workspace_dir())
        else {
            return;
        };
        let name = editor.name.read(cx).value(cx).trim().to_owned();
        let loc = self.ui_locale;
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            self.notify_warning(
                loc.pick(
                    "请输入 1 到 80 个字符的配置名称。",
                    "Enter a profile name between 1 and 80 characters.",
                ),
                cx,
            );
            return;
        }
        let values = LaunchOptions::from_fields(
            editor.args.read(cx).value(cx),
            editor.cwd.read(cx).value(cx),
            editor.env.read(cx).value(cx),
        )
        .and_then(|options| {
            options.resolve(
                &editor.workspace,
                editor.target.default_cwd(&editor.workspace),
            )?;
            Ok(options)
        });
        let values = match values {
            Ok(values) => values,
            Err(error) => {
                self.notify_warning(error.to_string(), cx);
                return;
            }
        };
        let workspace = editor.workspace.clone();
        let id = editor.target.identity(&workspace);
        let original = editor.original.clone();
        let store = self.prefs.launch_profiles.entry(workspace).or_default();
        let profiles = store.profiles_mut(&id);
        if original.as_deref() != Some(&name) && profiles.profiles.contains_key(&name) {
            self.notify_warning(
                loc.pick("已有同名配置。", "A profile with this name already exists."),
                cx,
            );
            return;
        }
        if let Some(original) = original {
            profiles.profiles.remove(&original);
        }
        profiles.profiles.insert(name.clone(), values.clone());
        profiles.active = Some(name.clone());
        store.startup_targets.insert(id.toolchain(), id);
        self.save_prefs();
        self.fill_launch_profile(Some(name.clone()), &name, &values, window, cx);
        self.notify_toast(
            loc.pick("已保存并启用启动配置", "Launch profile saved and active"),
            cx,
        );
    }

    fn restore_project_launch_defaults(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = self
            .debugger
            .profile_editor
            .as_ref()
            .filter(|editor| editor.workspace == self.effective_workspace_dir())
        else {
            return;
        };
        let identity = editor.target.identity(&editor.workspace);
        if let Some(store) = self.prefs.launch_profiles.get_mut(&editor.workspace) {
            store.profiles_mut(&identity).active = None;
            self.save_prefs();
        }
        self.fill_launch_profile(None, "", &LaunchOptions::default(), window, cx);
    }

    fn delete_launch_profile(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = self
            .debugger
            .profile_editor
            .as_ref()
            .filter(|editor| editor.workspace == self.effective_workspace_dir())
        else {
            return;
        };
        let Some(name) = editor.original.as_deref() else {
            return;
        };
        let identity = editor.target.identity(&editor.workspace);
        if let Some(store) = self.prefs.launch_profiles.get_mut(&editor.workspace) {
            let profiles = store.profiles_mut(&identity);
            profiles.profiles.remove(name);
            if profiles.active.as_deref() == Some(name) {
                profiles.active = None;
            }
            self.save_prefs();
        }
        self.fill_launch_profile(None, "", &LaunchOptions::default(), window, cx);
    }

    pub(super) fn render_launch_profile_editor(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self
            .debugger
            .profile_editor
            .as_ref()
            .filter(|editor| editor.workspace == self.effective_workspace_dir())?;
        let loc = self.ui_locale;
        let profiles = self
            .prefs
            .launch_profiles
            .get(&editor.workspace)
            .and_then(|store| store.profiles(&editor.target.identity(&editor.workspace)));
        let active = profiles.and_then(|profiles| profiles.active.as_deref());
        let header = div()
            .h(px(34.))
            .px(px(8.))
            .gap(px(4.))
            .flex()
            .flex_none()
            .items_center()
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                icon_button_sm(
                    "profile-back",
                    ProIcon::ArrowLeft,
                    loc.pick("返回运行与调试", "Back to Run and Debug"),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.debugger.profile_editor = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(FS_UI))
                    .child(editor.target.label()),
            )
            .child(
                primary_button_sm("profile-save", loc.pick("保存并启用", "Save and use"), s)
                    .on_press(cx, |this, window, cx| this.save_launch_profile(window, cx)),
            );
        let mut selectors = div()
            .flex()
            .flex_wrap()
            .gap(px(5.))
            .items_center()
            .child(
                soft_button_sm(
                    "profile-default",
                    loc.pick("项目默认", "Project defaults"),
                    s,
                )
                .lit(active.is_none())
                .on_press(cx, |this, window, cx| {
                    this.restore_project_launch_defaults(window, cx)
                }),
            )
            .child(
                icon_button_sm(
                    "profile-new",
                    ProIcon::Plus,
                    loc.pick("新建配置", "New profile"),
                    s,
                )
                .on_press(cx, |this, window, cx| {
                    this.fill_launch_profile(None, "", &LaunchOptions::default(), window, cx)
                }),
            );
        if let Some(profiles) = profiles {
            for (index, (name, options)) in profiles.profiles.iter().enumerate() {
                let label = if active == Some(name) {
                    format!("{name} ✓")
                } else {
                    name.clone()
                };
                let (name, options) = (name.clone(), options.clone());
                let editing = editor.original.as_deref() == Some(name.as_str());
                selectors = selectors.child(
                    Tactile::ghost(("launch-profile", index), s)
                        .h(px(28.))
                        .px(px(8.))
                        .text_size(px(FS_META))
                        .lit(editing)
                        .aria(label.clone())
                        .child(label)
                        .on_press(cx, move |this, window, cx| {
                            this.fill_launch_profile(
                                Some(name.clone()),
                                &name,
                                &options,
                                window,
                                cx,
                            )
                        }),
                );
            }
        }
        let form = div()
            .id("profile-editor-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(9.))
            .py(px(7.))
            .child(selectors)
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(editor.name.clone()))
                    .child(div().flex_1().min_w_0().child(editor.cwd.clone())),
            )
            .child(editor.args.clone())
            .child(editor.env.clone())
            .when(editor.original.is_some(), |form| {
                form.child(
                    div().flex().child(
                        soft_button_sm(
                            "profile-delete",
                            loc.pick("删除此配置", "Delete profile"),
                            s,
                        )
                        .on_press(cx, |this, window, cx| {
                            this.delete_launch_profile(window, cx)
                        }),
                    ),
                )
            });
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(header)
                .child(form)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prefs::DesktopMode, studio_hub::workspace_preview, workbench::WorkbenchConfig};

    #[::core::prelude::v1::test]
    fn saved_k_profile_reaches_run_and_stays_bound_to_its_entry() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("K Profile Demo");
        let data_dir = workspace.join("profile data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let entry = workspace.join("main.k");
        std::fs::write(&entry, "fn main() {}").unwrap();
        let other = PathBuf::from("other.k");
        std::fs::write(workspace.join(&other), "fn main() {}").unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        let (tx, commands) = async_channel::unbounded();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.bridge.tx = tx;
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.open_launch_profiles(window, cx);
                let editor = wb.debugger.profile_editor.as_ref().unwrap();
                assert!(matches!(&editor.target, LaunchTarget::K(path) if path == &entry));
                editor.name.update(cx, |field, cx| {
                    field.set_value("Local files", window, cx);
                });
                editor.args.update(cx, |field, cx| {
                    field.set_value(r#""input one.txt" """#, window, cx);
                });
                editor.cwd.update(cx, |field, cx| {
                    field.set_value("profile data", window, cx);
                });
                editor.env.update(cx, |field, cx| {
                    field.set_value("KWORK_PROFILE_MODE=local=demo", window, cx);
                });
                wb.save_launch_profile(window, cx);
                assert_eq!(wb.selected_launch_profile_name(), Some("Local files"));
                wb.run_ide_project(cx);
                let (id, args, cwd, program, env) = std::iter::from_fn(|| commands.try_recv().ok())
                    .find_map(|command| match command {
                        KarCommand::RunBuildCommand { id, args, cwd, program, env, .. } => {
                            Some((id, args, cwd, program, env))
                        }
                        _ => None,
                    })
                    .expect("run a configured K program");
                assert_eq!(program, PathBuf::from("k"));
                assert_eq!(cwd, data_dir);
                assert_eq!(env["KWORK_PROFILE_MODE"], "local=demo");
                assert_eq!(
                    args,
                    [
                        "run".into(),
                        entry.as_os_str().to_owned(),
                        "--color".into(),
                        "never".into(),
                        "--".into(),
                        "input one.txt".into(),
                        "".into(),
                    ]
                );
                wb.terminal_runs.retain(|run| run.id != id);
                let mut preview =
                    workspace_preview(&workspace, other.clone(), "fn main() {}".into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(&other, preview, wb.desktop_mode, window, cx);
                wb.select_k_entry(cx);
                assert_eq!(wb.selected_launch_profile_name(), None);
                wb.open_launch_profiles(window, cx);
                let editor = wb.debugger.profile_editor.as_ref().unwrap();
                assert!(matches!(&editor.target, LaunchTarget::K(path) if path == &workspace.join(other)));
                assert!(editor.args.read(cx).value(cx).is_empty());
            });
        });
    }
}
