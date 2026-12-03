//! Place the thread Overview inspector outside the reading column at every panel width.

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

use gpui::{prelude::*, *};
use kar::{
    GoalSnapshot, NativeTask, TaskStatus,
    chat::{ChatTurn, Item, Role as KarRole, TurnStatus},
    observe::ToolActionKind,
};
use kui::{
    components::pro_chrome::pro_spring_f32,
    primitives::pro_icons::{ProIcon, pro_icon},
};
use serde_json::Value;

use super::activity::{self, Phase};
use crate::{
    client_store::BackgroundedCommand,
    studio_hub::TerminalRunRecord,
    types::{ChatAccessMode, unwrap_shell_command},
    ui_motion::{MenuPlacement, Tactile, isolated_spinner, menu_host},
    ui_primitives::{
        CTRL_SM_H, DETAILS_CARD_W, FS_META, FS_TAG, FS_UI, StudioPalette, frosted_card,
        render_file_diff_icon, render_skills_puzzle_icon, tnum_features,
    },
    workbench::{KarWorkbench, Menu},
};

const EDGE: f32 = 12.;
// Only re-open after there is a little extra room. A divider resting on the
// fit boundary can move a point in either direction as the window is resized.
const REOPEN_CLEARANCE: f32 = 12.;
const COLLAPSED_TASKS_LIMIT: usize = 1;
const EXPANDED_TASKS_LIMIT: usize = 12;
const COLLAPSED_GOALS_LIMIT: usize = 3;
const EXPANDED_GOALS_LIMIT: usize = 16;

enum Placement {
    Margin { max_h: f32 },
    Titlebar { width: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverviewStatus {
    Running,
    Completed,
    Paused,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OverviewSubagent {
    id: String,
    label: String,
    status: OverviewStatus,
    turn_idx: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OverviewTask {
    id: String,
    label: String,
    detail: String,
    status: OverviewStatus,
    turn_idx: Option<usize>,
    local_terminal: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OverviewGoal {
    id: String,
    title: String,
    status: OverviewStatus,
    turn_idx: Option<usize>,
    is_native: bool,
}

pub(super) fn margin_width(pane: f32, reading: f32, scale: f32, already_fits: bool) -> Option<f32> {
    let space = (pane - reading) / 2. - 2. * EDGE;
    let min = 208. * scale;
    let threshold = min + if already_fits { 0. } else { REOPEN_CLEARANCE };
    (space >= threshold).then(|| space.min(DETAILS_CARD_W.max(min)))
}

fn input_string_arg<'a>(input: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    let obj = input?.as_object()?;
    keys.iter().find_map(|key| {
        obj.get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn single_line_summary(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn status_from_phase(phase: Phase) -> OverviewStatus {
    match phase {
        Phase::Running => OverviewStatus::Running,
        Phase::Failed => OverviewStatus::Failed,
        Phase::Cancelled => OverviewStatus::Paused,
        Phase::Succeeded | Phase::Ended | Phase::Unfinished => OverviewStatus::Completed,
    }
}

fn collect_overview_subagents(
    turns: &[ChatTurn],
    runtime: &str,
    native_tasks: &[NativeTask],
) -> Vec<OverviewSubagent> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();

    for (turn_idx, turn) in turns.iter().enumerate() {
        let turn_running = turn.status == TurnStatus::Running;
        for entry in &turn.items {
            if let Item::Tool { id, activity } = &entry.item {
                let kind = activity.action(runtime).kind;
                let tool_lc = activity
                    .tool_name
                    .as_deref()
                    .or(activity.name.as_deref())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_subagent = kind == ToolActionKind::Subagent
                    || tool_lc.contains("subagent")
                    || tool_lc == "agent"
                    || tool_lc == "spawn_agent";
                if !is_subagent || !seen.insert(id.clone()) {
                    continue;
                }
                let raw_label = input_string_arg(
                    activity.input.as_ref(),
                    &["Role", "role", "agent_name", "description", "TypeName", "type_name"],
                )
                .or(activity.name.as_deref())
                .or(activity.tool_name.as_deref())
                .unwrap_or("Subagent");
                let label = single_line_summary(raw_label);
                rows.push(OverviewSubagent {
                    id: id.clone(),
                    label: if label.is_empty() {
                        "Subagent".into()
                    } else {
                        label
                    },
                    status: status_from_phase(activity::phase(activity, turn_running)),
                    turn_idx: Some(turn_idx),
                });
            }
        }
        for child_id in turn.child_sessions.keys() {
            let key = format!("child:{child_id}");
            if seen.insert(key.clone()) {
                let short_id: String = child_id.chars().take(12).collect();
                rows.push(OverviewSubagent {
                    id: key,
                    label: format!("Subagent · {short_id}"),
                    status: if turn_running {
                        OverviewStatus::Running
                    } else if turn.status == TurnStatus::Failed {
                        OverviewStatus::Failed
                    } else {
                        OverviewStatus::Completed
                    },
                    turn_idx: Some(turn_idx),
                });
            }
        }
    }

    for task in native_tasks {
        let title = task
            .summary
            .as_deref()
            .or(task.details.description.as_deref())
            .unwrap_or_default();
        let lower = title.to_ascii_lowercase();
        if (lower.contains("subagent") || lower.contains("子智能体"))
            && seen.insert(format!("native:{}", task.id))
        {
            let status = match task.status {
                TaskStatus::Running | TaskStatus::Pending => OverviewStatus::Running,
                TaskStatus::Paused => OverviewStatus::Paused,
                _ => OverviewStatus::Completed,
            };
            rows.push(OverviewSubagent {
                id: format!("native:{}", task.id),
                label: single_line_summary(title),
                status,
                turn_idx: None,
            });
        }
    }

    rows.reverse();
    rows.sort_by_key(|row| if row.status == OverviewStatus::Running { 0 } else { 1 });
    rows
}

fn collect_overview_tasks(
    turns: &[ChatTurn],
    runtime: &str,
    background_commands: &BTreeMap<String, BackgroundedCommand>,
    native_tasks: &[NativeTask],
    terminal_runs: &[TerminalRunRecord],
    workspace: &Path,
) -> Vec<OverviewTask> {
    let mut rows = Vec::new();
    let mut seen_tool_ids = HashSet::new();
    let mut turn_index_by_id = BTreeMap::new();
    for (idx, turn) in turns.iter().enumerate() {
        turn_index_by_id.insert(turn.id, idx);
    }

    for bg in background_commands.values() {
        let Some(&turn_idx) = turn_index_by_id.get(&bg.turn_id) else {
            continue;
        };
        seen_tool_ids.insert(bg.tool_id.clone());
        let label = single_line_summary(&unwrap_shell_command(&bg.command_summary));
        let status = if !bg.completed {
            OverviewStatus::Running
        } else if bg.exit_code.is_some_and(|code| code != 0) {
            OverviewStatus::Failed
        } else {
            OverviewStatus::Completed
        };
        rows.push(OverviewTask {
            id: format!("bg:{}", bg.tool_id),
            label: if label.is_empty() {
                bg.command_summary.clone()
            } else {
                label
            },
            detail: bg.command_summary.clone(),
            status,
            turn_idx: Some(turn_idx),
            local_terminal: false,
        });
    }

    for task in native_tasks {
        let title = task
            .summary
            .as_deref()
            .or(task.details.description.as_deref())
            .unwrap_or("Background task");
        let lower = title.to_ascii_lowercase();
        if lower.contains("subagent") || lower.contains("子智能体") {
            continue;
        }
        let status = match task.status {
            TaskStatus::Running | TaskStatus::Pending => OverviewStatus::Running,
            TaskStatus::Paused => OverviewStatus::Paused,
            _ => OverviewStatus::Completed,
        };
        let label = single_line_summary(title);
        rows.push(OverviewTask {
            id: format!("task:{}", task.id),
            label: label.clone(),
            detail: label,
            status,
            turn_idx: None,
            local_terminal: false,
        });
    }

    for (turn_idx, turn) in turns.iter().enumerate() {
        let turn_running = turn.status == TurnStatus::Running;
        for entry in &turn.items {
            if let Item::Tool { id, activity } = &entry.item {
                if seen_tool_ids.contains(id) {
                    continue;
                }
                let kind = activity.action(runtime).kind;
                let tool_lc = activity
                    .tool_name
                    .as_deref()
                    .or(activity.name.as_deref())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_cmd = kind == ToolActionKind::RunCommand
                    || matches!(
                        tool_lc.as_str(),
                        "run_command" | "bash" | "shell" | "exec_command" | "terminal"
                    );
                if !is_cmd {
                    continue;
                }
                seen_tool_ids.insert(id.clone());
                let raw_cmd = input_string_arg(
                    activity.input.as_ref(),
                    &["CommandLine", "command", "cmd", "script"],
                )
                .unwrap_or_default();
                let summary_hint = input_string_arg(
                    activity.input.as_ref(),
                    &["toolSummary", "description", "summary", "title"],
                )
                .or_else(|| {
                    activity
                        .name
                        .as_deref()
                        .filter(|n| !n.eq_ignore_ascii_case("run_command") && !n.eq_ignore_ascii_case("bash"))
                });
                let cleaned_cmd = single_line_summary(&unwrap_shell_command(raw_cmd));
                let label = summary_hint
                    .map(single_line_summary)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        if !cleaned_cmd.is_empty() {
                            cleaned_cmd.clone()
                        } else {
                            activity
                                .tool_name
                                .clone()
                                .unwrap_or_else(|| "Command".into())
                        }
                    });
                let detail = if cleaned_cmd.is_empty() {
                    label.clone()
                } else {
                    cleaned_cmd
                };
                rows.push(OverviewTask {
                    id: format!("cmd:{id}"),
                    label,
                    detail,
                    status: status_from_phase(activity::phase(activity, turn_running)),
                    turn_idx: Some(turn_idx),
                    local_terminal: false,
                });
            }
        }
    }

    for run in terminal_runs.iter().filter(|r| r.cwd == workspace) {
        let label = single_line_summary(&unwrap_shell_command(&run.command));
        let status = if run.running {
            OverviewStatus::Running
        } else if run.exit_code.is_some_and(|code| code != 0) {
            OverviewStatus::Failed
        } else {
            OverviewStatus::Completed
        };
        rows.push(OverviewTask {
            id: format!("term:{}", run.id),
            label: if label.is_empty() {
                run.command.clone()
            } else {
                label
            },
            detail: run.command.clone(),
            status,
            turn_idx: None,
            local_terminal: true,
        });
    }

    rows.reverse();
    rows.sort_by_key(|row| if row.status == OverviewStatus::Running { 0 } else { 1 });
    rows
}

fn is_goal_control_subcommand(objective: &str) -> bool {
    let lower = objective.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "" | "status" | "inspect" | "pause" | "stop" | "cancel" | "resume" | "complete" | "done"
            | "finish" | "clear" | "reset" | "remove" | "help"
    )
}

fn collect_overview_goals(
    turns: &[ChatTurn],
    native_goal: Option<&GoalSnapshot>,
) -> Vec<OverviewGoal> {
    let mut rows = Vec::new();
    for (turn_idx, turn) in turns.iter().enumerate() {
        let user_text = turn.items.iter().find_map(|entry| match &entry.item {
            Item::Message {
                role: KarRole::User,
                text,
                ..
            } if entry.source.path.is_empty() => Some(text.as_str()),
            _ => None,
        });
        let Some(prompt) = user_text else {
            continue;
        };
        let Some(raw_obj) = crate::aster::extract_draft_goal_objective(prompt) else {
            continue;
        };
        let objective = single_line_summary(raw_obj);
        if is_goal_control_subcommand(&objective) {
            continue;
        }
        let cancelled = turn.items.iter().any(|row| {
            matches!(
                &row.item,
                Item::Message {
                    role: KarRole::Assistant,
                    text,
                    ..
                } if text.contains("目标已取消") || text.contains("Goal cancelled")
            )
        });
        let status = if turn.status == TurnStatus::Running {
            OverviewStatus::Running
        } else if cancelled {
            OverviewStatus::Paused
        } else if turn.status == TurnStatus::Failed {
            OverviewStatus::Failed
        } else {
            OverviewStatus::Completed
        };
        rows.push(OverviewGoal {
            id: format!("goal-turn-{}", turn.id),
            title: objective,
            status,
            turn_idx: Some(turn_idx),
            is_native: false,
        });
    }

    if let Some(goal) = native_goal {
        let obj = single_line_summary(&goal.objective);
        if !obj.is_empty() {
            let status = match goal.status.as_str() {
                "active" => OverviewStatus::Running,
                "complete" => OverviewStatus::Completed,
                "paused" => OverviewStatus::Paused,
                "blocked" | "failed" => OverviewStatus::Failed,
                _ => OverviewStatus::Completed,
            };
            if let Some(existing) = rows.iter_mut().rev().find(|g| g.title == obj) {
                existing.status = status;
                existing.is_native = true;
            } else {
                rows.push(OverviewGoal {
                    id: "goal-native".into(),
                    title: obj,
                    status,
                    turn_idx: None,
                    is_native: true,
                });
            }
        }
    }

    rows.reverse();
    rows
}

fn render_more_vertical_dots(color: Hsla) -> Div {
    let dot = || div().size(px(2.4)).rounded_full().bg(color);
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.5))
        .child(dot())
        .child(dot())
        .child(dot())
}

fn render_count_badge(count: usize, s: &StudioPalette) -> Div {
    div()
        .h(px(17.))
        .min_w(px(17.))
        .px(px(5.))
        .rounded_full()
        .bg(if s.dark {
            white().opacity(0.08)
        } else {
            black().opacity(0.06)
        })
        .flex()
        .items_center()
        .justify_center()
        .font_features(tnum_features())
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.muted)
        .child(count.to_string())
}

fn render_status_circle(
    id: impl Into<SharedString>,
    status: OverviewStatus,
    s: &StudioPalette,
    window: Option<&mut Window>,
    cx: &mut App,
) -> AnyElement {
    match status {
        OverviewStatus::Running => {
            if let Some(win) = window {
                div()
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(isolated_spinner(id.into(), 13., s.muted, win, cx))
                    .into_any_element()
            } else {
                div()
                    .size(px(13.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(s.primary)
                    .into_any_element()
            }
        }
        OverviewStatus::Completed => div()
            .size(px(14.))
            .flex_none()
            .rounded_full()
            .border_1()
            .border_color(s.muted.opacity(0.55))
            .flex()
            .items_center()
            .justify_center()
            .child(pro_icon(ProIcon::Check, 8.5, s.muted))
            .into_any_element(),
        OverviewStatus::Paused => div()
            .size(px(14.))
            .flex_none()
            .rounded_full()
            .border_1()
            .border_color(s.pro.amber_ink.opacity(0.65))
            .flex()
            .items_center()
            .justify_center()
            .child(pro_icon(ProIcon::Pause, 7.5, s.pro.amber_ink))
            .into_any_element(),
        OverviewStatus::Failed => div()
            .size(px(14.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(pro_icon(ProIcon::AlertTriangle, 13., s.pro.red_ink))
            .into_any_element(),
    }
}

impl KarWorkbench {
    pub(super) fn thread_details_reveal(&self, window: &mut Window, cx: &mut Context<Self>) -> f32 {
        pro_spring_f32(
            "thread-details-reveal",
            f32::from(self.thread_details_margin_available && self.thread_details_open),
            0.15,
            window,
            cx,
        )
        .clamp(0., 1.)
    }

    pub(super) fn thread_body_with_details(
        &self,
        body: AnyElement,
        margin: Option<f32>,
        height_fits: Entity<bool>,
        reveal: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let required = 236. + EDGE;
        let viewport_h = f32::from(window.viewport_size().height);
        let max_card_h = (viewport_h - 116.).clamp(240., 680.);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(body)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let room = f32::from(bounds.size.height);
                        let was_visible = *height_fits.read(cx);
                        let fits =
                            room >= required + if was_visible { 0. } else { REOPEN_CLEARANCE };
                        if fits != was_visible {
                            height_fits.update(cx, |value, _| *value = fits);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when_some(margin.filter(|_| reveal > 0.001), |pane, width| {
                pane.child(
                    div()
                        .absolute()
                        .right(px(EDGE))
                        .top(px(6. + (1. - reveal) * -3.))
                        .w(px(width))
                        .opacity(reveal)
                        .child(self.details_controls(
                            Placement::Margin { max_h: max_card_h },
                            s,
                            Some(window),
                            cx,
                        )),
                )
            })
            .into_any_element()
    }

    /// In a narrow pane an explicit inspection borrows the existing title bar.
    /// The toggle stays in place, and the document and transcript keep their viewport.
    pub(crate) fn details_titlebar_controls(
        &self,
        width: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id("thread-details-titlebar-controls")
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .child(self.details_controls(
                Placement::Titlebar {
                    width: width.max(1.),
                },
                s,
                None,
                cx,
            ))
    }

    fn details_controls(
        &self,
        placement: Placement,
        s: &StudioPalette,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let demo = matches!(self.access_mode, ChatAccessMode::DemoShowcase);
        let branch = if demo {
            "feat/offline-sync"
        } else {
            self.current_chat_id()
                .and_then(|id| self.project_registry.worktree_for(id))
                .map(|wt| wt.branch.as_str())
                .or(self.git_snapshot.current_branch.as_deref())
                .unwrap_or("HEAD")
        };
        let (added, deleted) = if demo {
            (71, 2)
        } else {
            self.git_snapshot.line_stats()
        };
        let dirty_count = self.git_snapshot.dirty_count();
        let overflow_open = matches!(
            self.open_menu,
            Some(Menu::DetailsOpenIn | Menu::DetailsBranch | Menu::DetailsScripts)
        );
        let overflow_menu: AnyElement = match self.open_menu {
            Some(Menu::DetailsBranch) => self.render_git_branch_menu(
                Menu::DetailsBranch,
                &self.git_snapshot,
                branch,
                MenuPlacement::BelowEnd,
                s,
                cx,
            ),
            Some(Menu::DetailsScripts) => self.render_details_scripts_menu(s, cx),
            _ => self.render_details_open_in_menu(s, cx),
        };

        // Compact titlebar fallback for narrow viewports.
        if let Placement::Titlebar { width } = placement {
            let scale = f32::from(s.font_size(FS_UI)) / FS_UI;
            let small = width < 500. * scale;
            let icons_only = width < 260. * scale;
            let btn = |id, title: &'static str| {
                Tactile::ghost(id, s)
                    .h(px(CTRL_SM_H))
                    .min_w(px(CTRL_SM_H))
                    .px(px(6.))
                    .gap(px(5.))
                    .justify_center()
                    .aria(title)
            };
            return div()
                .id("thread-details-card")
                .role(Role::Region)
                .aria_label(loc.pick("会话环境概览", "Session Overview"))
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(3.))
                .text_size(s.font_size(FS_META))
                .text_color(s.text)
                .child(
                    btn("details-open-changes", loc.pick("审查变更", "Review changes"))
                        .when(icons_only, |b| b.tip(loc.pick("审查变更", "Review changes")))
                        .child(render_file_diff_icon(14., s.muted))
                        .when(!small, |b| b.child(loc.pick("审查", "Review")))
                        .font_features(tnum_features())
                        .when(!icons_only && (added > 0 || deleted > 0), |b| {
                            b.child(div().text_color(s.pro.green_ink).child(format!("+{added}")))
                                .child(div().text_color(s.pro.red_ink).child(format!("-{deleted}")))
                        })
                        .on_press(cx, |this, _, cx| this.open_git_workbench_tab(cx)),
                )
                .child(
                    btn("details-tb-files", loc.pick("文件", "Files"))
                        .when(small, |b| b.tip(loc.pick("文件", "Files")))
                        .child(pro_icon(ProIcon::PageDoc, 14., s.muted))
                        .when(!small, |b| b.child(loc.pick("文件", "Files")))
                        .on_press(cx, |this, _, cx| this.open_files_dock_tab(cx)),
                )
                .child(
                    btn("details-tb-terminal", loc.pick("终端", "Terminal"))
                        .when(small, |b| b.tip(loc.pick("终端", "Terminal")))
                        .lit(self.bottom_terminal_open)
                        .child(pro_icon(ProIcon::Terminal, 14., s.muted))
                        .when(!small, |b| b.child(loc.pick("终端", "Terminal")))
                        .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx)),
                )
                .child(
                    btn("details-tb-extensions", loc.pick("扩展", "Extensions"))
                        .when(small, |b| b.tip(loc.pick("扩展", "Extensions")))
                        .child(render_skills_puzzle_icon(14., s.muted))
                        .when(!small, |b| b.child(loc.pick("扩展", "Extensions")))
                        .on_press(cx, |this, _, cx| this.open_plugins_stage(cx)),
                )
                .child(div().flex_1())
                .child(menu_host(
                    Tactile::ghost("details-overflow-btn", s)
                        .size(px(CTRL_SM_H))
                        .justify_center()
                        .lit(overflow_open)
                        .tip(loc.pick("环境与工作区操作", "Environment & workspace actions"))
                        .child(render_more_vertical_dots(s.muted))
                        .on_press(cx, |this, _, cx| {
                            if matches!(
                                this.open_menu,
                                Some(Menu::DetailsOpenIn | Menu::DetailsBranch | Menu::DetailsScripts)
                            ) {
                                this.open_menu = None;
                                cx.notify();
                            } else {
                                this.toggle_menu(Menu::DetailsOpenIn, cx);
                            }
                        }),
                    overflow_menu,
                ))
                .into_any_element();
        }

        let Placement::Margin { max_h } = placement else {
            unreachable!();
        };

        let runtime = self.effective_runtime();
        let workspace = self.effective_workspace_dir();
        let subagents = collect_overview_subagents(
            &self.projected.turns,
            &runtime,
            &self.projected.tasks,
        );
        let tasks = collect_overview_tasks(
            &self.projected.turns,
            &runtime,
            &self.client_reducer.background_commands,
            &self.projected.tasks,
            &self.terminal_runs,
            &workspace,
        );
        let goals = collect_overview_goals(&self.projected.turns, self.current_goal());

        let action_row = |id: &'static str, label: &'static str| {
            Tactile::ghost(id, s)
                .w_full()
                .h(px(30.))
                .px(px(8.))
                .gap(px(9.))
                .radius(6.)
                .aria(label)
                .text_size(s.font_size(FS_UI))
                .ink(s.ink, s.ink)
        };

        // 1. Top Fixed Header + 4 Core Quick Actions (Review, Files, Terminal, Extensions)
        let header_row = div()
            .w_full()
            .h(px(26.))
            .pl(px(8.))
            .pr(px(2.))
            .mb(px(2.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.muted)
                    .child(loc.pick("概览", "Overview")),
            )
            .child(menu_host(
                Tactile::ghost("details-overflow-btn", s)
                    .size(px(22.))
                    .radius(5.)
                    .justify_center()
                    .lit(overflow_open)
                    .tip(loc.pick("环境与工作区操作", "Environment & workspace actions"))
                    .child(render_more_vertical_dots(s.muted))
                    .on_press(cx, |this, _, cx| {
                        if matches!(
                            this.open_menu,
                            Some(Menu::DetailsOpenIn | Menu::DetailsBranch | Menu::DetailsScripts)
                        ) {
                            this.open_menu = None;
                            cx.notify();
                        } else {
                            this.toggle_menu(Menu::DetailsOpenIn, cx);
                        }
                    }),
                overflow_menu,
            ));

        let review_row = action_row("details-open-changes", loc.pick("审查", "Review"))
            .child(render_file_diff_icon(14.5, s.muted))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(loc.pick("审查", "Review")),
            )
            .font_features(tnum_features())
            .when(added > 0 || deleted > 0, |row| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().text_color(s.pro.green_ink).child(format!("+{added}")))
                        .child(div().text_color(s.pro.red_ink).child(format!("-{deleted}"))),
                )
            })
            .when(added == 0 && deleted == 0 && dirty_count > 0, |row| {
                row.child(render_count_badge(dirty_count, s))
            })
            .on_press(cx, |this, _, cx| this.open_git_workbench_tab(cx));

        let files_row = action_row("details-open-files", loc.pick("文件", "Files"))
            .child(pro_icon(ProIcon::PageDoc, 14.5, s.muted))
            .child(loc.pick("文件", "Files"))
            .on_press(cx, |this, _, cx| this.open_files_dock_tab(cx));

        let terminal_row = action_row("details-toggle-terminal", loc.pick("终端", "Terminal"))
            .child(pro_icon(ProIcon::Terminal, 14.5, s.muted))
            .child(loc.pick("终端", "Terminal"))
            .when(self.bottom_terminal_open, |row| {
                row.child(div().flex_1()).child(
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(s.pro.green),
                )
            })
            .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx));

        let extensions_row = action_row("details-open-extensions", loc.pick("扩展", "Extensions"))
            .child(render_skills_puzzle_icon(14.5, s.muted))
            .child(loc.pick("扩展", "Extensions"))
            .child(div().flex_1())
            .child(pro_icon(ProIcon::ChevronRight, 11.5, s.muted))
            .on_press(cx, |this, _, cx| this.open_plugins_stage(cx));

        let top_section = div()
            .w_full()
            .px(px(6.))
            .pt(px(6.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(header_row)
            .child(review_row)
            .child(files_row)
            .child(terminal_row)
            .child(extensions_row);

        // 2. Subagents Section
        let subagents_count = subagents.len();
        let has_running_subagent = subagents
            .iter()
            .any(|s| s.status == OverviewStatus::Running);
        let show_subagents_list =
            subagents_count > 0 && (self.details_subagents_expanded || has_running_subagent);

        let mut subagents_section = div()
            .w_full()
            .px(px(6.))
            .py(px(8.))
            .border_t_1()
            .border_color(s.line_soft)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                Tactile::ghost("details-subagents-hdr", s)
                    .w_full()
                    .h(px(24.))
                    .px(px(6.))
                    .gap(px(7.))
                    .radius(5.)
                    .disabled(subagents_count == 0)
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.muted)
                            .child(loc.pick("子智能体", "Subagents")),
                    )
                    .child(render_count_badge(subagents_count, s))
                    .when(subagents_count > 0, |hdr| {
                        hdr.child(div().flex_1()).child(pro_icon(
                            if show_subagents_list {
                                ProIcon::ChevronDown
                            } else {
                                ProIcon::ChevronRight
                            },
                            10.,
                            s.faint,
                        ))
                    })
                    .on_press(cx, |this, _, cx| {
                        this.details_subagents_expanded = !this.details_subagents_expanded;
                        cx.notify();
                    }),
            );
        if show_subagents_list {
            for (idx, sub) in subagents.iter().take(6).enumerate() {
                let turn_idx = sub.turn_idx;
                let tip_text = sub.label.clone();
                let icon = render_status_circle(
                    format!("ov-sub-{idx}"),
                    sub.status,
                    s,
                    window.as_deref_mut(),
                    cx,
                );
                subagents_section = subagents_section.child(
                    Tactile::ghost(("details-sub-row", idx), s)
                        .w_full()
                        .min_w_0()
                        .h(px(26.))
                        .px(px(6.))
                        .gap(px(7.))
                        .radius(5.)
                        .tip(tip_text)
                        .child(icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_META))
                                .text_color(if sub.status == OverviewStatus::Running {
                                    s.ink
                                } else {
                                    s.text
                                })
                                .child(sub.label.clone()),
                        )
                        .on_press(cx, move |this, _, cx| {
                            if let Some(ix) = turn_idx {
                                this.chat_scroll.scroll_to_item(ix);
                                cx.notify();
                            }
                        }),
                );
            }
        }

        // 3. Background Tasks Section
        let tasks_count = tasks.len();
        let visible_tasks = if self.details_tasks_expanded {
            EXPANDED_TASKS_LIMIT
        } else {
            COLLAPSED_TASKS_LIMIT
        };
        let mut tasks_section = div()
            .w_full()
            .px(px(6.))
            .py(px(8.))
            .border_t_1()
            .border_color(s.line_soft)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .w_full()
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.muted)
                            .child(loc.pick("后台任务", "Background Tasks")),
                    )
                    .child(render_count_badge(tasks_count, s)),
            );
        if tasks.is_empty() {
            tasks_section = tasks_section.child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(s.faint)
                    .child(loc.pick("暂无后台任务", "No background tasks")),
            );
        } else {
            for (idx, task) in tasks.iter().take(visible_tasks).enumerate() {
                let turn_idx = task.turn_idx;
                let local_terminal = task.local_terminal;
                let lead: AnyElement = if task.status == OverviewStatus::Running {
                    render_status_circle(
                        format!("ov-task-{idx}"),
                        task.status,
                        s,
                        window.as_deref_mut(),
                        cx,
                    )
                } else {
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(pro_icon(ProIcon::ChevronRight, 10.5, s.muted))
                        .into_any_element()
                };
                tasks_section = tasks_section.child(
                    Tactile::ghost(("details-task-row", idx), s)
                        .w_full()
                        .min_w_0()
                        .h(px(27.))
                        .px(px(6.))
                        .gap(px(7.))
                        .radius(5.)
                        .tip(task.detail.clone())
                        .child(lead)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_UI))
                                .text_color(if idx == 0 || task.status == OverviewStatus::Running {
                                    s.ink
                                } else {
                                    s.text
                                })
                                .child(task.label.clone()),
                        )
                        .on_press(cx, move |this, _, cx| {
                            if local_terminal {
                                this.set_bottom_terminal_open(true, cx);
                            } else if let Some(ix) = turn_idx {
                                this.chat_scroll.scroll_to_item(ix);
                                cx.notify();
                            }
                        }),
                );
            }
            if tasks_count > COLLAPSED_TASKS_LIMIT {
                let toggle_label = if self.details_tasks_expanded {
                    loc.pick("收起", "See less")
                } else {
                    loc.pick("查看全部", "See all")
                };
                tasks_section = tasks_section.child(
                    Tactile::ghost("details-tasks-toggle", s)
                        .h(px(22.))
                        .px(px(6.))
                        .radius(5.)
                        .text_size(s.font_size(FS_META))
                        .ink(s.muted, s.ink)
                        .child(toggle_label)
                        .on_press(cx, |this, _, cx| {
                            this.details_tasks_expanded = !this.details_tasks_expanded;
                            cx.notify();
                        }),
                );
            }
        }

        // 4. Goals Section
        let goals_count = goals.len();
        let visible_goals = if self.details_goals_expanded {
            EXPANDED_GOALS_LIMIT
        } else {
            COLLAPSED_GOALS_LIMIT
        };
        let mut goals_section = div()
            .w_full()
            .px(px(6.))
            .py(px(8.))
            .border_t_1()
            .border_color(s.line_soft)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .w_full()
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.muted)
                            .child(loc.pick("目标", "Goals")),
                    )
                    .child(render_count_badge(goals_count, s)),
            );
        if goals.is_empty() {
            goals_section = goals_section.child(
                Tactile::ghost("details-goals-empty", s)
                    .w_full()
                    .h(px(24.))
                    .px(px(6.))
                    .radius(5.)
                    .text_size(s.font_size(FS_TAG))
                    .ink(s.faint, s.muted)
                    .child(loc.pick("暂无目标 · 点击设定 /goal", "No goals · set /goal"))
                    .on_press(cx, |this, win, cx| {
                        if this.projected.can_goals {
                            this.open_goal_dialog(win, cx);
                        } else {
                            this.inject_token_into_composer("/goal ", win, cx);
                        }
                    }),
            );
        } else {
            for (idx, goal) in goals.iter().take(visible_goals).enumerate() {
                let turn_idx = goal.turn_idx;
                let is_native = goal.is_native;
                let icon = render_status_circle(
                    format!("ov-goal-{idx}"),
                    goal.status,
                    s,
                    window.as_deref_mut(),
                    cx,
                );
                goals_section = goals_section.child(
                    Tactile::ghost(("details-goal-row", idx), s)
                        .w_full()
                        .min_w_0()
                        .h(px(27.))
                        .px(px(6.))
                        .gap(px(8.))
                        .radius(5.)
                        .tip(goal.title.clone())
                        .child(icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_UI))
                                .text_color(if goal.status == OverviewStatus::Running {
                                    s.ink
                                } else {
                                    s.text
                                })
                                .child(goal.title.clone()),
                        )
                        .on_press(cx, move |this, win, cx| {
                            if is_native && this.projected.can_goals {
                                this.open_goal_dialog(win, cx);
                            } else if let Some(ix) = turn_idx {
                                this.chat_scroll.scroll_to_item(ix);
                                cx.notify();
                            }
                        }),
                );
            }
            if goals_count > COLLAPSED_GOALS_LIMIT {
                let toggle_label = if self.details_goals_expanded {
                    loc.pick("收起", "See less")
                } else {
                    loc.pick("查看全部", "See all")
                };
                goals_section = goals_section.child(
                    Tactile::ghost("details-goals-toggle", s)
                        .h(px(22.))
                        .px(px(6.))
                        .radius(5.)
                        .text_size(s.font_size(FS_META))
                        .ink(s.muted, s.ink)
                        .child(toggle_label)
                        .on_press(cx, |this, _, cx| {
                            this.details_goals_expanded = !this.details_goals_expanded;
                            cx.notify();
                        }),
                );
            }
        }

        let scroll_max_h = (max_h - 168.).max(120.);
        let lower_scroll = div()
            .id("thread-details-sections-scroll")
            .w_full()
            .min_w_0()
            .max_h(px(scroll_max_h))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(subagents_section)
            .child(tasks_section)
            .child(goals_section);

        frosted_card(s)
            .id("thread-details-card")
            .role(Role::Region)
            .aria_label(loc.pick("会话环境概览", "Session Overview"))
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .occlude()
            .flex()
            .flex_col()
            .text_size(s.font_size(FS_UI))
            .text_color(s.text)
            .child(top_section)
            .child(lower_scroll)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EDGE, OverviewStatus, REOPEN_CLEARANCE, collect_overview_goals,
        collect_overview_subagents, collect_overview_tasks, margin_width,
    };
    use kar::chat::{ChatTurn, Item};
    use serde_json::json;
    use std::{collections::BTreeMap, path::Path};
    use uuid::Uuid;

    #[test]
    fn side_card_fits_entirely_outside_text_at_every_reading_width() {
        use crate::prefs::ChatWidthMode;
        for pane in [340., 480., 723., 900., 1183., 1200., 1503., 2200.] {
            for mode in ChatWidthMode::ALL {
                let reading = mode.width_for_pane(pane);
                for scale in [0.9, 1., 1.25] {
                    if let Some(width) = margin_width(pane, reading, scale, false) {
                        let text_end = (pane + reading) / 2.;
                        assert!(pane - EDGE - width >= text_end + EDGE);
                        assert!(width >= 208. * scale);
                    } else {
                        assert!(
                            (pane - reading) / 2. < 208. * scale + 2. * EDGE + REOPEN_CLEARANCE
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn resizing_one_point_back_does_not_reopen_a_retracted_card() {
        let reading = 720.;
        let minimum = reading + 2. * (208. + 2. * EDGE);
        assert!(margin_width(minimum, reading, 1., true).is_some());
        assert!(margin_width(minimum - 1., reading, 1., true).is_none());
        assert!(margin_width(minimum + 1., reading, 1., false).is_none());
        assert!(margin_width(minimum + 2. * REOPEN_CLEARANCE, reading, 1., false).is_some());
    }

    #[test]
    fn overview_collects_subagents_background_tasks_and_goals_in_reverse_chronological_order() {
        use kar::{
            chat::{Role, TimelineItem},
            observe::{Agent, Tool},
        };

        let root_src = || Agent {
            session_id: Some("root".into()),
            path: vec![],
        };
        let mut sub_tool = Tool::default();
        sub_tool.tool_name = Some("invoke_subagent".into());
        sub_tool.input = Some(json!({ "Role": "Grok Download Page Inspector" }));
        sub_tool.finished = true;

        let mut cmd1 = Tool::default();
        cmd1.tool_name = Some("run_command".into());
        cmd1.input = Some(json!({ "toolSummary": "Build kar_desktop", "CommandLine": "cargo build" }));
        cmd1.finished = true;

        let mut cmd2 = Tool::default();
        cmd2.tool_name = Some("run_command".into());
        cmd2.input = Some(json!({ "toolSummary": "Run new KDE smoke tests", "CommandLine": "cargo test" }));
        cmd2.finished = false;

        let make_turn = |status: &str, items: Vec<TimelineItem>| -> ChatTurn {
            serde_json::from_value(json!({
                "id": Uuid::new_v4(),
                "started_ms": 100,
                "status": status,
                "items": items
            }))
            .unwrap()
        };

        let turn1 = make_turn(
            "completed",
            vec![
                TimelineItem {
                    source: root_src(),
                    item: Item::Message {
                        role: Role::User,
                        text: "/goal 修复图标和布局".into(),
                        provider_id: None,
                        complete: true,
                    },
                },
                TimelineItem {
                    source: root_src(),
                    item: Item::Tool {
                        id: "sub-1".into(),
                        activity: sub_tool,
                    },
                },
                TimelineItem {
                    source: root_src(),
                    item: Item::Tool {
                        id: "cmd-1".into(),
                        activity: cmd1,
                    },
                },
            ],
        );

        let turn2 = make_turn(
            "running",
            vec![
                TimelineItem {
                    source: root_src(),
                    item: Item::Message {
                        role: Role::User,
                        text: "/goal 做一下KDE的冒烟测试，优化和修复所有问题".into(),
                        provider_id: None,
                        complete: true,
                    },
                },
                TimelineItem {
                    source: root_src(),
                    item: Item::Tool {
                        id: "cmd-2".into(),
                        activity: cmd2,
                    },
                },
            ],
        );

        let turns = vec![turn1, turn2];
        let subagents = collect_overview_subagents(&turns, "claude", &[]);
        assert_eq!(subagents.len(), 1);
        assert_eq!(subagents[0].label, "Grok Download Page Inspector");
        assert_eq!(subagents[0].status, OverviewStatus::Completed);

        let tasks = collect_overview_tasks(
            &turns,
            "claude",
            &BTreeMap::new(),
            &[],
            &[],
            Path::new("/tmp"),
        );
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].label, "Run new KDE smoke tests");
        assert_eq!(tasks[0].status, OverviewStatus::Running);
        assert_eq!(tasks[1].label, "Build kar_desktop");
        assert_eq!(tasks[1].status, OverviewStatus::Completed);

        let goals = collect_overview_goals(&turns, None);
        assert_eq!(goals.len(), 2);
        assert_eq!(goals[0].title, "做一下KDE的冒烟测试，优化和修复所有问题");
        assert_eq!(goals[0].status, OverviewStatus::Running);
        assert_eq!(goals[1].title, "修复图标和布局");
        assert_eq!(goals[1].status, OverviewStatus::Completed);
    }
}
