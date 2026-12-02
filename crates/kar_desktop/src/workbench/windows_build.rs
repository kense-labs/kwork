//! Windows build profile form and terminal task entry point.

use std::path::{Path, PathBuf};

use gpui::{prelude::*, *};
use kui::{components::input::Input, primitives::pro_icons::ProIcon};

use super::{
    KarWorkbench, MainStageView,
    build_tasks::{BuildOutput, BuildTaskDiagnostics},
};
use crate::{
    kar_bridge::KarCommand,
    remote_windows::{WindowsBuildProfile, WindowsTool, is_build_file},
    ui_motion::{icon_button_sm, primary_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette},
};

pub(super) struct WindowsBuildForm {
    workspace: PathBuf,
    host: Entity<Input>,
    project: Entity<Input>,
    configuration: Entity<Input>,
    platform: Entity<Input>,
    tool: WindowsTool,
}

impl WindowsBuildForm {
    fn profile(&self, cx: &App) -> WindowsBuildProfile {
        WindowsBuildProfile {
            host: self.host.read(cx).value(cx).trim().to_owned(),
            project: self.project.read(cx).value(cx).trim().to_owned(),
            configuration: self.configuration.read(cx).value(cx).trim().to_owned(),
            platform: self.platform.read(cx).value(cx).trim().to_owned(),
            tool: self.tool,
        }
    }
}

fn default_project(workspace: &Path) -> Option<PathBuf> {
    let mut files = std::fs::read_dir(workspace)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|entry| is_build_file(entry) && entry.is_file())
        .collect::<Vec<_>>();
    if files.len() != 1 {
        files.retain(|path| crate::dotnet_project::is_solution(path));
    }
    if files.len() != 1 {
        return None;
    }
    files
        .remove(0)
        .strip_prefix(workspace)
        .ok()
        .map(Path::to_owned)
}

impl KarWorkbench {
    pub(super) fn open_windows_build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_test_explorer();
        let workspace = self.effective_workspace_dir();
        let loc = self.ui_locale;
        if !self.windows_build_visible() {
            let profile = self
                .prefs
                .windows_build_profiles
                .get(&workspace)
                .cloned()
                .unwrap_or_else(|| {
                    let mut profile = WindowsBuildProfile::default();
                    if let Some(project) = self
                        .active_source_path()
                        .filter(|p| is_build_file(p))
                        .or_else(|| default_project(&workspace))
                    {
                        if crate::dotnet_project::is_project(&project) {
                            profile.tool = WindowsTool::Dotnet;
                        }
                        profile.project = project.to_string_lossy().replace('\\', "/");
                    }
                    profile
                });
            let mut input = |id: &'static str, label, placeholder, value: &str| {
                cx.new(|cx| {
                    let mut input =
                        Input::new(id, label, window, cx).with_placeholder(placeholder, cx);
                    input.set_value(value, window, cx);
                    input
                })
            };
            self.windows_build_form = Some(WindowsBuildForm {
                workspace,
                host: input(
                    "windows-build-host",
                    loc.pick("SSH 主机", "SSH host"),
                    "roylin",
                    &profile.host,
                ),
                project: input(
                    "windows-build-project",
                    loc.pick("解决方案或项目", "Solution or project"),
                    "src/App.slnx",
                    &profile.project,
                ),
                configuration: input(
                    "windows-build-configuration",
                    loc.pick("配置", "Configuration"),
                    "Debug",
                    &profile.configuration,
                ),
                platform: input(
                    "windows-build-platform",
                    loc.pick("平台（可选）", "Platform (optional)"),
                    "x64",
                    &profile.platform,
                ),
                tool: profile.tool,
            });
        }
        self.show_terminal_instead_of_debugger();
        self.main_stage_view = MainStageView::Conversation;
        self.set_bottom_terminal_open(true, cx);
        cx.notify();
    }

    pub(crate) fn windows_build_visible(&self) -> bool {
        self.windows_build_form
            .as_ref()
            .is_some_and(|form| form.workspace == self.effective_workspace_dir())
    }

    fn run_windows_build(&mut self, cx: &mut Context<Self>) {
        let workspace = self.effective_workspace_dir();
        let Some(form) = self
            .windows_build_form
            .as_ref()
            .filter(|form| form.workspace == workspace)
        else {
            return;
        };
        let profile = form.profile(cx);
        let project = match profile.validate() {
            Ok(project) => project,
            Err(error) => {
                self.notify_warning(error.to_string(), cx);
                return;
            }
        };
        if !workspace.join(&project).is_file() {
            self.notify_warning(
                self.ui_locale.pick(
                    "在当前工作区找不到这个项目文件。",
                    "The project file was not found in this workspace.",
                ),
                cx,
            );
            return;
        }
        if !self.can_start_build_task(&workspace, None, cx) {
            return;
        }
        self.prefs
            .windows_build_profiles
            .insert(workspace.clone(), profile.clone());
        self.save_prefs();
        let platform = if profile.platform.is_empty() {
            String::new()
        } else {
            format!(" · {}", profile.platform)
        };
        let title = format!(
            "{} · {} · {}{platform}",
            profile.host,
            project.display(),
            profile.configuration
        );
        let id = self.register_terminal_run(workspace.clone(), title, cx);
        self.build_task_diagnostics
            .insert(id, BuildTaskDiagnostics::new(BuildOutput::WindowsRemote));
        self.reveal_build_task = true;
        self.show_build_terminal(cx);
        self.bridge.send(KarCommand::RunWindowsBuild {
            id,
            workspace,
            profile,
        });
    }

    pub(crate) fn render_windows_build(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(form) = self.windows_build_form.as_ref() else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let title = loc.pick("Windows 远程构建", "Remote Windows build");
        let toolbar = div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(32.))
            .px(px(8.))
            .gap(px(6.))
            .border_b_1()
            .border_color(s.line_soft)
            .child(div().flex_1().text_size(px(FS_UI)).child(title))
            .child(
                primary_button_sm(
                    "start-windows-build",
                    loc.pick("上传并构建", "Upload and build"),
                    s,
                )
                .on_press(cx, |this, _, cx| this.run_windows_build(cx)),
            )
            .child(
                icon_button_sm(
                    "close-windows-build",
                    ProIcon::Close,
                    loc.pick("返回终端", "Return to terminal"),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.windows_build_form = None;
                    cx.notify();
                }),
            );
        let tools = [WindowsTool::Msbuild, WindowsTool::Dotnet]
            .into_iter()
            .enumerate()
            .map(|(index, tool)| {
                soft_button_sm(("windows-build-tool", index), tool.label(), s)
                    .lit(form.tool == tool)
                    .on_press(cx, move |this, _, cx| {
                        if let Some(form) = this.windows_build_form.as_mut() {
                            form.tool = tool;
                            cx.notify();
                        }
                    })
            });
        div().size_full().flex().flex_col()
            .child(toolbar)
            .child(div().id("windows-build-settings").flex_1().min_h_0().overflow_y_scroll().px(px(10.)).py(px(8.))
                .flex().flex_col().gap(px(10.))
                .child(div().flex().gap(px(8.)).child(div().flex_1().min_w_0().child(form.host.clone())).child(div().flex_1().min_w_0().child(form.project.clone())))
                .child(div().flex().gap(px(8.)).child(div().flex_1().min_w_0().child(form.configuration.clone())).child(div().flex_1().min_w_0().child(form.platform.clone())))
                .child(div().flex().items_center().gap(px(6.))
                    .child(div().text_size(px(FS_UI)).child(loc.pick("工具链", "Toolchain")))
                    .children(tools))
                .child(div().text_size(px(FS_META)).text_color(s.muted).child(loc.pick(
                    "构建会向该 SSH 主机发送已保存的工作区文件。Git 工作区遵循忽略规则。",
                    "A build sends the saved workspace files to this SSH host. Git workspaces honor ignore rules.",
                ))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::WorkbenchConfig;

    #[::core::prelude::v1::test]
    fn palette_opens_the_build_form_and_prefills_the_workspace_project() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        std::fs::write(workspace.join("App.csproj"), "<Project />").unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            docs_dir: temp.path().join("docs"),
            chat_dir: temp.path().join("chats"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (workbench, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        window.update(|window, cx| {
            workbench.update(cx, |workbench, cx| {
                workbench.toggle_command_palette(window, cx);
                workbench.cmd_query = "Windows 远程构建".into();
                workbench.confirm_selected_palette_item(window, cx);

                assert!(!workbench.command_palette_open);
                assert!(workbench.windows_build_visible());
                let form = workbench.windows_build_form.as_ref().unwrap();
                let profile = form.profile(cx);
                assert_eq!(form.workspace, workspace);
                assert_eq!(profile.project, "App.csproj");
                assert_eq!(profile.configuration, "Debug");
                assert_eq!(profile.tool, WindowsTool::Dotnet);
                assert!(profile.host.is_empty());
                assert!(workbench.terminal_runs.is_empty());
            });
        });
    }
}
