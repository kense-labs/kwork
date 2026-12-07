//! Visual Studio-style Project Properties & Dependency / Package Manager UI panel for KDE.

use std::path::PathBuf;

use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{EditEvent, Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};

use super::KarWorkbench;
use crate::{
    ide_project_props::{
        ProjectKind, ProjectPropertiesSnapshot, export_vscode_launch_json,
        import_portable_launch_profiles,
    },
    ui_motion::{Tactile, soft_button_sm},
    ui_primitives::{FS_META, StudioPalette, mono_font},
};

#[derive(Default)]
pub(crate) struct ProjectPropsWorkbench {
    pub workspace: Option<PathBuf>,
    pub snapshot: ProjectPropertiesSnapshot,
    pub add_pkg_input: Option<Entity<Editor>>,
    pub add_as_dev: bool,
}

impl KarWorkbench {
    pub(crate) fn refresh_project_properties(&mut self, cx: &mut Context<Self>) {
        let ws = self.effective_workspace_dir();
        let snap = ProjectPropertiesSnapshot::inspect(&ws);
        self.project_props.workspace = Some(ws);
        self.project_props.snapshot = snap;
        cx.notify();
    }

    fn ensure_project_props_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_props.add_pkg_input.is_some() {
            return;
        }
        let loc = self.ui_locale;
        let input = cx.new(|cx| {
            let mut ed = Editor::new(
                loc.pick("添加依赖包", "Add package"),
                InputMode::Single,
                window,
                cx,
            );
            ed.set_placeholder(loc.pick("输入包名（如 serde / Newtonsoft.Json）", "Package name (e.g. serde)"));
            ed.font_size = FS_META;
            ed
        });
        cx.subscribe_in(&input, window, |this, _, ev: &EditEvent, window, cx| {
            if matches!(ev, EditEvent::Submitted) {
                this.run_add_project_dependency(window, cx);
            }
        })
        .detach();
        self.project_props.add_pkg_input = Some(input);
    }

    fn run_add_project_dependency(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.project_props.add_pkg_input.clone() else {
            return;
        };
        let pkg = input.read(cx).value().trim().to_string();
        if pkg.is_empty() {
            return;
        }
        if !pkg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '@' | ':' | '=' | '+'))
        {
            self.notify_warning(
                self.ui_locale
                    .pick("包名包含不支持的特殊字符。", "Package name contains invalid characters."),
                cx,
            );
            return;
        }
        input.update(cx, |ed, cx| ed.set_value("", window, cx));
        let cmd = match self.project_props.snapshot.kind {
            Some(ProjectKind::Cargo) => {
                if self.project_props.add_as_dev {
                    format!("cargo add --dev {pkg}")
                } else {
                    format!("cargo add {pkg}")
                }
            }
            Some(ProjectKind::Dotnet) => format!("dotnet add package {pkg}"),
            _ => {
                self.notify_toast(
                    self.ui_locale.pick(
                        "当前项目类型请直接编辑配置文件添加依赖。",
                        "Edit the manifest directly for this project type.",
                    ),
                    cx,
                );
                return;
            }
        };
        self.run_terminal_command_str(cmd, window, cx);
        self.refresh_project_properties(cx);
    }

    fn run_remove_project_dependency(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cmd = match self.project_props.snapshot.kind {
            Some(ProjectKind::Cargo) => format!("cargo remove {name}"),
            Some(ProjectKind::Dotnet) => format!("dotnet remove package {name}"),
            _ => return,
        };
        self.run_terminal_command_str(cmd, window, cx);
        self.refresh_project_properties(cx);
    }

    pub(crate) fn render_project_properties_panel(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let ws = self.effective_workspace_dir();
        let snap = if self.project_props.workspace.as_deref() == Some(ws.as_path()) {
            self.project_props.snapshot.clone()
        } else {
            ProjectPropertiesSnapshot::inspect(&ws)
        };
        let kind_label = snap
            .kind
            .map(ProjectKind::label)
            .unwrap_or("Workspace");
        let is_release = self.prefs.ide_build_release;

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .px(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .child(pro_icon(ProIcon::Sliders, 13., s.pro.accent_info))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(FS_META))
                            .child(format!("{} · {kind_label}", snap.name)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Tactile::ghost("proj-props-refresh", s)
                            .size(px(22.))
                            .justify_center()
                            .tip(loc.pick("重新扫描项目属性", "Refresh project properties"))
                            .child(pro_icon(ProIcon::Refresh, 12., s.muted))
                            .on_press(cx, |wb, window, cx| {
                                wb.ensure_project_props_inputs(window, cx);
                                wb.refresh_project_properties(cx);
                            }),
                    )
                    .when_some(snap.manifest_path.clone(), |row, manifest| {
                        let rel = manifest
                            .strip_prefix(&ws)
                            .map(std::path::Path::to_path_buf)
                            .unwrap_or(manifest);
                        row.child(
                            soft_button_sm("proj-open-manifest", loc.pick("打开配置", "Manifest"), s)
                                .on_press(cx, move |wb, _, cx| {
                                    wb.open_workspace_code_tab(rel.clone(), cx);
                                }),
                        )
                    }),
            );

        let mut body = div()
            .id("kde-project-props-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(10.));

        // 1. Unified Build Configuration (Debug / Release across Cargo, .NET, CMake, K)
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .p(px(8.))
                .rounded(px(6.))
                .bg(s.card)
                .border_1()
                .border_color(s.line_soft)
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child(loc.pick("构建配置（全工具链同步）", "Build Configuration (Unified)")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            soft_button_sm("proj-cfg-debug", "Debug", s)
                                .lit(!is_release)
                                .on_press(cx, |wb, _, cx| wb.set_unified_build_release(false, cx)),
                        )
                        .child(
                            soft_button_sm("proj-cfg-release", "Release", s)
                                .lit(is_release)
                                .on_press(cx, |wb, _, cx| wb.set_unified_build_release(true, cx)),
                        )
                        .child(
                            soft_button_sm("proj-build-now", loc.pick("构建", "Build"), s)
                                .on_press(cx, |wb, _, cx| wb.build_selected_workspace(cx)),
                        )
                        .child(
                            soft_button_sm("proj-check-now", loc.pick("检查", "Check"), s)
                                .on_press(cx, |wb, _, cx| wb.check_selected_workspace(cx)),
                        ),
                ),
        );

        // 2. Metadata & Properties Grid
        let mut meta_rows = vec![
            (loc.pick("项目名称", "Project"), snap.name.clone()),
            (loc.pick("版本", "Version"), if snap.version.is_empty() { "—".into() } else { snap.version.clone() }),
            (loc.pick("标准 / 框架", "Edition / TFM"), if snap.edition_or_tfm.is_empty() { "—".into() } else { snap.edition_or_tfm.clone() }),
            (loc.pick("输出类型", "Output"), if snap.output_type.is_empty() { "—".into() } else { snap.output_type.clone() }),
        ];
        for (k, v) in &snap.properties {
            meta_rows.push((k.as_str(), v.clone()));
        }
        let mut meta_card = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(8.))
            .rounded(px(6.))
            .bg(s.card)
            .border_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.muted)
                    .child(loc.pick("项目属性", "Project Properties")),
            );
        for (k, v) in meta_rows {
            meta_card = meta_card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .text_size(px(FS_META))
                    .child(div().text_color(s.muted).child(k.to_string()))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font(cx))
                            .text_color(s.ink)
                            .child(v),
                    ),
            );
        }
        if !snap.features.is_empty() {
            let mut feat_row = div().flex().flex_wrap().gap(px(4.)).pt(px(4.));
            for f in snap.features.iter().take(12) {
                feat_row = feat_row.child(
                    div()
                        .px(px(6.))
                        .py(px(1.5))
                        .rounded(px(4.))
                        .bg(s.soft)
                        .font_family(mono_font(cx))
                        .text_size(px(10.5))
                        .text_color(s.pro.accent_info)
                        .child(f.clone()),
                );
            }
            meta_card = meta_card.child(feat_row);
        }
        body = body.child(meta_card);

        // 3. Portable Launch Settings (`.vscode/launch.json` & `.NET launchSettings.json`)
        let ws_import = ws.clone();
        let ws_export = ws.clone();
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .p(px(8.))
                .rounded(px(6.))
                .bg(s.card)
                .border_1()
                .border_color(s.line_soft)
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child(loc.pick("工作区启动配置", "Portable Launch Configs")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            soft_button_sm(
                                "proj-import-launch",
                                loc.pick("导入 launch.json", "Import launch.json"),
                                s,
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let items = import_portable_launch_profiles(&ws_import);
                                let count = items.len();
                                let msg = if count == 0 {
                                    loc.pick(
                                        "未找到 .vscode/launch.json 或 Properties/launchSettings.json",
                                        "No .vscode/launch.json or Properties/launchSettings.json found",
                                    )
                                    .to_string()
                                } else {
                                    match loc {
                                        crate::ui_primitives::UiLocale::Zh => {
                                            format!("已读取 {count} 个启动配置（可在调试器配置中切换）")
                                        }
                                        crate::ui_primitives::UiLocale::En => {
                                            format!("Imported {count} portable launch profile(s)")
                                        }
                                    }
                                };
                                wb.notify_toast(msg, cx);
                            }),
                        )
                        .child(
                            soft_button_sm(
                                "proj-export-launch",
                                loc.pick("导出 .vscode/launch.json", "Export launch.json"),
                                s,
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let default_list = vec![(
                                    "Kwork Debug".to_string(),
                                    crate::launch_profiles::LaunchOptions::default(),
                                )];
                                match export_vscode_launch_json(&ws_export, &default_list) {
                                    Ok(p) => wb.notify_toast(
                                        format!(
                                            "{}: {}",
                                            loc.pick("已导出", "Exported"),
                                            p.display()
                                        ),
                                        cx,
                                    ),
                                    Err(err) => wb.notify_warning(err.to_string(), cx),
                                }
                            }),
                        ),
                ),
        );

        // 4. Dependencies / Package Manager
        let mut deps_card = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(8.))
            .rounded(px(6.))
            .bg(s.card)
            .border_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.muted)
                            .child(format!(
                                "{} ({})",
                                loc.pick("依赖包管理", "Dependencies & Packages"),
                                snap.dependencies.len()
                            )),
                    )
                    .when(
                        matches!(snap.kind, Some(ProjectKind::Cargo | ProjectKind::Dotnet)),
                        |row| {
                            let is_cargo = snap.kind == Some(ProjectKind::Cargo);
                            row.child(
                                soft_button_sm(
                                    "proj-deps-update",
                                    if is_cargo {
                                        loc.pick("更新依赖", "cargo update")
                                    } else {
                                        loc.pick("还原包", "dotnet restore")
                                    },
                                    s,
                                )
                                .on_press(cx, move |wb, window, cx| {
                                    wb.run_terminal_command_str(
                                        if is_cargo {
                                            "cargo update".to_string()
                                        } else {
                                            "dotnet restore".to_string()
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )
                        },
                    ),
            );

        if matches!(snap.kind, Some(ProjectKind::Cargo | ProjectKind::Dotnet)) {
            if let Some(input) = &self.project_props.add_pkg_input {
                deps_card = deps_card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h(px(26.))
                                .px(px(6.))
                                .flex()
                                .items_center()
                                .bg(s.surface)
                                .border_1()
                                .border_color(s.line_soft)
                                .rounded(px(4.))
                                .child(input.clone()),
                        )
                        .when(snap.kind == Some(ProjectKind::Cargo), |row| {
                            row.child(
                                Tactile::ghost("proj-dep-dev-toggle", s)
                                    .h(px(24.))
                                    .px(px(5.))
                                    .lit(self.project_props.add_as_dev)
                                    .child(div().text_size(px(10.5)).child("dev"))
                                    .on_press(cx, |wb, _, cx| {
                                        wb.project_props.add_as_dev = !wb.project_props.add_as_dev;
                                        cx.notify();
                                    }),
                            )
                        })
                        .child(
                            soft_button_sm("proj-dep-add-btn", loc.pick("+ 添加", "+ Add"), s)
                                .on_press(cx, |wb, window, cx| {
                                    wb.run_add_project_dependency(window, cx)
                                }),
                        ),
                );
            } else {
                deps_card = deps_card.child(
                    soft_button_sm(
                        "proj-dep-init-input",
                        loc.pick("+ 安装新依赖包…", "+ Add Package…"),
                        s,
                    )
                    .on_press(cx, |wb, window, cx| {
                        wb.ensure_project_props_inputs(window, cx);
                        cx.notify();
                    }),
                );
            }
        }

        if snap.dependencies.is_empty() {
            deps_card = deps_card.child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("未检测到外部依赖声明。", "No external dependencies declared.")),
            );
        } else {
            let can_remove = matches!(snap.kind, Some(ProjectKind::Cargo | ProjectKind::Dotnet));
            for (idx, dep) in snap.dependencies.iter().take(60).enumerate() {
                let dep_name = dep.name.clone();
                deps_card = deps_card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px(px(6.))
                        .py(px(3.))
                        .rounded(px(4.))
                        .bg(s.surface)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(px(FS_META))
                                .text_color(s.ink)
                                .child(dep.name.clone()),
                        )
                        .child(
                            div()
                                .px(px(4.))
                                .py(px(1.))
                                .rounded(px(3.))
                                .bg(s.soft)
                                .text_size(px(10.))
                                .text_color(s.muted)
                                .child(dep.section.clone()),
                        )
                        .child(
                            div()
                                .max_w(px(88.))
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(px(11.))
                                .text_color(s.pro.accent_info)
                                .child(dep.version.clone()),
                        )
                        .when(can_remove && dep.section != "workspace" && dep.section != "project", |r| {
                            r.child(
                                Tactile::ghost(("proj-dep-rm", idx), s)
                                    .size(px(18.))
                                    .justify_center()
                                    .tip(loc.pick("移除依赖", "Remove package"))
                                    .child(pro_icon(ProIcon::Close, 10., s.muted))
                                    .on_press(cx, move |wb, window, cx| {
                                        wb.run_remove_project_dependency(dep_name.clone(), window, cx);
                                    }),
                            )
                        }),
                );
            }
        }
        body = body.child(deps_card);

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(s.surface)
            .child(header)
            .child(body)
            .into_any_element()
    }
}
