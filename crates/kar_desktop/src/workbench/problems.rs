//! Jump from the latest local build or current language diagnostics to source.

use std::collections::BTreeSet;

use gpui::{prelude::*, *};
use gpui_kit::base::input::DiagnosticSeverity;
use kui::primitives::pro_icons::{ProIcon, pro_icon};

use super::{KarWorkbench, SourceLocation};
use crate::{
    ui_motion::Tactile,
    ui_primitives::{FS_META, FS_TAG, StudioPalette, UiLocale, tnum_features},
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
            self.ide_surface.bottom_extra_panel = None;
            self.ide_surface.problems.visible = true;
            self.ide_surface.output_visible = false;
            self.pty_needs_focus = false;
            self.set_bottom_terminal_open(true, cx);
            cx.notify();
        }
    }

    pub(super) fn open_ide_problems_filtered(
        &mut self,
        errors_only: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if self.ide_active() {
            let next_filter = match errors_only {
                Some(true) => Some(Severity::Error),
                Some(false) => Some(Severity::Warning),
                None => None,
            };
            if self.bottom_terminal_open
                && self.ide_surface.problems.visible
                && self.ide_surface.problems.filter == next_filter
            {
                self.set_bottom_terminal_open(false, cx);
                return;
            }
            self.ide_surface.problems.filter = next_filter;
            self.open_ide_problems(cx);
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

    pub(super) fn problem_row_counts(rows: &[Problem]) -> (usize, usize, usize) {
        let mut errors = 0usize;
        let mut warnings = 0usize;
        for row in rows {
            match row.severity {
                Severity::Error => errors += 1,
                Severity::Warning => warnings += 1,
                Severity::Information => {}
            }
        }
        (errors, warnings, rows.len())
    }

    /// Fast path for the status bar & dock badge when the Problems panel is closed.
    /// Zero allocations when there are 0 or 1 raw diagnostics; exact deduplicated parity
    /// with `ide_problems` whenever multiple diagnostics exist.
    pub(super) fn ide_problem_counts(&self, cx: &App) -> (usize, usize, usize) {
        let workspace = self.effective_workspace_dir();
        let mut errors = 0usize;
        let mut warnings = 0usize;
        let mut total = 0usize;
        for ((root, _), doc) in &self.source_documents {
            if root != &workspace {
                continue;
            }
            let Some(items) = doc.editor.read(cx).diagnostics() else {
                continue;
            };
            for item in items.iter() {
                total += 1;
                if total > 1 {
                    return Self::problem_row_counts(&self.ide_problems(cx));
                }
                match item.severity {
                    DiagnosticSeverity::Error => errors += 1,
                    DiagnosticSeverity::Warning => warnings += 1,
                    _ => {}
                }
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
                total += 1;
                if total > 1 {
                    return Self::problem_row_counts(&self.ide_problems(cx));
                }
                if item.is_warning {
                    warnings += 1;
                } else {
                    errors += 1;
                }
            }
        }
        (errors, warnings, total)
    }

    pub(super) fn render_problem_status(
        &self,
        errors: usize,
        warnings: usize,
        s: &StudioPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let err_tip = match loc {
            UiLocale::Zh => format!("错误列表 · {errors} 个错误"),
            UiLocale::En => format!("Error List · {errors} errors"),
        };
        let warn_tip = match loc {
            UiLocale::Zh => format!("错误列表 · {warnings} 个警告"),
            UiLocale::En => format!("Error List · {warnings} warnings"),
        };
        let open = self.ide_surface.problems.visible && self.bottom_terminal_open;
        let cur = self.ide_surface.problems.filter;
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .font_features(tnum_features())
            .child(
                Tactile::ghost("ide-problems-status-errors", s)
                    .h(px(20.))
                    .px(px(5.))
                    .gap(px(3.))
                    .radius(4.)
                    .text_size(px(FS_TAG))
                    .aria(err_tip.clone())
                    .tip_above(err_tip)
                    .lit(open && cur == Some(Severity::Error))
                    .ink(
                        if errors > 0 { s.pro.red_ink } else { s.muted },
                        s.ink,
                    )
                    .child(pro_icon(
                        ProIcon::Close,
                        10.5,
                        if errors > 0 { s.pro.red_ink } else { s.muted },
                    ))
                    .child(errors.to_string())
                    .on_press(cx, |this, _, cx| {
                        this.open_ide_problems_filtered(Some(true), cx)
                    }),
            )
            .child(
                Tactile::ghost("ide-problems-status-warnings", s)
                    .h(px(20.))
                    .px(px(5.))
                    .gap(px(3.))
                    .radius(4.)
                    .text_size(px(FS_TAG))
                    .aria(warn_tip.clone())
                    .tip_above(warn_tip)
                    .lit(open && cur == Some(Severity::Warning))
                    .ink(
                        if warnings > 0 {
                            s.pro.amber_ink
                        } else {
                            s.muted
                        },
                        s.ink,
                    )
                    .child(pro_icon(
                        ProIcon::AlertTriangle,
                        10.5,
                        if warnings > 0 {
                            s.pro.amber_ink
                        } else {
                            s.muted
                        },
                    ))
                    .child(warnings.to_string())
                    .on_press(cx, |this, _, cx| {
                        this.open_ide_problems_filtered(Some(false), cx)
                    }),
            )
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
        let error_count = rows.iter().filter(|r| r.severity == Severity::Error).count();
        let warn_count = rows.iter().filter(|r| r.severity == Severity::Warning).count();
        let info_count = rows
            .iter()
            .filter(|r| r.severity == Severity::Information)
            .count();
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .h(px(28.))
            .flex_none()
            .border_b_1()
            .border_color(s.line_soft)
            .font_features(tnum_features());
        for (id, filter, label, count, tint) in [
            ("ide-problems-all", None, loc.pick("全部", "All"), rows.len(), s.muted),
            (
                "ide-problems-errors",
                Some(Severity::Error),
                loc.pick("错误", "Errors"),
                error_count,
                if error_count > 0 { s.pro.red_ink } else { s.muted },
            ),
            (
                "ide-problems-warnings",
                Some(Severity::Warning),
                loc.pick("警告", "Warnings"),
                warn_count,
                if warn_count > 0 { s.pro.amber_ink } else { s.muted },
            ),
            (
                "ide-problems-info",
                Some(Severity::Information),
                loc.pick("消息", "Messages"),
                info_count,
                s.muted,
            ),
        ] {
            let text = format!("{label} ({count})");
            header = header.child(
                Tactile::ghost(id, s)
                    .h(px(22.))
                    .px(px(7.))
                    .gap(px(4.))
                    .text_size(px(FS_TAG))
                    .lit(current == filter)
                    .ink(if current == filter { s.ink } else { tint }, s.ink)
                    .aria(text.clone())
                    .child(text)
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
                    .child(loc.pick("当前没有匹配的问题 — 生成无错误", "No matching problems — build clean")),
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
            let fix_place = place.clone();
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        Tactile::ghost(("ide-problem", index), s)
                            .flex_1()
                            .min_w_0()
                            .h(px(26.))
                            .px(px(5.))
                            .gap(px(7.))
                            .justify_start()
                            .text_size(px(FS_META))
                            .aria(aria.clone())
                            .tip(aria)
                            .child(pro_icon(
                                if row.severity == Severity::Error {
                                    ProIcon::Close
                                } else {
                                    ProIcon::AlertTriangle
                                },
                                11.5,
                                row.severity.color(s),
                            ))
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
                                        .flex_none()
                                        .min_w_0()
                                        .max_w(px(80.))
                                        .truncate()
                                        .text_color(s.muted)
                                        .child(code),
                                )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .min_w_0()
                                    .max_w(px(214.))
                                    .truncate()
                                    .text_color(s.muted)
                                    .child(path),
                            )
                            .on_press(cx, move |this, window, cx| {
                                this.open_source_at(place.clone(), window, cx)
                            }),
                    )
                    .child(
                        Tactile::ghost(("ide-problem-fix", index), s)
                            .size(px(22.))
                            .flex_none()
                            .justify_center()
                            .tip(loc.pick("跳转并快速修复", "Jump & Quick Fix"))
                            .child(pro_icon(ProIcon::Sparkles, 11., s.pro.amber_ink))
                            .on_press(cx, move |this, window, cx| {
                                let already_loaded =
                                    this.source_editor(&fix_place.path).is_some();
                                this.open_source_at(fix_place.clone(), window, cx);
                                if already_loaded {
                                    this.trigger_code_actions_active_source(window, cx);
                                } else {
                                    this.pending_quick_fix_path = Some(fix_place.path.clone());
                                }
                            }),
                    ),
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
        let col_header = div()
            .h(px(22.))
            .px(px(13.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(s.line_soft)
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(s.faint)
            .child(div().flex_1().min_w_0().truncate().child(loc.pick("说明", "Description")))
            .child(
                div()
                    .flex_none()
                    .w(px(214.))
                    .pr(px(24.))
                    .text_right()
                    .child(loc.pick("文件与行号", "File & Line")),
            );
        div()
            .size_full()
            .bg(s.stage)
            .flex()
            .flex_col()
            .child(header)
            .when(total > 0, |col| col.child(col_header))
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ide_language::LanguageEvent,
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
                wb.workspace_file_loaded(&path, preview, wb.desktop_mode, window, cx);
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
