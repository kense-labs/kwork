//! .NET solution selection and launch controls in the debug drawer.

use std::path::{Path, PathBuf};

use gpui::{prelude::*, *};

use super::{AfterBuild, Launch, LaunchTarget, PendingProgram};
use crate::{
    debugger::DebugAdapter,
    dotnet_project::{self, Configuration, DotnetInventory, DotnetTarget},
    launch_profiles::relative_target,
    ui_motion::{Tactile, soft_button_sm},
    ui_primitives::StudioPalette,
    workbench::{
        KarWorkbench, SourceLocation,
        build_tasks::{BuildOutput, ProjectSystem},
    },
};

#[derive(Clone, Default)]
pub(in crate::workbench) struct DotnetSettings {
    pub(super) scope: Option<PathBuf>,
    pub(in crate::workbench) configuration: Configuration,
}

impl KarWorkbench {
    pub(in crate::workbench) fn test_discovery_settings(
        &self,
        workspace: &Path,
    ) -> crate::test_explorer::DiscoverySettings {
        let settings = self
            .debugger
            .dotnet_settings
            .get(workspace)
            .cloned()
            .unwrap_or_else(|| self.saved_dotnet_settings(workspace));
        crate::test_explorer::DiscoverySettings {
            dotnet_scope: settings.scope,
            configuration: settings.configuration,
        }
    }

    pub(super) fn saved_dotnet_settings(&self, workspace: &Path) -> DotnetSettings {
        self.prefs
            .launch_profiles
            .get(workspace)
            .map_or_else(DotnetSettings::default, |saved| DotnetSettings {
                configuration: saved.dotnet_configuration,
                scope: saved
                    .dotnet_scope
                    .as_ref()
                    .map(|scope| workspace.join(scope)),
            })
    }

    pub(in crate::workbench) fn open_dotnet_projects(&mut self, cx: &mut Context<Self>) {
        self.discover_targets(ProjectSystem::Dotnet, None, cx);
    }

    pub(in crate::workbench) fn run_dotnet_project(&mut self, cx: &mut Context<Self>) {
        self.discover_targets(ProjectSystem::Dotnet, Some(Launch::Run), cx);
    }

    pub(in crate::workbench) fn build_dotnet(&mut self, test: bool, cx: &mut Context<Self>) {
        let intent = if test { Launch::Test } else { Launch::Build };
        self.discover_targets(ProjectSystem::Dotnet, Some(intent), cx);
    }

    pub(in crate::workbench) fn dotnet_projects_loaded(
        &mut self,
        workspace: PathBuf,
        result: Result<DotnetInventory, String>,
        cx: &mut Context<Self>,
    ) {
        let key = (workspace.clone(), ProjectSystem::Dotnet);
        self.debugger.loading.remove(&key);
        if self.debugger.inventory.as_ref() != Some(&key)
            || workspace != self.effective_workspace_dir()
        {
            return;
        }
        let inventory = match result {
            Ok(inventory) => inventory,
            Err(error) => {
                self.targets_loaded(key, Err(error), None, cx);
                return;
            }
        };
        self.debugger
            .dotnet_settings
            .entry(workspace.clone())
            .or_default()
            .scope = inventory.selected.clone();
        if inventory.selected.is_none() {
            self.debugger.dotnet = Some(inventory);
            self.debugger.message = Some(
                self.ui_locale
                    .pick(
                        "请选择要加载的解决方案或项目。",
                        "Select a solution or project to load.",
                    )
                    .into(),
            );
            cx.notify();
            return;
        }
        let preferred = if inventory.targets.len() == 1 {
            Some(0)
        } else {
            let active = self.active_source_path().map(|file| workspace.join(file));
            active.and_then(|file| {
                let mut targets = inventory.targets.iter().enumerate().filter(|(_, target)| {
                    target.project == file
                        || target
                            .project
                            .parent()
                            .is_some_and(|dir| file.starts_with(dir))
                });
                let (index, _) = targets.next()?;
                targets.next().is_none().then_some(index)
            })
        };
        let targets = inventory
            .targets
            .iter()
            .cloned()
            .map(LaunchTarget::Dotnet)
            .collect();
        self.debugger.dotnet = Some(inventory);
        self.targets_loaded(key, Ok(targets), preferred, cx);
    }

    pub(super) fn dotnet_scope_task(&mut self, intent: Launch, cx: &mut Context<Self>) {
        let root = self.effective_workspace_dir();
        let Some(settings) = self.debugger.dotnet_settings.get(&root) else {
            return;
        };
        let Some(scope) = settings.scope.clone() else {
            return;
        };
        let configuration = settings.configuration;
        if !self.can_start_build_task(&root, None, cx) {
            return;
        }
        let (command, args) = match intent {
            Launch::Build => (
                "build",
                dotnet_project::build_arguments(&scope, configuration, None),
            ),
            Launch::Test => (
                "test",
                dotnet_project::test_arguments(&root, &scope, configuration),
            ),
            _ => return,
        };
        let label = format!(
            "dotnet {command} {} · {}",
            dotnet_project::relative(&root, &scope).display(),
            configuration.name()
        );
        self.enqueue_build_task(BuildOutput::Dotnet, label, "dotnet".into(), args, cx);
        self.show_build_terminal(cx);
    }

    pub(super) fn launch_dotnet_target(
        &mut self,
        target: DotnetTarget,
        intent: Launch,
        cx: &mut Context<Self>,
    ) {
        let root = self.effective_workspace_dir();
        if self.debugger.execution.is_some() || !self.can_start_build_task(&root, None, cx) {
            return;
        }
        let project = dotnet_project::relative(&root, &target.project).display();
        let description = format!(
            "{project} · {} · {}",
            target.framework,
            target.configuration.name()
        );
        let identity = LaunchTarget::Dotnet(target.clone()).identity(&root);
        let debug = matches!(intent, Launch::Debug);
        if !matches!(intent, Launch::Run | Launch::Debug) {
            return;
        }
        self.debugger.next = None;
        if !debug && self.active_launch_options(&root, &identity).is_none() {
            let args = dotnet_project::run_arguments(&target);
            self.enqueue_build_task(
                BuildOutput::Dotnet,
                format!("dotnet run {description}"),
                "dotnet".into(),
                args,
                cx,
            );
            self.show_build_terminal(cx);
            return;
        }
        let Some(launch) = self.resolve_launch(&root, &identity, &target.working_directory, cx)
        else {
            return;
        };
        let args = dotnet_project::build_arguments(
            &target.project,
            target.configuration,
            Some(&target.framework),
        );
        let id = self.enqueue_build_task(
            BuildOutput::Dotnet,
            format!("dotnet build {description}"),
            "dotnet".into(),
            args,
            cx,
        );
        self.begin_launch_build(
            id,
            root,
            AfterBuild::Launch(PendingProgram {
                cargo: None,
                program: Some(target.assembly),
                adapter: DebugAdapter::NetCoreDbg,
                launch,
                debug,
            }),
            cx,
        );
        if !debug {
            self.show_build_terminal(cx);
        }
    }

    pub(super) fn render_dotnet_projects(
        &self,
        root: &Path,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(inventory) = &self.debugger.dotnet else {
            return Vec::new();
        };
        let loc = self.ui_locale;
        let configuration = self
            .debugger
            .dotnet_settings
            .get(root)
            .map_or_else(Configuration::default, |settings| settings.configuration);
        let mut rows = Vec::new();
        let configurations = [Configuration::Debug, Configuration::Release].map(|choice| {
            let root = root.to_owned();
            soft_button_sm(("dotnet-configuration", choice as usize), choice.name(), s)
                .lit(configuration == choice)
                .on_press(cx, move |this, _, cx| {
                    if root == this.effective_workspace_dir() && configuration != choice {
                        this.debugger
                            .dotnet_settings
                            .entry(root.clone())
                            .or_default()
                            .configuration = choice;
                        this.prefs.ide_build_release = choice == Configuration::Release;
                        this.prefs
                            .launch_profiles
                            .entry(root.clone())
                            .or_default()
                            .dotnet_configuration = choice;
                        this.save_prefs();
                        let next = this.debugger.next;
                        this.discover_targets(ProjectSystem::Dotnet, next, cx);
                    }
                })
        });
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(configurations)
                .into_any_element(),
        );
        for (index, scope) in inventory.scopes.iter().enumerate() {
            let root = root.to_owned();
            let label = dotnet_project::relative(&root, scope).display().to_string();
            let selected = inventory.selected.as_ref() == Some(scope);
            let scope = scope.clone();
            rows.push(
                Tactile::ghost(("dotnet-scope", index), s)
                    .w_full()
                    .justify_start()
                    .px(px(8.))
                    .h(px(26.))
                    .lit(selected)
                    .aria(label.clone())
                    .child(div().min_w_0().truncate().child(label))
                    .on_press(cx, move |this, _, cx| {
                        if root == this.effective_workspace_dir() && !selected {
                            this.debugger
                                .dotnet_settings
                                .entry(root.clone())
                                .or_default()
                                .scope = Some(scope.clone());
                            this.prefs
                                .launch_profiles
                                .entry(root.clone())
                                .or_default()
                                .dotnet_scope = Some(relative_target(&root, &scope));
                            this.save_prefs();
                            let next = this.debugger.next;
                            this.discover_targets(ProjectSystem::Dotnet, next, cx);
                        }
                    })
                    .into_any_element(),
            );
        }
        if inventory.selected.is_some() {
            let count = inventory.projects.len();
            let label = loc
                .pick(&format!("项目 ({count})"), &format!("Projects ({count})"))
                .to_owned();
            rows.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        soft_button_sm("dotnet-project-members", label, s)
                            .lit(self.debugger.show_dotnet_projects)
                            .on_press(cx, |this, _, cx| {
                                this.debugger.show_dotnet_projects =
                                    !this.debugger.show_dotnet_projects;
                                cx.notify();
                            }),
                    )
                    .child(
                        soft_button_sm("dotnet-build-scope", loc.pick("构建", "Build"), s)
                            .on_press(cx, |this, _, cx| this.dotnet_scope_task(Launch::Build, cx)),
                    )
                    .child(
                        soft_button_sm("dotnet-test-scope", loc.pick("测试", "Test"), s)
                            .on_press(cx, |this, _, cx| this.dotnet_scope_task(Launch::Test, cx)),
                    )
                    .into_any_element(),
            );
        }
        if self.debugger.show_dotnet_projects {
            for (index, path) in inventory.projects.iter().enumerate() {
                let Ok(file) = path.strip_prefix(root) else {
                    rows.push(
                        div()
                            .pl(px(14.))
                            .min_w_0()
                            .truncate()
                            .text_color(s.muted)
                            .child(path.display().to_string())
                            .into_any_element(),
                    );
                    continue;
                };
                let place = SourceLocation {
                    path: file.to_owned(),
                    line: 0,
                    column: 0,
                    utf16_column: true,
                };
                let label = file.display().to_string();
                rows.push(
                    Tactile::ghost(("dotnet-project", index), s)
                        .w_full()
                        .justify_start()
                        .pl(px(14.))
                        .h(px(24.))
                        .aria(label.clone())
                        .child(div().min_w_0().truncate().child(label))
                        .on_press(cx, move |this, window, cx| {
                            this.open_source_at(place.clone(), window, cx)
                        })
                        .into_any_element(),
                );
            }
        }
        rows.extend(inventory.warnings.iter().map(|message| {
            div()
                .text_color(s.muted)
                .child(message.clone())
                .into_any_element()
        }));
        rows
    }
}
