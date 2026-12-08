//! Native test list, run controls, and test results drawer.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{prelude::*, *};
use kui::primitives::editor::EditEvent;
use kui::{
    components::input::Input,
    primitives::pro_icons::{ProIcon, pro_icon},
};
use uuid::Uuid;

use super::{KarWorkbench, MainStageView, SourceLocation};
use crate::{
    kar_bridge::KarCommand,
    test_explorer::{Case, Catalog, Job, Outcome, TestKey, TestResult, Update},
    ui_motion::{Tactile, icon_button_sm, primary_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette, mono_font},
};

#[derive(Default)]
pub(super) struct TestExplorer {
    view: Option<ExplorerView>,
    inactive_view: Option<ExplorerView>,
    sessions: BTreeMap<PathBuf, Session>,
}

struct ExplorerView {
    workspace: PathBuf,
    search: Entity<Input>,
    failures_only: bool,
    selection: Option<TestKey>,
    scroll: UniformListScrollHandle,
}

#[derive(Default)]
struct Session {
    catalog: Catalog,
    results: BTreeMap<TestKey, TestResult>,
    job: Option<Uuid>,
    pending: BTreeSet<TestKey>,
    discovered: bool,
    cancelled: bool,
    run_all_after_discover: bool,
}

impl Session {
    fn failed(&self, key: &TestKey) -> bool {
        self.results
            .get(key)
            .is_some_and(|result| matches!(result.outcome, Outcome::Failed | Outcome::Error))
    }
}

#[derive(Clone)]
enum Run {
    All,
    Failed,
    One(TestKey),
    Group(TestKey),
}

impl KarWorkbench {
    pub(super) fn ensure_test_explorer_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.effective_workspace_dir();
        if !self.test_explorer_visible() {
            let search = cx.new(|cx| {
                Input::new(
                    "test-search",
                    self.ui_locale.pick("搜索测试", "Find tests"),
                    window,
                    cx,
                )
                .with_placeholder(
                    self.ui_locale.pick("测试名或项目", "Test name or project"),
                    cx,
                )
            });
            cx.subscribe(
                &search.read(cx).editor(),
                |this, _, event: &EditEvent, cx| {
                    if matches!(event, EditEvent::Changed) {
                        if let Some(view) = this.test_explorer.view.as_ref() {
                            view.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }
                        cx.notify();
                    }
                },
            )
            .detach();
            self.test_explorer
                .sessions
                .entry(workspace.clone())
                .or_default();
            self.test_explorer.view = Some(ExplorerView {
                workspace,
                search,
                failures_only: false,
                selection: None,
                scroll: UniformListScrollHandle::new(),
            });
        }
    }

    pub(super) fn open_test_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.ide_surface.bottom_extra_panel = None;
            self.ide_surface.problems.visible = false;
            self.ide_surface.output_visible = false;
        }
        self.ensure_test_explorer_view(window, cx);
        if !self.ide_active() {
            self.windows_build_form = None;
        }
        self.show_terminal_instead_of_debugger();
        self.main_stage_view = MainStageView::Conversation;
        self.set_bottom_terminal_open(true, cx);
        self.pty_needs_focus = false;
        cx.notify();
    }

    pub(crate) fn test_explorer_visible(&self) -> bool {
        self.test_explorer
            .view
            .as_ref()
            .is_some_and(|view| view.workspace == self.effective_workspace_dir())
    }

    pub(super) fn hide_test_explorer(&mut self) {
        self.test_explorer.view = None;
    }

    pub(super) fn swap_test_explorer_view(&mut self) {
        std::mem::swap(
            &mut self.test_explorer.view,
            &mut self.test_explorer.inactive_view,
        );
    }

    pub(super) fn test_explorer_busy(&self, workspace: &Path) -> bool {
        self.test_explorer
            .sessions
            .get(workspace)
            .is_some_and(|session| session.job.is_some())
    }

    pub(super) fn discover_ide_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_test_explorer(window, cx);
        self.discover_tests(cx);
    }

    pub(super) fn run_all_ide_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_test_explorer(window, cx);
        let ws = self.effective_workspace_dir();
        let needs_discover = self
            .test_explorer
            .sessions
            .get(&ws)
            .is_none_or(|s| s.catalog.cases.is_empty());
        if needs_discover {
            let session = self.test_explorer.sessions.entry(ws).or_default();
            session.run_all_after_discover = true;
            self.discover_tests(cx);
        } else {
            self.run_tests(Run::All, cx);
        }
    }

    pub(super) fn rerun_failed_ide_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_test_explorer(window, cx);
        self.run_tests(Run::Failed, cx);
    }

    fn discover_tests(&mut self, cx: &mut Context<Self>) {
        let workspace = self.effective_workspace_dir();
        if !self.test_explorer_visible() || !self.can_start_build_task(&workspace, None, cx) {
            return;
        }
        let settings = self.test_discovery_settings(&workspace);
        let session = self
            .test_explorer
            .sessions
            .entry(workspace.clone())
            .or_default();
        let id = Uuid::new_v4();
        session.job = Some(id);
        session.cancelled = false;
        self.bridge.send(KarCommand::TestExplorer {
            workspace,
            id,
            job: Job::Discover(settings),
        });
        cx.notify();
    }

    fn run_tests(&mut self, selection: Run, cx: &mut Context<Self>) {
        self.run_tests_inner(selection, false, cx);
    }

    fn run_tests_inner(&mut self, selection: Run, background_live: bool, cx: &mut Context<Self>) {
        let workspace = self.effective_workspace_dir();
        if !background_live
            && (!self.test_explorer_visible() || !self.can_start_build_task(&workspace, None, cx))
        {
            return;
        }
        if background_live
            && (self.is_workspace_build_busy(&workspace)
                || self.source_workspace_has_unsaved_files(&workspace))
        {
            return;
        }
        let Some(session) = self.test_explorer.sessions.get_mut(&workspace) else {
            return;
        };
        let selected = session
            .catalog
            .cases
            .iter()
            .filter(|case| match &selection {
                Run::All => true,
                Run::Failed => session.failed(&case.key),
                Run::One(key) => &case.key == key,
                Run::Group(key) => case.key.same_group(key),
            })
            .map(|case| case.key.clone())
            .collect::<BTreeSet<_>>();
        if selected.is_empty() {
            return;
        }
        let id = Uuid::new_v4();
        session.job = Some(id);
        session.cancelled = false;
        session.pending = selected.clone();
        self.bridge.send(KarCommand::TestExplorer {
            workspace,
            id,
            job: Job::Run {
                selected,
                catalog: session.catalog.cases.clone(),
                entire_groups: matches!(selection, Run::All | Run::Group(_)),
            },
        });
        cx.notify();
    }

    pub(super) fn test_explorer_update(
        &mut self,
        workspace: PathBuf,
        id: Uuid,
        update: Update,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self
            .test_explorer
            .sessions
            .get_mut(&workspace)
            .filter(|session| session.job == Some(id))
        else {
            return;
        };
        let mut trigger_run_all = false;
        match update {
            Update::Catalog(catalog) => {
                let keys = catalog
                    .cases
                    .iter()
                    .map(|case| &case.key)
                    .collect::<BTreeSet<_>>();
                session.results.retain(|key, _| keys.contains(key));
                if let Some(view) = self
                    .test_explorer
                    .view
                    .as_mut()
                    .filter(|view| view.workspace == workspace)
                    && view
                        .selection
                        .as_ref()
                        .is_some_and(|key| !keys.contains(key))
                {
                    view.selection = None;
                }
                session.catalog = catalog;
                session.discovered = true;
            }
            Update::Results(rows) => {
                for (key, result) in rows {
                    if session.pending.remove(&key) {
                        session.results.insert(key, result);
                    }
                }
            }
            Update::Finished { cancelled, error } => {
                let message = error.unwrap_or_else(|| {
                    self.ui_locale.pick(
                    "测试运行器没有返回这个测试的结果。请刷新测试列表。",
                    "The test runner returned no result for this test. Refresh the test list.",
                ).to_owned()
                });
                for key in std::mem::take(&mut session.pending) {
                    let result = if cancelled {
                        TestResult::cancelled()
                    } else {
                        TestResult::error(message.clone())
                    };
                    session.results.insert(key, result);
                }
                session.job = None;
                session.cancelled = cancelled;
                if session.run_all_after_discover {
                    session.run_all_after_discover = false;
                    if !cancelled && !session.catalog.cases.is_empty() {
                        trigger_run_all = true;
                    }
                }
            }
        }
        if trigger_run_all && workspace == self.effective_workspace_dir() {
            self.run_tests_inner(Run::All, false, cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_live_unit_testing(&mut self, cx: &mut Context<Self>) {
        self.live_unit_testing = !self.live_unit_testing;
        let on = self.live_unit_testing;
        self.notify_toast(
            if on {
                self.ui_locale.pick(
                    "已开启实时单元测试（保存源码后自动运行工作区测试）",
                    "Live Unit Testing enabled (saving source auto-runs workspace tests)",
                )
            } else {
                self.ui_locale.pick("已关闭实时单元测试", "Live Unit Testing disabled")
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn maybe_run_live_tests_on_save(&mut self, cx: &mut Context<Self>) {
        if !self.live_unit_testing {
            return;
        }
        let ws = self.effective_workspace_dir();
        let has_cases = self
            .test_explorer
            .sessions
            .get(&ws)
            .is_some_and(|s| s.job.is_none() && !s.catalog.cases.is_empty());
        if has_cases {
            self.run_tests_inner(Run::All, true, cx);
        }
    }

    pub(crate) fn refresh_workspace_coverage(&mut self, cx: &mut Context<Self>) {
        let ws = self.effective_workspace_dir();
        if let Some(report) = crate::ide_git_merge::discover_workspace_coverage(&ws) {
            let pct = report.overall_percentage();
            let files = report.files.len();
            self.coverage_report = Some(report);
            self.sync_coverage_markers(cx);
            self.notify_toast(
                format!(
                    "{}: {pct:.1}% ({files} files)",
                    self.ui_locale.pick("已加载代码覆盖率", "Loaded code coverage")
                ),
                cx,
            );
        } else {
            self.coverage_report = None;
            self.sync_coverage_markers(cx);
            self.notify_toast(
                self.ui_locale.pick(
                    "未找到 lcov.info 或 coverage.cobertura.xml，请先运行覆盖率采集（如 cargo llvm-cov --lcov --output-path lcov.info）",
                    "No lcov.info or coverage.cobertura.xml found (run e.g. `cargo llvm-cov --lcov --output-path lcov.info`)",
                ),
                cx,
            );
        }
        cx.notify();
    }

    pub(crate) fn render_test_explorer(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(view) = self.test_explorer.view.as_ref() else {
            return div().into_any_element();
        };
        let Some(session) = self.test_explorer.sessions.get(&view.workspace) else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let busy = session.job.is_some();
        let selected = view.selection.as_ref();
        let failure_count = session
            .catalog
            .cases
            .iter()
            .filter(|case| session.failed(&case.key))
            .count();
        let total = session.catalog.cases.len();
        let status = if busy && session.pending.is_empty() {
            if session.discovered {
                loc.pick("正在刷新…", "Refreshing…")
            } else {
                loc.pick("正在发现测试…", "Discovering tests…")
            }
            .to_owned()
        } else if busy {
            format!(
                "{} {}",
                loc.pick("待完成", "Remaining"),
                session.pending.len()
            )
        } else if session.cancelled {
            loc.pick("已取消", "Cancelled").to_owned()
        } else {
            format!(
                "{total} {} · {failure_count} {}",
                loc.pick("项测试", "tests"),
                loc.pick("失败", "failed")
            )
        };
        let in_ide = self.ide_active();
        let mut controls = div()
            .flex_none()
            .h(px(if in_ide { 28. } else { 34. }))
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(8.))
            .border_b_1()
            .border_color(s.line_soft)
            .when(!in_ide, |bar| {
                bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(FS_UI))
                        .child(loc.pick("测试资源管理器", "Test Explorer")),
                )
            })
            .child(
                div()
                    .when(in_ide, |d| d.flex_1().min_w_0().truncate())
                    .when(!in_ide, |d| d.flex_none())
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(status),
            );
        if let Some(id) = session.job {
            controls = controls.child(
                soft_button_sm("stop-tests", loc.pick("取消", "Cancel"), s)
                    .on_press(cx, move |this, _, _| {
                        this.bridge.send(KarCommand::KillWorkspaceCommand { id })
                    }),
            );
        } else {
            controls = controls
                .child(
                    icon_button_sm(
                        "discover-tests",
                        ProIcon::Refresh,
                        loc.pick("发现测试", "Discover tests"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| this.discover_tests(cx)),
                )
                .child(
                    soft_button_sm(
                        "toggle-live-unit-tests",
                        if self.live_unit_testing {
                            loc.pick("实时测试 ●", "Live Test ●")
                        } else {
                            loc.pick("实时测试", "Live Test")
                        },
                        s,
                    )
                    .lit(self.live_unit_testing)
                    .on_press(cx, |this, _, cx| this.toggle_live_unit_testing(cx)),
                )
                .child(
                    soft_button_sm(
                        "load-code-coverage",
                        if let Some(ref rep) = self.coverage_report {
                            format!(
                                "{} {:.0}%",
                                loc.pick("覆盖率", "Cov"),
                                rep.overall_percentage()
                            )
                        } else {
                            loc.pick("覆盖率", "Coverage").to_string()
                        },
                        s,
                    )
                    .lit(self.coverage_report.is_some())
                    .on_press(cx, |this, _, cx| this.refresh_workspace_coverage(cx)),
                )
                .when(total > 0, |bar| {
                    bar.child(
                        primary_button_sm("run-all-tests", loc.pick("运行全部", "Run all"), s)
                            .on_press(cx, |this, _, cx| this.run_tests(Run::All, cx)),
                    )
                })
                .when(failure_count > 0, |bar| {
                    bar.child(
                        soft_button_sm(
                            "rerun-failed-tests",
                            loc.pick("重跑失败项", "Rerun failed"),
                            s,
                        )
                        .on_press(cx, |this, _, cx| this.run_tests(Run::Failed, cx)),
                    )
                });
        }
        if !in_ide {
            controls = controls.child(
                icon_button_sm(
                    "close-test-explorer",
                    ProIcon::Close,
                    loc.pick("返回终端", "Return to terminal"),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.hide_test_explorer();
                    cx.notify();
                }),
            );
        }

        let filter = view.search.read(cx).value(cx).trim().to_lowercase();
        let mut rows: Vec<TestRow> = Vec::new();
        let mut current_group = None;
        for case in &session.catalog.cases {
            if (view.failures_only && !session.failed(&case.key))
                || (!filter.is_empty()
                    && !case.label.to_lowercase().contains(&filter)
                    && !case.group.to_lowercase().contains(&filter))
            {
                continue;
            }
            if current_group != Some(case.group.as_str()) {
                rows.push(TestRow::Group(case.group.clone()));
                current_group = Some(case.group.as_str());
            }
            rows.push(TestRow::Case {
                label: case.label.clone(),
                key: case.key.clone(),
                selected: selected == Some(&case.key),
                pending: session.pending.contains(&case.key),
                outcome: session.results.get(&case.key).map(|result| result.outcome),
            });
        }
        let count = rows.len();
        let rows = Arc::new(rows);
        let weak = cx.entity().downgrade();
        let palette = *s;
        let search = div()
            .flex()
            .flex_none()
            .w_full()
            .px(px(7.))
            .py(px(5.))
            .items_center()
            .gap(px(5.))
            .child(div().flex_1().min_w_0().child(view.search.clone()))
            .child(
                soft_button_sm("test-failures-only", loc.pick("仅失败", "Failed only"), s)
                    .lit(view.failures_only)
                    .on_press(cx, |this, _, cx| {
                        if let Some(view) = this.test_explorer.view.as_mut() {
                            view.failures_only = !view.failures_only;
                            view.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }
                        cx.notify();
                    }),
            );
        let mut listing = div()
            .flex()
            .flex_col()
            .h_full()
            .w(relative(0.47))
            .min_w_0()
            .border_r_1()
            .border_color(s.line_soft)
            .child(search);
        if count == 0 {
            let empty = if busy {
                loc.pick("正在扫描工作区", "Scanning the workspace")
            } else if total > 0 {
                loc.pick("没有匹配的测试", "No matching tests")
            } else if session.discovered {
                loc.pick("未发现测试", "No tests discovered")
            } else {
                loc.pick("发现测试", "Discover tests")
            };
            if !session.discovered && !busy {
                listing = listing.child(
                    div().px(px(10.)).py(px(7.)).child(
                        primary_button_sm("discover-first-tests", empty, s)
                            .on_press(cx, |this, _, cx| this.discover_tests(cx)),
                    ),
                );
            } else {
                listing = listing.child(
                    div()
                        .px(px(10.))
                        .py(px(7.))
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(empty),
                );
            }
        } else {
            listing = listing.child(
                uniform_list("test-explorer-rows", count, move |range, _, _| {
                    range
                        .map(|index| render_row(&rows[index], index, weak.clone(), loc, &palette))
                        .collect()
                })
                .track_scroll(&view.scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            );
        }
        let case =
            selected.and_then(|key| session.catalog.cases.iter().find(|case| &case.key == key));
        let result = case.and_then(|case| session.results.get(&case.key));
        let detailed = self.render_test_details(case, result, session, s, cx);
        let coverage_strip = self.coverage_report.as_ref().map(|rep| {
            let mut pills = div()
                .id("test-coverage-strip")
                .flex_none()
                .h(px(28.))
                .px(px(8.))
                .border_b_1()
                .border_color(s.line_soft)
                .bg(s.tray)
                .flex()
                .items_center()
                .gap(px(6.))
                .overflow_x_scroll()
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.pro.green_ink)
                        .child(format!(
                            "{} {:.1}% ({})",
                            loc.pick("代码覆盖率", "Coverage"),
                            rep.overall_percentage(),
                            rep.source_label
                        )),
                );
            for (ix, (rel, fc)) in rep.files.iter().take(12).enumerate() {
                let pct = fc.percentage();
                let open_rel = rel.clone();
                let badge_col = if pct >= 80.0 {
                    s.pro.green_ink
                } else if pct >= 50.0 {
                    s.pro.amber_ink
                } else {
                    s.pro.red_ink
                };
                let short_name = rel
                    .file_name()
                    .unwrap_or(rel.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                pills = pills.child(
                    div()
                        .id(("cov-file-pill", ix))
                        .flex_none()
                        .cursor_pointer()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(badge_col.opacity(0.35))
                        .bg(s.card)
                        .hover(|h| h.bg(s.soft))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |wb, _, window, cx| {
                                wb.open_workspace_code_tab(open_rel.clone(), cx);
                                wb.focus_source_editor(&open_rel, window, cx);
                            }),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(s.ink)
                                .child(short_name),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(badge_col)
                                .child(format!("{pct:.0}%")),
                        ),
                );
            }
            pills
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(controls)
            .when_some(coverage_strip, |col, strip| col.child(strip))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(listing)
                    .child(detailed),
            )
            .into_any_element()
    }

    fn render_test_details(
        &self,
        case: Option<&Case>,
        result: Option<&TestResult>,
        session: &Session,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let mut pane = div()
            .id("test-result-details")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(10.))
            .py(px(7.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(FS_META));
        if let Some(case) = case {
            let status = if session.pending.contains(&case.key) {
                loc.pick("等待结果", "Awaiting result")
            } else {
                status_text(result.map(|row| row.outcome), loc)
            };
            let duration = result
                .and_then(|row| row.duration)
                .map_or_else(String::new, |duration| {
                    format!(" · {} ms", duration.as_millis())
                });
            pane = pane
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(px(FS_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .child(case.label.clone()),
                )
                .child(
                    div()
                        .text_color(s.muted)
                        .child(format!("{status}{duration}")),
                );
            let mut actions = div().flex().gap(px(5.)).flex_wrap();
            if session.job.is_none() {
                let key = case.key.clone();
                actions = actions.child(
                    primary_button_sm("run-test-case", loc.pick("运行此测试", "Run test"), s)
                        .on_press(cx, move |this, _, cx| {
                            this.run_tests(Run::One(key.clone()), cx)
                        }),
                );
                let key = case.key.clone();
                actions = actions.child(
                    soft_button_sm("run-test-group", loc.pick("运行同组", "Run group"), s)
                        .on_press(cx, move |this, _, cx| {
                            this.run_tests(Run::Group(key.clone()), cx)
                        }),
                );
            }
            if let Some(place) = result
                .and_then(|row| row.location.as_ref())
                .or(case.location.as_ref())
            {
                let place = SourceLocation {
                    path: place.path.clone(),
                    line: place.line,
                    column: place.column,
                    utf16_column: false,
                };
                actions = actions.child(
                    soft_button_sm("open-test-location", loc.pick("打开源码", "Open source"), s)
                        .on_press(cx, move |this, window, cx| {
                            this.open_source_at(place.clone(), window, cx)
                        }),
                );
            }
            pane = pane.child(actions);
            if let Some(result) = result.filter(|row| !row.details.is_empty()) {
                pane = pane.child(
                    div()
                        .font_family(mono_font(cx))
                        .whitespace_normal()
                        .child(result.details.clone()),
                );
            }
        } else if session.catalog.warnings.is_empty() && !session.catalog.cases.is_empty() {
            pane = pane.child(
                div()
                    .text_color(s.muted)
                    .child(loc.pick("选择一个测试查看详情", "Select a test to view details")),
            );
        }
        if !session.catalog.warnings.is_empty() {
            pane = pane.child(
                div()
                    .text_color(s.pro.red_ink)
                    .child(loc.pick("发现测试时遇到问题", "Test discovery issues")),
            );
            for warning in &session.catalog.warnings {
                pane = pane.child(
                    div()
                        .font_family(mono_font(cx))
                        .whitespace_normal()
                        .child(warning.clone()),
                );
            }
        }
        pane.into_any_element()
    }
}

enum TestRow {
    Group(String),
    Case {
        label: String,
        key: TestKey,
        selected: bool,
        pending: bool,
        outcome: Option<Outcome>,
    },
}

fn render_row(
    row: &TestRow,
    index: usize,
    workbench: WeakEntity<KarWorkbench>,
    loc: crate::ui_primitives::UiLocale,
    s: &StudioPalette,
) -> AnyElement {
    let height = px(25.);
    match row {
        TestRow::Group(label) => div()
            .w_full()
            .h(height)
            .flex()
            .items_center()
            .px(px(8.))
            .text_size(px(FS_META))
            .text_color(s.muted)
            .font_weight(FontWeight::MEDIUM)
            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
            .into_any_element(),
        TestRow::Case {
            label,
            key,
            selected,
            pending,
            outcome,
        } => {
            let status = if *pending {
                loc.pick("待完成", "Pending")
            } else {
                status_text(*outcome, loc)
            };
            let (icon, color) = match (*pending, outcome) {
                (true, _) => (ProIcon::Refresh, s.muted),
                (_, Some(Outcome::Passed)) => (ProIcon::Check, s.pro.green_ink),
                (_, Some(Outcome::Failed | Outcome::Error)) => (ProIcon::Close, s.pro.red_ink),
                (_, _) => (ProIcon::Minus, s.muted),
            };
            let key = key.clone();
            Tactile::ghost(("test-explorer-row", index), s)
                .h(height)
                .w_full()
                .justify_start()
                .gap(px(6.))
                .px(px(12.))
                .aria(SharedString::from(format!("{label}, {status}")))
                .lit(*selected)
                .text_size(px(FS_META))
                .child(pro_icon(icon, 11., color))
                .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                .child(div().flex_none().text_color(color).child(status))
                .on_click(move |_, _, cx| {
                    let _ = workbench.update(cx, |this, cx| {
                        if let Some(view) = this.test_explorer.view.as_mut() {
                            view.selection = Some(key.clone());
                            cx.notify();
                        }
                    });
                })
                .into_any_element()
        }
    }
}

fn status_text(outcome: Option<Outcome>, loc: crate::ui_primitives::UiLocale) -> &'static str {
    match outcome {
        Some(Outcome::Passed) => loc.pick("通过", "Passed"),
        Some(Outcome::Failed) => loc.pick("失败", "Failed"),
        Some(Outcome::Skipped) => loc.pick("跳过", "Skipped"),
        Some(Outcome::Error) => loc.pick("错误", "Error"),
        Some(Outcome::Cancelled) => loc.pick("取消", "Cancelled"),
        None => loc.pick("未运行", "Not run"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::WorkbenchConfig;

    #[::core::prelude::v1::test]
    fn workspace_palette_selects_the_test_explorer_drawer() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace,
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
            workbench.update(cx, |view, cx| {
                view.toggle_command_palette(window, cx);
                view.cmd_query = "测试资源管理器".into();
                view.confirm_selected_palette_item(window, cx);
                assert!(view.test_explorer_visible());
                assert!(view.bottom_terminal_open);
                assert!(!view.pty_needs_focus);
                assert!(!view.command_palette_open);
                view.show_build_terminal(cx);
                assert!(!view.test_explorer_visible());
            });
        });
    }
}
