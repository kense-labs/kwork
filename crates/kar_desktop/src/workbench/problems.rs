//! Jump from the latest local build or current language diagnostics to source.

use std::collections::BTreeSet;

use gpui::{prelude::*, *};
use gpui_kit::base::input::DiagnosticSeverity;
use kui::primitives::pro_icons::{ProIcon, pro_icon};

use super::{KarWorkbench, SourceLocation};
use crate::{
    ui_motion::{Tactile, icon_button_sm},
    ui_primitives::{FS_META, StudioPalette, UiLocale},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Error,
    Warning,
    Information,
}

impl Severity {
    fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Error => loc.pick("错误", "Error"),
            Self::Warning => loc.pick("警告", "Warning"),
            Self::Information => loc.pick("提示", "Information"),
        }
    }

    fn color(self, s: &StudioPalette) -> Hsla {
        match self {
            Self::Error => s.pro.red_ink,
            Self::Warning => s.pro.amber_ink,
            Self::Information => s.muted,
        }
    }
}

#[derive(Debug)]
pub(super) struct Problem {
    severity: Severity,
    message: String,
    location: SourceLocation,
    build: bool,
    code: Option<SharedString>,
}

#[derive(Default)]
pub(super) struct Problems {
    pub(super) visible: bool,
    filter: Option<Severity>,
}

impl KarWorkbench {
    pub(super) fn open_ide_problems(&mut self, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.ide_surface.problems.visible = true;
            self.pty_needs_focus = false;
            self.set_bottom_terminal_open(true, cx);
            cx.notify();
        }
    }

    pub(super) fn ide_problems(&self, cx: &App) -> Vec<Problem> {
        let workspace = self.effective_workspace_dir();
        let mut seen = BTreeSet::new();
        let mut rows = Vec::new();
        let mut add = |row: Problem| {
            let loc = &row.location;
            if seen.insert((
                loc.path.clone(),
                loc.line,
                loc.column,
                row.severity,
                row.message.trim().to_owned(),
            )) {
                rows.push(row);
            }
        };
        for ((root, path), doc) in &self.source_documents {
            if root != &workspace {
                continue;
            }
            let Some(items) = doc.editor.read(cx).diagnostics() else {
                continue;
            };
            for item in items.iter() {
                let severity = match item.severity {
                    DiagnosticSeverity::Error => Severity::Error,
                    DiagnosticSeverity::Warning => Severity::Warning,
                    _ => Severity::Information,
                };
                let position = item.diagnostic.range.start;
                add(Problem {
                    severity,
                    message: item.message.to_string(),
                    location: SourceLocation {
                        path: path.clone(),
                        line: position.line as usize,
                        column: position.character as usize,
                        utf16_column: true,
                    },
                    build: false,
                    code: item.code.clone(),
                });
            }
        }
        let latest = self
            .terminal_runs
            .iter()
            .rev()
            .filter(|run| run.cwd == workspace)
            .find_map(|run| {
                self.build_task_diagnostics
                    .get(&run.id)
                    .filter(|task| task.local())
            });
        if let Some(task) = latest {
            for item in &task.items {
                add(Problem {
                    severity: if item.is_warning {
                        Severity::Warning
                    } else {
                        Severity::Error
                    },
                    message: item.message.clone(),
                    location: item.location.clone(),
                    build: true,
                    code: None,
                });
            }
        }
        rows.sort_by(|a, b| {
            let a_loc = &a.location;
            let b_loc = &b.location;
            (a.severity, &a_loc.path, a_loc.line, a_loc.column).cmp(&(
                b.severity,
                &b_loc.path,
                b_loc.line,
                b_loc.column,
            ))
        });
        rows
    }

    pub(super) fn render_problem_status(
        &self,
        rows: &[Problem],
        s: &StudioPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let errors = rows
            .iter()
            .filter(|row| row.severity == Severity::Error)
            .count();
        let warnings = rows
            .iter()
            .filter(|row| row.severity == Severity::Warning)
            .count();
        let loc = self.ui_locale;
        let label = match loc {
            UiLocale::Zh => format!("问题 · {errors} 个错误 · {warnings} 个警告"),
            UiLocale::En => format!("Problems · {errors} errors · {warnings} warnings"),
        };
        Tactile::ghost("ide-problems-status", s)
            .h(px(23.))
            .px(px(5.))
            .gap(px(4.))
            .text_size(px(FS_META))
            .aria(label.clone())
            .tip(label)
            .lit(self.ide_surface.problems.visible && self.bottom_terminal_open)
            .child(pro_icon(
                ProIcon::AlertTriangle,
                11.,
                Severity::Warning.color(s),
            ))
            .child(format!("{errors} / {warnings}"))
            .on_press(cx, |this, _, cx| this.open_ide_problems(cx))
            .into_any_element()
    }

    pub(super) fn render_ide_problems(
        &self,
        rows: &[Problem],
        s: &StudioPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let current = self.ide_surface.problems.filter;
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .h(px(36.))
            .flex_none()
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .text_size(px(FS_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .pr(px(5.))
                    .child(loc.pick("问题", "Problems")),
            );
        for (id, filter, label) in [
            ("ide-problems-all", None, loc.pick("全部", "All")),
            (
                "ide-problems-errors",
                Some(Severity::Error),
                loc.pick("错误", "Errors"),
            ),
            (
                "ide-problems-warnings",
                Some(Severity::Warning),
                loc.pick("警告", "Warnings"),
            ),
            (
                "ide-problems-info",
                Some(Severity::Information),
                loc.pick("提示", "Info"),
            ),
        ] {
            header = header.child(
                Tactile::ghost(id, s)
                    .h(px(24.))
                    .px(px(6.))
                    .text_size(px(FS_META))
                    .lit(current == filter)
                    .aria(label)
                    .child(label)
                    .on_press(cx, move |this, _, cx| {
                        this.ide_surface.problems.filter = filter;
                        cx.notify();
                    }),
            );
        }
        let visible = rows
            .iter()
            .filter(|row| current.is_none_or(|severity| row.severity == severity));
        let total = visible.clone().count();
        let mut list = div()
            .id((
                "ide-problems-list",
                current.map_or(0, |severity| severity as usize + 1),
            ))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .py(px(4.));
        if total == 0 {
            list = list.child(
                div()
                    .px(px(5.))
                    .py(px(8.))
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("当前没有匹配的问题", "No matching problems")),
            );
        }
        for (index, row) in visible.take(400).enumerate() {
            let place = row.location.clone();
            let path = format!(
                "{}:{}:{}",
                place.path.display(),
                place.line + 1,
                place.column + 1
            );
            let source = if row.build {
                loc.pick("上次构建", "Last build")
            } else {
                loc.pick("语言服务", "Language server")
            };
            let aria = format!(
                "{} · {} · {path} · {source}",
                row.severity.label(loc),
                row.message
            );
            list = list.child(
                Tactile::ghost(("ide-problem", index), s)
                    .w_full()
                    .h(px(27.))
                    .px(px(5.))
                    .gap(px(7.))
                    .justify_start()
                    .text_size(px(FS_META))
                    .aria(aria.clone())
                    .tip(aria)
                    .child(pro_icon(ProIcon::AlertTriangle, 12., row.severity.color(s)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(row.message.clone()),
                    )
                    .when_some(row.code.clone(), |row, code| {
                        row.child(
                            div()
                                .max_w(px(80.))
                                .truncate()
                                .text_color(s.muted)
                                .child(code),
                        )
                    })
                    .child(
                        div()
                            .max_w(px(214.))
                            .truncate()
                            .text_color(s.muted)
                            .child(path),
                    )
                    .on_press(cx, move |this, window, cx| {
                        this.open_source_at(place.clone(), window, cx)
                    }),
            );
        }
        if total > 400 {
            list = list.child(
                div()
                    .py(px(5.))
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("显示前 400 项", "Showing the first 400 problems")),
            );
        }
        div()
            .size_full()
            .bg(s.stage)
            .flex()
            .flex_col()
            .child(
                header.child(div().flex_1()).child(
                    icon_button_sm(
                        "ide-problems-close",
                        ProIcon::Close,
                        loc.pick("关闭问题面板", "Close Problems"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| this.set_bottom_terminal_open(false, cx)),
                ),
            )
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ide_language::LanguageEvent,
        kar_bridge::KarBridgeEvent,
        prefs::DesktopMode,
        studio_hub::workspace_preview,
        workbench::{
            WorkbenchConfig,
            build_tasks::{BuildOutput, BuildTaskDiagnostics},
        },
    };
    use std::{path::PathBuf, sync::Arc};

    #[::core::prelude::v1::test]
    fn problems_merge_current_language_diagnostics_and_latest_local_build() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        let other = root.join("other");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::create_dir(&other).unwrap();
        let path = PathBuf::from("main.k");
        let source = "fn main() { let s = \"😀界\"; let b = missing_thing(); }\n";
        std::fs::write(workspace.join(&path), source).unwrap();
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
        let message = "unknown function: missing_thing";
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                let mut preview = workspace_preview(&workspace, path.clone(), source.into(), false);
                preview.editable = true;
                wb.on_bridge_event(
                    KarBridgeEvent::WorkspaceFileLoaded {
                        workspace: workspace.clone(),
                        requested: path.clone(),
                        preview,
                    },
                    window,
                    cx,
                );
                let record = serde_json::json!({
                    "severity": "error", "message": message, "file": "main.k", "line": 1, "col": 40,
                    "text": format!("main.k:1: error: {message}\n{source}"),
                })
                .to_string();
                for root in [&workspace, &other] {
                    let id = wb.register_terminal_run(root.clone(), "k check main.k".into(), cx);
                    wb.build_task_diagnostics
                        .insert(id, BuildTaskDiagnostics::new(BuildOutput::K));
                    assert!(wb.build_task_output(id, "[\n".into()).is_empty());
                    assert!(
                        wb.build_task_output(id, record.clone() + ",\n")
                            .contains(message)
                    );
                }
                let build = wb.ide_problems(cx);
                assert_eq!(build.len(), 1);
                assert_eq!((build[0].location.line, build[0].location.column), (0, 35));
                assert!(build[0].location.utf16_column && build[0].build);

                let items = vec![lsp_types::Diagnostic {
                    message: message.into(),
                    severity: Some(lsp_types::DiagnosticSeverity::ERROR),
                    range: lsp_types::Range::new(
                        lsp_types::Position::new(0, 35),
                        lsp_types::Position::new(0, 48),
                    ),
                    ..Default::default()
                }];
                wb.on_language(
                    LanguageEvent::Diagnostics {
                        workspace: workspace.clone(),
                        path: path.clone(),
                        text: Arc::from(source),
                        items,
                    },
                    cx,
                );
                let merged = wb.ide_problems(cx);
                assert_eq!(merged.len(), 1);
                assert!(!merged[0].build);
                wb.source_editor(&path).unwrap().update(cx, |editor, cx| {
                    editor.replace_all("fn main() {}\n", window, cx);
                });
            });
        });
        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                let rows = wb.ide_problems(cx);
                assert_eq!(rows.len(), 1);
                assert!(rows[0].build);
                let id = wb.register_terminal_run(workspace.clone(), "k check main.k".into(), cx);
                wb.build_task_diagnostics
                    .insert(id, BuildTaskDiagnostics::new(BuildOutput::K));
                assert!(wb.build_task_output(id, "[]\n".into()).is_empty());
                assert!(wb.ide_problems(cx).is_empty());
                wb.open_ide_problems(cx);
                assert!(wb.ide_surface.problems.visible && wb.bottom_terminal_open);
            });
        });
    }
}
