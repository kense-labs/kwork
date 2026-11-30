//! Pure-GPUI + KUI Agent Space Control Plane:
//! - Unified Solo Studio & Multi-User Shared Space (`SpaceMode::Solo` <-> `SpaceMode::SharedTeam`)
//! - KUI Kanban Board & List View with Priority Signal Bars, Review Gates, Dependencies & Inspector
//! - Multi-Stage Agent Squads Pipeline & Automatic Handoffs
//! - Shared Agent Office (Concurrency Pool, Success Rate Rings, RBAC Access Scopes, Bound Skills)
//! - Team RBAC Members Roster & Pure-Rust IM/Webhook Channels (Feishu/DingTalk/WeCom/Slack/Telegram)

use gpui::{prelude::*, *};
use kui::{
    components::{
        input::Input,
        pro_chrome::{
            ProPresence, ProTone, pro_agent_avatar, pro_badge, pro_person_avatar,
            pro_progress_ring, pro_spring_bar, pro_view_transition_fill,
        },
    },
    primitives::{
        editor::{Editor, InputMode},
        pro_icons::{ProIcon, pro_icon},
    },
};
use uuid::Uuid;

use crate::{
    agent_space::{
        AgentSquad, ChannelConnector, ChannelKind, IssueAssignee, IssueColumn, IssuePriority,
        MachineTarget, ReviewGateState, SpaceIssue, SpaceMember, SpaceMode, SpaceRole, SquadStage,
        draft_skill_from_issue, truncate_chars,
    },
    kar_bridge::{KarCommand, RemoteInfraAction},
    remote_link::now_epoch_ms,
    types::{localized_relative_age, runtime_display_name},
    ui_motion::{
        Tactile, danger_button_sm, icon_button_sm, outline_button, primary_button,
        primary_button_sm, pulse_beacon,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        FS_CONTROL, FS_META, FS_METRIC, FS_SECTION, FS_TAG, FS_TITLE, FS_UI, ICON_SM, ICON_XS,
        R_CARD, R_CTRL, R_PILL, R_SM, StudioPalette, UiLocale, card_box, mono_font,
        settings_divider, settings_section_title, sub_card_box, tnum_features,
    },
    ui_settings::SettingsTab,
    workbench::KarWorkbench,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentSpaceSubView {
    #[default]
    Board,
    Squads,
    Office,
    TeamChannels,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardPresentation {
    #[default]
    Kanban,
    List,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardScopeFilter {
    #[default]
    All,
    Review,
    Active,
    Done,
}

pub struct AgentSpaceUiState {
    pub sub_view: AgentSpaceSubView,
    pub board_mode: BoardPresentation,
    pub scope: BoardScopeFilter,
    pub search_editor: Entity<Editor>,
    pub selected_issue_id: Option<Uuid>,
    pub new_issue_open: bool,
    pub new_issue_title: Entity<Input>,
    pub new_issue_desc: Entity<Input>,
    pub new_issue_priority: IssuePriority,
    pub new_issue_assignee: IssueAssignee,
    pub new_issue_machine: MachineTarget,
    pub new_issue_worktree: bool,
    pub new_issue_blocker: Option<Uuid>,
    pub comment_input: Entity<Input>,
    pub sub_issue_input: Entity<Input>,
    pub review_feedback_input: Entity<Input>,
    pub skill_drawer_open: bool,
    pub skill_name_input: Entity<Input>,
    pub skill_desc_input: Entity<Input>,
    pub skill_body_input: Entity<Input>,
    // Squad creator
    pub squad_creator_open: bool,
    pub squad_name_input: Entity<Input>,
    pub squad_desc_input: Entity<Input>,
    pub squad_stage1_agent: String,
    pub squad_stage2_agent: String,
    // Team member invite
    pub member_name_input: Entity<Input>,
    pub member_handle_input: Entity<Input>,
    pub member_invite_role: SpaceRole,
    // Channel connector creator
    pub channel_creator_open: bool,
    pub channel_kind: ChannelKind,
    pub channel_name_input: Entity<Input>,
    pub channel_outbound_input: Entity<Input>,
    pub channel_secret_input: Entity<Input>,
    pub channel_default_assignee: IssueAssignee,
    pub channel_auto_dispatch: bool,
}

impl AgentSpaceUiState {
    pub fn new(window: &mut Window, cx: &mut Context<KarWorkbench>) -> Self {
        let search_editor = cx.new(|cx| {
            let mut ed = Editor::new("搜索智能体空间", InputMode::Search, window, cx);
            ed.set_placeholder("搜索任务、编号、标签…");
            ed
        });
        cx.subscribe(&search_editor, |_, _, _: &kui::primitives::editor::EditEvent, cx| {
            cx.notify();
        })
        .detach();
        let mk = |id: &'static str, label: &'static str, ph: &'static str, window: &mut Window, cx: &mut Context<KarWorkbench>| {
            cx.new(|cx| Input::new(id, label, window, cx).with_placeholder(ph, cx))
        };
        Self {
            sub_view: AgentSpaceSubView::Board,
            board_mode: BoardPresentation::Kanban,
            scope: BoardScopeFilter::All,
            search_editor,
            selected_issue_id: None,
            new_issue_open: false,
            new_issue_title: mk(
                "space-new-title",
                "任务标题",
                "例如：实现 OAuth 刷新并补齐集成测试",
                window,
                cx,
            ),
            new_issue_desc: mk(
                "space-new-desc",
                "详细说明",
                "补充上下文、验收条件、涉及文件或注意事项（可选）",
                window,
                cx,
            ),
            new_issue_priority: IssuePriority::Medium,
            new_issue_assignee: IssueAssignee::Unassigned,
            new_issue_machine: MachineTarget::Local,
            new_issue_worktree: false,
            new_issue_blocker: None,
            comment_input: mk(
                "space-comment",
                "评论 / 实时插话",
                "输入讨论评论或给执行中 Agent 的补充指引…",
                window,
                cx,
            ),
            sub_issue_input: mk(
                "space-sub-issue",
                "新增子任务",
                "添加可勾选子步骤…",
                window,
                cx,
            ),
            review_feedback_input: mk(
                "space-review-note",
                "评审修改意见",
                "若需退回修改，输入具体要求…",
                window,
                cx,
            ),
            skill_drawer_open: false,
            skill_name_input: mk(
                "space-skill-name",
                "技能名称",
                "例如：zero-downtime-migration",
                window,
                cx,
            ),
            skill_desc_input: mk(
                "space-skill-desc",
                "触发说明",
                "何时应该复用此技能…",
                window,
                cx,
            ),
            skill_body_input: mk(
                "space-skill-body",
                "Playbook 步骤",
                "总结标准步骤、检查清单与验证命令…",
                window,
                cx,
            ),
            squad_creator_open: false,
            squad_name_input: mk(
                "space-squad-name",
                "小队名称",
                "例如：前后端联调小队",
                window,
                cx,
            ),
            squad_desc_input: mk(
                "space-squad-desc",
                "分工说明",
                "描述该小队的接力目标与交付标准…",
                window,
                cx,
            ),
            squad_stage1_agent: "aster".into(),
            squad_stage2_agent: "claude".into(),
            member_name_input: mk("space-member-name", "成员姓名", "例如：林知行", window, cx),
            member_handle_input: mk("space-member-handle", "标识 / 邮箱", "@lin", window, cx),
            member_invite_role: SpaceRole::Member,
            channel_creator_open: false,
            channel_kind: ChannelKind::Feishu,
            channel_name_input: mk(
                "space-ch-name",
                "渠道名称",
                "例如：研发值班群 / Slack #eng",
                window,
                cx,
            ),
            channel_outbound_input: mk(
                "space-ch-out",
                "出站 Webhook URL（可选）",
                "https://open.feishu.cn/open-apis/bot/v2/hook/...",
                window,
                cx,
            ),
            channel_secret_input: mk(
                "space-ch-sec",
                "入站校验密钥（可选）",
                "用于验证入站 Webhook 请求头 x-kwork-secret",
                window,
                cx,
            ),
            channel_default_assignee: IssueAssignee::Unassigned,
            channel_auto_dispatch: true,
        }
    }
}

// ── Shared Helper Primitives (KUI Kanban Priority Bars & Status Badges) ──────

fn render_priority_bars(priority: IssuePriority, s: &StudioPalette) -> Div {
    let active = priority.active_bars();
    let color = match priority {
        IssuePriority::Low => s.pro.blue,
        IssuePriority::Medium => s.pro.amber,
        IssuePriority::High => s.pro.red,
        IssuePriority::Urgent => s.pro.red,
    };
    let mut row = div().flex().items_end().gap(px(2.)).h(px(12.)).flex_none();
    for bar in 1..=3u8 {
        let h = match bar {
            1 => 5.,
            2 => 8.,
            _ => 11.,
        };
        row = row.child(
            div()
                .w(px(2.5))
                .h(px(h))
                .rounded(px(1.))
                .bg(if bar <= active { color } else { s.line_strong }),
        );
    }
    row
}

fn column_tone(col: IssueColumn) -> ProTone {
    match col {
        IssueColumn::Backlog => ProTone::Neutral,
        IssueColumn::Queued => ProTone::Purple,
        IssueColumn::InProgress => ProTone::Blue,
        IssueColumn::InReview => ProTone::Amber,
        IssueColumn::Blocked => ProTone::Red,
        IssueColumn::Done => ProTone::Green,
    }
}

fn column_dot_color(col: IssueColumn, s: &StudioPalette) -> Hsla {
    match col {
        IssueColumn::Backlog => s.muted,
        IssueColumn::Queued => s.pro.purple,
        IssueColumn::InProgress => s.primary,
        IssueColumn::InReview => s.pro.amber,
        IssueColumn::Blocked => s.pro.red,
        IssueColumn::Done => s.pro.green,
    }
}

fn format_compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M tok", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k tok", tokens as f64 / 1_000.0)
    } else {
        format!("{tokens} tok")
    }
}

// ── State Sync, Dispatch & Channel Notifications on KarWorkbench ─────────────

impl KarWorkbench {
    pub(crate) fn persist_and_sync_agent_space(&mut self) {
        let _ = self.agent_space.save(&self.config.chat_dir);
        self.bridge
            .send(KarCommand::SyncAgentSpaceSnapshot(Box::new(
                self.agent_space.clone(),
            )));
    }

    pub(crate) fn dispatch_agent_space_issue(&mut self, issue_id: Uuid, cx: &mut Context<Self>) {
        let ws = self.effective_workspace_dir();
        let actor = self.agent_space.owner_name();
        match self
            .agent_space
            .prepare_dispatch(issue_id, &ws, &actor, SpaceRole::Owner)
        {
            Ok(plan) => {
                let key = plan.issue_key.clone();
                let agent = runtime_display_name(&plan.runtime_id);
                let target = plan.machine.badge(self.ui_locale == UiLocale::Zh);
                self.persist_and_sync_agent_space();
                self.bridge.send(KarCommand::DispatchSpaceIssue(Box::new(plan)));
                self.notify_toast(
                    format!(
                        "{} · {} → {} ({})",
                        self.ui_locale.pick("已派发任务", "Dispatched"),
                        key,
                        agent,
                        target
                    ),
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                self.persist_and_sync_agent_space();
                self.notify_warning(err.to_string(), cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn claim_next_agent_space_queued(&mut self, cx: &mut Context<Self>) {
        let ws = self.effective_workspace_dir();
        while let Some(plan) = self.agent_space.claim_next_queued(&ws) {
            self.bridge.send(KarCommand::DispatchSpaceIssue(Box::new(plan)));
        }
        self.persist_and_sync_agent_space();
        cx.notify();
    }

    pub(crate) fn merged_space_skills(&self) -> Vec<String> {
        let mut out = Vec::new();
        for sk in &self.agent_space.compounded_skills {
            if !out.contains(sk) {
                out.push(sk.clone());
            }
        }
        for sk in &self.workspace_inventory.skills {
            if !out.contains(&sk.name) {
                out.push(sk.name.clone());
            }
        }
        out
    }

    pub(crate) fn notify_enabled_channels(
        &self,
        message: String,
        is_review: bool,
        is_blocked: bool,
        is_done: bool,
    ) {
        for ch in &self.agent_space.channels {
            if !ch.enabled || ch.outbound_webhook_url.trim().is_empty() {
                continue;
            }
            let should_send = (is_review && ch.notify_on_review)
                || (is_blocked && ch.notify_on_blocked)
                || (is_done && ch.notify_on_done);
            if should_send {
                self.bridge.send(KarCommand::SendChannelNotification {
                    connector: ch.clone(),
                    message: message.clone(),
                    is_test_ping: false,
                });
            }
        }
    }

    // ── Top-Level Screen Renderer ────────────────────────────────────────────

    pub(crate) fn render_agent_space_screen(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let s = StudioPalette::get(cx);
        let compact = avail_w < 860.;
        let review_count = self
            .agent_space
            .issues
            .iter()
            .filter(|i| i.column == IssueColumn::InReview)
            .count();
        let running_count = self.agent_space.running_count();
        let online_members: Vec<&SpaceMember> = self
            .agent_space
            .members
            .iter()
            .filter(|m| m.online || m.role == SpaceRole::Owner)
            .take(4)
            .collect();

        // Top toolbar matching Kwork workspace_toolbar height & tactile aesthetic
        let mode_pill = Tactile::soft("space-mode-toggle", &s)
            .h(px(28.))
            .px(px(10.))
            .rounded(px(R_PILL))
            .gap(px(6.))
            .child(pro_icon(
                if self.agent_space.mode == SpaceMode::SharedTeam {
                    ProIcon::Users
                } else {
                    ProIcon::User
                },
                ICON_XS,
                if self.agent_space.mode == SpaceMode::SharedTeam {
                    s.primary
                } else {
                    s.muted
                },
            ))
            .child(
                div()
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(self.agent_space.mode.label(zh)),
            )
            .on_press(cx, |wb, _, cx| {
                wb.agent_space.mode = match wb.agent_space.mode {
                    SpaceMode::Solo => SpaceMode::SharedTeam,
                    SpaceMode::SharedTeam => SpaceMode::Solo,
                };
                wb.persist_and_sync_agent_space();
                let msg = match wb.agent_space.mode {
                    SpaceMode::Solo => wb.ui_locale.pick("已切换为个人极速空间", "Switched to Solo Studio"),
                    SpaceMode::SharedTeam => {
                        wb.ui_locale
                            .pick("已切换为多人共享 Agent Space（启用 RBAC 权限控制）", "Switched to Shared Team Space (RBAC active)")
                    }
                };
                wb.notify_toast(msg, cx);
                cx.notify();
            });

        let sub_tabs = SelectionStrip::options(
            "agent-space-subtabs",
            loc.pick("智能体空间视图", "Agent Space views"),
            Group::Tabs,
            [
                (AgentSpaceSubView::Board, loc.pick("看板", "Board")),
                (AgentSpaceSubView::Squads, loc.pick("编排小队", "Squads")),
                (AgentSpaceSubView::Office, loc.pick("智能体池", "Agent Office")),
                (AgentSpaceSubView::TeamChannels, loc.pick("成员与渠道", "Team & Channels")),
            ],
            self.agent_space_ui.sub_view,
            &s,
            cx,
            |wb, view, _, cx| {
                wb.agent_space_ui.sub_view = view;
                if matches!(view, AgentSpaceSubView::Office | AgentSpaceSubView::TeamChannels) {
                    wb.bridge.send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
                }
                cx.notify();
            },
        );

        let sharing_online = self.remote_telemetry.listen_url.is_some();
        let mobile_btn = soft_button_sm(
            "space-remote-shortcut",
            if sharing_online {
                loc.pick("手机协同在线", "Remote Online")
            } else {
                loc.pick("手机 / 远程派活", "Remote & Mobile")
            },
            &s,
        )
        .child(
            div()
                .size(px(7.))
                .rounded_full()
                .bg(if sharing_online { s.pro.green } else { s.muted }),
        )
        .on_press(cx, |wb, _, cx| {
            wb.toggle_settings(SettingsTab::Remote, cx);
            wb.bridge
                .send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
        });

        let new_btn = primary_button_sm("space-new-issue-cta", loc.pick("新建任务", "New issue"), &s)
            .child(pro_icon(ProIcon::Plus, ICON_XS, s.on_primary))
            .on_press(cx, |wb, _, cx| {
                wb.agent_space_ui.sub_view = AgentSpaceSubView::Board;
                wb.agent_space_ui.new_issue_open = !wb.agent_space_ui.new_issue_open;
                if wb.agent_space_ui.new_issue_assignee == IssueAssignee::Unassigned
                    && let Some(first_agent) = wb.agent_space.agents.first()
                {
                    wb.agent_space_ui.new_issue_assignee = IssueAssignee::Agent {
                        agent_id: first_agent.id.clone(),
                    };
                }
                cx.notify();
            });

        let mut header_left = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(s.font_size(FS_SECTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink)
                    .child(loc.pick("智能体空间", "Agent Space")),
            )
            .child(mode_pill);

        if self.agent_space.mode == SpaceMode::SharedTeam && !online_members.is_empty() && !compact
        {
            let mut avatars = div().flex().items_center().gap(px(3.));
            for m in online_members {
                avatars = avatars.child(pro_person_avatar(
                    &m.name,
                    22.,
                    false,
                    m.online.then_some(ProPresence::Online),
                    cx,
                ));
            }
            header_left = header_left.child(avatars);
        }

        if review_count > 0 && !compact {
            header_left = header_left.child(pro_badge(
                format!("{review_count} {}", loc.pick("待评审", "in review")),
                ProTone::Amber,
                true,
                cx,
            ));
        }
        if running_count > 0 && !compact {
            header_left = header_left.child(pro_badge(
                format!("{running_count} {}", loc.pick("执行中", "running")),
                ProTone::Blue,
                true,
                cx,
            ));
        }

        let topbar = self
            .workspace_toolbar(loc.pick("智能体空间", "Agent Space"), None, &s, window);

        let active_schedules = self
            .schedule_registry
            .tasks
            .iter()
            .filter(|t| t.enabled)
            .count();
        let autopilot_btn = soft_button_sm(
            "space-autopilot-shortcut",
            if active_schedules > 0 {
                format!("{} {active_schedules}", loc.pick("自动巡检", "Autopilots"))
            } else {
                loc.pick("定时巡检", "Autopilots").into()
            },
            &s,
        )
        .child(pro_icon(ProIcon::Clock, ICON_XS, s.muted))
        .on_press(cx, |wb, _, cx| {
            wb.toggle_settings(SettingsTab::Schedules, cx);
        });

        let sub_header = div()
            .w_full()
            .px(px(if compact { 14. } else { 22. }))
            .py(px(10.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.))
            .child(header_left)
            .child(sub_tabs)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(autopilot_btn)
                    .child(mobile_btn)
                    .child(new_btn),
            );

        let (sub_key, body) = match self.agent_space_ui.sub_view {
            AgentSpaceSubView::Board => (
                "space-sub-board",
                self.render_space_board_view(avail_w, &s, window, cx),
            ),
            AgentSpaceSubView::Squads => (
                "space-sub-squads",
                self.render_space_squads_view(&s, window, cx),
            ),
            AgentSpaceSubView::Office => (
                "space-sub-office",
                self.render_space_office_view(&s, window, cx),
            ),
            AgentSpaceSubView::TeamChannels => (
                "space-sub-team",
                self.render_space_team_channels_view(&s, window, cx),
            ),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(s.surface)
            .child(topbar)
            .child(sub_header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(pro_view_transition_fill("agent-space-vtx", sub_key, body)),
            )
            .into_any_element()
    }

    // ── Sub-View 1: KUI Kanban Control Plane & Issue Inspector ───────────────

    fn render_space_board_view(
        &mut self,
        avail_w: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let compact = avail_w < 860.;
        let query = self
            .agent_space_ui
            .search_editor
            .read(cx)
            .value()
            .trim()
            .to_lowercase();

        let scope_strip = SelectionStrip::options(
            "space-board-scope",
            loc.pick("筛选状态", "Scope"),
            Group::Choices,
            [
                (BoardScopeFilter::All, loc.pick("全部", "All")),
                (BoardScopeFilter::Review, loc.pick("待评审", "In Review")),
                (BoardScopeFilter::Active, loc.pick("执行/排队", "Active")),
                (BoardScopeFilter::Done, loc.pick("已完成", "Done")),
            ],
            self.agent_space_ui.scope,
            s,
            cx,
            |wb, scope, _, cx| {
                wb.agent_space_ui.scope = scope;
                cx.notify();
            },
        );

        let presentation_strip = SelectionStrip::options(
            "space-board-presentation",
            loc.pick("布局", "Layout"),
            Group::Choices,
            [
                (BoardPresentation::Kanban, loc.pick("看板", "Board")),
                (BoardPresentation::List, loc.pick("列表", "List")),
            ],
            self.agent_space_ui.board_mode,
            s,
            cx,
            |wb, mode, _, cx| {
                wb.agent_space_ui.board_mode = mode;
                cx.notify();
            },
        );

        let claim_btn = soft_button_sm(
            "space-claim-queue",
            loc.pick("调度排队任务", "Claim Queue"),
            s,
        )
        .child(pro_icon(ProIcon::Bolt, ICON_XS, s.primary))
        .on_press(cx, |wb, _, cx| wb.claim_next_agent_space_queued(cx));

        let filter_bar = div()
            .w_full()
            .px(px(if compact { 14. } else { 22. }))
            .py(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(self.collection_search_field(
                        self.agent_space_ui.search_editor.clone(),
                        s,
                        cx,
                    ))
                    .child(scope_strip),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(claim_btn)
                    .child(presentation_strip),
            );

        let new_issue_composer = self
            .agent_space_ui
            .new_issue_open
            .then(|| self.render_new_issue_composer(s, window, cx));

        let matching_issues: Vec<SpaceIssue> = self
            .agent_space
            .issues
            .iter()
            .filter(|issue| {
                let scope_ok = match self.agent_space_ui.scope {
                    BoardScopeFilter::All => true,
                    BoardScopeFilter::Review => issue.column == IssueColumn::InReview,
                    BoardScopeFilter::Active => matches!(
                        issue.column,
                        IssueColumn::Queued | IssueColumn::InProgress | IssueColumn::Blocked
                    ),
                    BoardScopeFilter::Done => issue.column == IssueColumn::Done,
                };
                let query_ok = query.is_empty()
                    || issue.key.to_lowercase().contains(&query)
                    || issue.title.to_lowercase().contains(&query)
                    || issue.description.to_lowercase().contains(&query)
                    || issue
                        .labels
                        .iter()
                        .any(|l| l.to_lowercase().contains(&query));
                scope_ok && query_ok
            })
            .cloned()
            .collect();

        let board_surface = match self.agent_space_ui.board_mode {
            BoardPresentation::Kanban => {
                self.render_kanban_columns(&matching_issues, zh, s, window, cx)
            }
            BoardPresentation::List => self.render_issue_list_rows(&matching_issues, zh, s, cx),
        };

        let inspector = self
            .agent_space_ui
            .selected_issue_id
            .and_then(|id| self.agent_space.issues.iter().find(|i| i.id == id).cloned())
            .map(|issue| self.render_issue_inspector(issue, s, window, cx));

        let onboarding_strip = (self.agent_space.issues.is_empty()
            && !self.agent_space_ui.new_issue_open)
            .then(|| {
                card_box(s)
                    .w_full()
                    .p(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick(
                                        "欢迎来到 Kwork Agent Space — 单人极速调度 & 多人共享编排",
                                        "Welcome to Kwork Agent Space — Solo Studio & Shared Team Orchestration",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(loc.pick(
                                        "把任务指派给本地/SSH/Peer 智能体或小队，支持 Worktree 隔离、依赖自动唤醒、Review Gate 评审与 SKILL.md 复利沉淀。",
                                        "Assign issues to local, SSH, or Peer agents and Squads with Worktree isolation, dependency wakeups, Review Gates, and SKILL.md compounding.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                primary_button_sm(
                                    "space-quickstart-squad",
                                    loc.pick("生成小队依赖流示例", "Seed Squad Workflow"),
                                    s,
                                )
                                .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.on_primary))
                                .on_press(cx, |wb, _, cx| {
                                    let actor = wb.agent_space.owner_name();
                                    let ws = wb.effective_workspace_dir();
                                    let squad_asg = wb
                                        .agent_space
                                        .squads
                                        .first()
                                        .map(|sq| IssueAssignee::Squad { squad_id: sq.id })
                                        .unwrap_or(IssueAssignee::Unassigned);
                                    let agent_asg = wb
                                        .agent_space
                                        .agents
                                        .first()
                                        .map(|a| IssueAssignee::Agent { agent_id: a.id.clone() })
                                        .unwrap_or(IssueAssignee::Unassigned);
                                    let first = wb.agent_space.create_issue(
                                        wb.ui_locale
                                            .pick("梳理核心模块并补充回归单测", "Audit core module & add regression tests")
                                            .into(),
                                        wb.ui_locale
                                            .pick("由小队阶段 1 实现并测试，阶段 2 交叉评审后进入 Review Gate。", "Stage 1 implements & tests, Stage 2 reviews before Human Review Gate.")
                                            .into(),
                                        IssuePriority::High,
                                        squad_asg,
                                        MachineTarget::Local,
                                        true,
                                        Vec::new(),
                                        vec!["Squad".into()],
                                        &actor,
                                        None,
                                        Some(ws.clone()),
                                        false,
                                    );
                                    wb.agent_space.create_issue(
                                        wb.ui_locale
                                            .pick("基于评审结果生成发布说明与 SKILL.md", "Draft release notes & compound SKILL.md")
                                            .into(),
                                        wb.ui_locale
                                            .pick("依赖前置任务通过 Review Gate 后自动解除阻塞并唤醒执行。", "Automatically wakes once prerequisite clears Review Gate.")
                                            .into(),
                                        IssuePriority::Medium,
                                        agent_asg,
                                        MachineTarget::Local,
                                        false,
                                        vec![first.id],
                                        vec!["Docs".into()],
                                        &actor,
                                        None,
                                        Some(ws),
                                        true,
                                    );
                                    wb.agent_space_ui.selected_issue_id = Some(first.id);
                                    wb.persist_and_sync_agent_space();
                                    cx.notify();
                                }),
                            )
                            .child(
                                outline_button(
                                    "space-quickstart-remote",
                                    loc.pick("开启手机扫码 / SSH / Peer", "Setup Mobile / SSH / Peer"),
                                    s,
                                )
                                .on_press(cx, |wb, _, cx| {
                                    wb.toggle_settings(SettingsTab::Remote, cx);
                                }),
                            ),
                    )
            });

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(filter_bar)
            .when_some(onboarding_strip, |d, strip| {
                d.child(div().px(px(if compact { 14. } else { 22. })).pb(px(10.)).child(strip))
            })
            .when_some(new_issue_composer, |d, c| {
                d.child(div().px(px(if compact { 14. } else { 22. })).pb(px(10.)).child(c))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(board_surface))
                    .when_some(inspector, |row, drawer| row.child(drawer)),
            )
            .into_any_element()
    }

    fn render_new_issue_composer(
        &mut self,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let machines = self.agent_space.available_machines(&self.remote_infra);

        let mut assignee_chips = div().flex().items_center().flex_wrap().gap(px(6.));
        for agent in self.agent_space.agents.clone() {
            let aid = agent.id.clone();
            let active = matches!(
                &self.agent_space_ui.new_issue_assignee,
                IssueAssignee::Agent { agent_id } if agent_id == &aid
            );
            assignee_chips = assignee_chips.child(
                Tactile::soft(SharedString::from(format!("new-asg-agent-{aid}")), s)
                    .lit(active)
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(R_PILL))
                    .gap(px(5.))
                    .child(pro_agent_avatar(
                        &aid,
                        Hsla::from(rgb(agent.color_rgb)),
                        14.,
                        false,
                        0.,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(if active { s.ink } else { s.muted })
                            .child(agent.display_name),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.agent_space_ui.new_issue_assignee = IssueAssignee::Agent {
                            agent_id: aid.clone(),
                        };
                        cx.notify();
                    }),
            );
        }
        for squad in self.agent_space.squads.clone() {
            let sq_id = squad.id;
            let active = matches!(
                self.agent_space_ui.new_issue_assignee,
                IssueAssignee::Squad { squad_id } if squad_id == sq_id
            );
            assignee_chips = assignee_chips.child(
                Tactile::soft(SharedString::from(format!("new-asg-squad-{sq_id}")), s)
                    .lit(active)
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(R_PILL))
                    .gap(px(5.))
                    .child(pro_icon(ProIcon::Users, ICON_XS, s.primary))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(if active { s.ink } else { s.muted })
                            .child(squad.name),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.agent_space_ui.new_issue_assignee =
                            IssueAssignee::Squad { squad_id: sq_id };
                        cx.notify();
                    }),
            );
        }
        for member in self.agent_space.members.clone() {
            let mid = member.id;
            let active = matches!(
                self.agent_space_ui.new_issue_assignee,
                IssueAssignee::Human { member_id } if member_id == mid
            );
            assignee_chips = assignee_chips.child(
                Tactile::soft(SharedString::from(format!("new-asg-human-{mid}")), s)
                    .lit(active)
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(R_PILL))
                    .gap(px(5.))
                    .child(pro_person_avatar(&member.name, 14., false, None, cx))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(if active { s.ink } else { s.muted })
                            .child(member.name),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.agent_space_ui.new_issue_assignee =
                            IssueAssignee::Human { member_id: mid };
                        cx.notify();
                    }),
            );
        }

        let mut machine_chips = div().flex().items_center().flex_wrap().gap(px(6.));
        for (idx, mach) in machines.into_iter().enumerate() {
            let active = self.agent_space_ui.new_issue_machine == mach;
            let badge = mach.badge(zh);
            machine_chips = machine_chips.child(
                Tactile::soft(SharedString::from(format!("new-mach-{idx}")), s)
                    .lit(active)
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(R_PILL))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(if active { s.ink } else { s.muted })
                    .child(badge)
                    .on_press(cx, move |wb, _, cx| {
                        wb.agent_space_ui.new_issue_machine = mach.clone();
                        cx.notify();
                    }),
            );
        }

        let prio = self.agent_space_ui.new_issue_priority;
        let wt = self.agent_space_ui.new_issue_worktree;

        card_box(s)
            .w_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(s.font_size(FS_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick("新建 Agent Space 任务", "Create Agent Space Issue")),
                    )
                    .child(
                        icon_button_sm("space-close-new-issue", ProIcon::Close, loc.pick("关闭", "Close"), s)
                            .on_press(cx, |wb, _, cx| {
                                wb.agent_space_ui.new_issue_open = false;
                                cx.notify();
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(div().flex_1().child(self.agent_space_ui.new_issue_title.clone()))
                    .child(div().flex_1().child(self.agent_space_ui.new_issue_desc.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(loc.pick("指派给（智能体 / 小队 / 成员）", "Assign to (Agent / Squad / Human)")),
                    )
                    .child(assignee_chips),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                Tactile::soft("new-issue-prio", s)
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(R_PILL))
                                    .gap(px(6.))
                                    .child(render_priority_bars(prio, s))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.ink)
                                            .child(format!(
                                                "{}: {}",
                                                loc.pick("优先级", "Priority"),
                                                prio.label(zh)
                                            )),
                                    )
                                    .on_press(cx, |wb, _, cx| {
                                        wb.agent_space_ui.new_issue_priority =
                                            wb.agent_space_ui.new_issue_priority.next();
                                        cx.notify();
                                    }),
                            )
                            .child(
                                Tactile::soft("new-issue-wt", s)
                                    .lit(wt)
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(R_PILL))
                                    .gap(px(5.))
                                    .child(pro_icon(
                                        ProIcon::GitBranch,
                                        ICON_XS,
                                        if wt { s.primary } else { s.muted },
                                    ))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(if wt { s.ink } else { s.muted })
                                            .child(loc.pick("Git Worktree 隔离", "Worktree Isolation")),
                                    )
                                    .on_press(cx, |wb, _, cx| {
                                        wb.agent_space_ui.new_issue_worktree =
                                            !wb.agent_space_ui.new_issue_worktree;
                                        cx.notify();
                                    }),
                            )
                            .child(machine_chips),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                outline_button(
                                    "new-issue-save-backlog",
                                    loc.pick("加入待办", "Save to Backlog"),
                                    s,
                                )
                                .on_press(cx, |wb, window, cx| {
                                    wb.submit_new_space_issue(false, window, cx);
                                }),
                            )
                            .child(
                                primary_button(
                                    "new-issue-create-dispatch",
                                    loc.pick("创建并立即派发", "Create & Dispatch"),
                                    s,
                                )
                                .child(pro_icon(ProIcon::Play, ICON_XS, s.on_primary))
                                .on_press(cx, |wb, window, cx| {
                                    wb.submit_new_space_issue(true, window, cx);
                                }),
                            ),
                    ),
            )
    }

    fn submit_new_space_issue(
        &mut self,
        dispatch_now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .agent_space_ui
            .new_issue_title
            .read(cx)
            .value(cx)
            .trim()
            .to_owned();
        if title.is_empty() {
            self.notify_warning(
                self.ui_locale.pick("请先输入任务标题", "Please enter an issue title"),
                cx,
            );
            return;
        }
        let desc = self
            .agent_space_ui
            .new_issue_desc
            .read(cx)
            .value(cx)
            .trim()
            .to_owned();
        let actor = self.agent_space.owner_name();
        let ws = self.effective_workspace_dir();
        let blocker = self.agent_space_ui.new_issue_blocker.into_iter().collect();
        let issue = self.agent_space.create_issue(
            title,
            desc,
            self.agent_space_ui.new_issue_priority,
            self.agent_space_ui.new_issue_assignee.clone(),
            self.agent_space_ui.new_issue_machine.clone(),
            self.agent_space_ui.new_issue_worktree,
            blocker,
            Vec::new(),
            &actor,
            None,
            Some(ws),
            dispatch_now,
        );
        self.agent_space_ui
            .new_issue_title
            .update(cx, |f, cx| f.set_value("", window, cx));
        self.agent_space_ui
            .new_issue_desc
            .update(cx, |f, cx| f.set_value("", window, cx));
        self.agent_space_ui.new_issue_open = false;
        self.agent_space_ui.selected_issue_id = Some(issue.id);
        self.persist_and_sync_agent_space();
        if dispatch_now && issue.column == IssueColumn::Queued {
            self.dispatch_agent_space_issue(issue.id, cx);
        } else {
            self.notify_toast(
                format!(
                    "{} {} · {}",
                    self.ui_locale.pick("已创建任务", "Created"),
                    issue.key,
                    issue.title
                ),
                cx,
            );
            cx.notify();
        }
    }

    fn render_kanban_columns(
        &mut self,
        issues: &[SpaceIssue],
        zh: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let frame_bg = if s.dark {
            hsla(0., 0., 1., 0.028)
        } else {
            hsla(0., 0., 0., 0.022)
        };
        let visible_cols: Vec<IssueColumn> = match self.agent_space_ui.scope {
            BoardScopeFilter::All => IssueColumn::ALL.to_vec(),
            BoardScopeFilter::Review => vec![IssueColumn::InReview],
            BoardScopeFilter::Active => vec![
                IssueColumn::Queued,
                IssueColumn::InProgress,
                IssueColumn::Blocked,
            ],
            BoardScopeFilter::Done => vec![IssueColumn::Done],
        };

        let mut board = div()
            .id("space-kanban-scroll-x")
            .size_full()
            .px(px(18.))
            .pb(px(16.))
            .flex()
            .gap(px(10.))
            .overflow_x_scroll();

        for col in visible_cols {
            let col_issues: Vec<&SpaceIssue> = issues.iter().filter(|i| i.column == col).collect();
            let count = col_issues.len();
            let dot = column_dot_color(col, s);

            let col_head = div()
                .h(px(36.))
                .px(px(8.))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(if col == IssueColumn::InProgress && count > 0 {
                            pulse_beacon(dot, 7., true, window, cx).into_any_element()
                        } else {
                            div().size(px(7.)).rounded_full().bg(dot).into_any_element()
                        })
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(col.label(zh)),
                        ),
                )
                .child(
                    div()
                        .min_w(px(22.))
                        .h(px(18.))
                        .px(px(6.))
                        .rounded(px(R_SM))
                        .bg(s.soft)
                        .font_features(tnum_features())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(s.font_size(FS_TAG))
                        .text_color(s.muted)
                        .child(count.to_string()),
                );

            let mut cards = div()
                .id(SharedString::from(format!("space-col-cards-{col:?}")))
                .flex_1()
                .min_h_0()
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(7.))
                .overflow_y_scroll();

            if col_issues.is_empty() {
                cards = cards.child(
                    div()
                        .py(px(20.))
                        .px(px(12.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(s.line_soft)
                        .text_center()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.faint)
                        .child(if zh { "暂无任务" } else { "Empty" }),
                );
            } else {
                for issue in col_issues {
                    cards = cards.child(self.render_kanban_card(issue, zh, s, cx));
                }
            }

            board = board.child(
                div()
                    .w(px(274.))
                    .flex_none()
                    .h_full()
                    .p(px(6.))
                    .rounded(px(R_CARD))
                    .bg(frame_bg)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(col_head)
                    .child(cards),
            );
        }

        board.into_any_element()
    }

    fn render_kanban_card(
        &self,
        issue: &SpaceIssue,
        zh: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = issue.id;
        let selected = self.agent_space_ui.selected_issue_id == Some(id);
        let assignee_name = self.agent_space.assignee_display_name(&issue.assignee, zh);
        let blockers = self.agent_space.unresolved_blockers(issue);
        let is_running = issue.column == IssueColumn::InProgress;
        let linked_chat = issue.linked_chat_id;

        let avatar: AnyElement = match &issue.assignee {
            IssueAssignee::Agent { agent_id } => {
                let color = self
                    .agent_space
                    .agents
                    .iter()
                    .find(|a| a.id == *agent_id)
                    .map(|a| Hsla::from(rgb(a.color_rgb)))
                    .unwrap_or(s.primary);
                pro_agent_avatar(agent_id, color, 16., is_running, 0., cx)
            }
            IssueAssignee::Squad { .. } => pro_icon(ProIcon::Users, ICON_XS, s.primary).into_any_element(),
            IssueAssignee::Human { .. } => pro_person_avatar(&assignee_name, 16., false, None, cx),
            IssueAssignee::Unassigned => pro_icon(ProIcon::User, ICON_XS, s.faint).into_any_element(),
        };

        let squad_progress = if let IssueAssignee::Squad { squad_id } = issue.assignee {
            self.agent_space
                .squads
                .iter()
                .find(|sq| sq.id == squad_id)
                .map(|sq| {
                    let total = sq.stages.len().max(1);
                    let cur = (issue.current_stage_idx + 1).min(total);
                    let st_name = sq
                        .stages
                        .get(issue.current_stage_idx)
                        .map(|st| st.name.as_str())
                        .unwrap_or("");
                    format!("Stage {cur}/{total} · {st_name}")
                })
        } else {
            None
        };

        let mut meta_pills = div().flex().items_center().flex_wrap().gap(px(4.));
        if issue.target_machine.is_remote() {
            meta_pills = meta_pills.child(pro_badge(
                issue.target_machine.badge(zh),
                ProTone::Blue,
                false,
                cx,
            ));
        }
        if issue.worktree_isolation {
            meta_pills = meta_pills.child(pro_badge("Worktree", ProTone::Purple, false, cx));
        }
        if let Some(ref src) = issue.source_channel {
            meta_pills = meta_pills.child(pro_badge(src.clone(), ProTone::Neutral, false, cx));
        }
        if !blockers.is_empty() {
            meta_pills = meta_pills.child(pro_badge(
                format!("{} {}", if zh { "等待" } else { "Blocked by" }, blockers.join(",")),
                ProTone::Red,
                true,
                cx,
            ));
        }

        let quick_action: Option<AnyElement> = match issue.column {
            IssueColumn::InReview => Some(
                soft_button_sm(
                    SharedString::from(format!("card-approve-{id}")),
                    if zh { "通过" } else { "Approve" },
                    s,
                )
                .on_press(cx, move |wb, _, cx| {
                    let actor = wb.agent_space.owner_name();
                    match wb.agent_space.approve_review(id, &actor, SpaceRole::Owner) {
                        Ok(woken) => {
                            wb.persist_and_sync_agent_space();
                            if !woken.is_empty() {
                                wb.claim_next_agent_space_queued(cx);
                            }
                            wb.notify_toast(
                                wb.ui_locale.pick("已通过评审并标记完成", "Approved & Completed"),
                                cx,
                            );
                        }
                        Err(e) => wb.notify_warning(e.to_string(), cx),
                    }
                    cx.notify();
                })
                .into_any_element(),
            ),
            IssueColumn::Backlog | IssueColumn::Queued => {
                matches!(
                    issue.assignee,
                    IssueAssignee::Agent { .. } | IssueAssignee::Squad { .. }
                )
                .then(|| {
                    soft_button_sm(
                        SharedString::from(format!("card-dispatch-{id}")),
                        if zh { "派发" } else { "Run" },
                        s,
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.dispatch_agent_space_issue(id, cx);
                    })
                    .into_any_element()
                })
            }
            _ => linked_chat.map(|cid| {
                soft_button_sm(
                    SharedString::from(format!("card-open-chat-{id}")),
                    if zh { "对话" } else { "Thread" },
                    s,
                )
                .on_press(cx, move |wb, window, cx| {
                    wb.open_chat(cid, window, cx);
                })
                .into_any_element()
            }),
        };

        let excerpt = issue
            .last_output_summary
            .as_deref()
            .filter(|t| !t.is_empty())
            .or_else(|| (!issue.description.is_empty()).then_some(issue.description.as_str()));

        let border_col = if selected {
            s.primary
        } else if issue.column == IssueColumn::InReview {
            s.pro.amber.opacity(0.6)
        } else {
            s.line
        };

        div()
            .id(SharedString::from(format!("space-card-{id}")))
            .cursor_pointer()
            .rounded(px(10.))
            .bg(s.card)
            .border_1()
            .border_color(border_col)
            .hover({
                let hover_border = s.line_strong;
                move |st| st.border_color(hover_border)
            })
            .pt(px(11.))
            .pb(px(10.))
            .px(px(13.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .on_click(cx.listener(move |wb, _, _, cx| {
                wb.agent_space_ui.selected_issue_id = Some(id);
                wb.agent_space_ui.skill_drawer_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(render_priority_bars(issue.priority, s))
                            .child(
                                div()
                                    .font_family(mono_font(cx))
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(issue.key.clone()),
                            ),
                    )
                    .when(issue.tokens_used > 0, |row| {
                        row.child(
                            div()
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(format_compact_tokens(issue.tokens_used)),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(s.font_size(FS_CONTROL))
                    .line_height(px(19.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(issue.title.clone()),
            )
            .when_some(excerpt, |card, text| {
                card.child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .line_height(px(17.))
                        .text_color(s.muted)
                        .child(truncate_chars(text, 88)),
                )
            })
            .when_some(squad_progress, |card, sp| {
                card.child(
                    div()
                        .text_size(s.font_size(FS_TAG))
                        .text_color(s.primary)
                        .child(sp),
                )
            })
            .when(
                issue.target_machine.is_remote()
                    || issue.worktree_isolation
                    || issue.source_channel.is_some()
                    || !blockers.is_empty(),
                |card| card.child(meta_pills),
            )
            .child(
                div()
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(avatar)
                            .child(
                                div()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.text)
                                    .child(assignee_name),
                            ),
                    )
                    .when_some(quick_action, |row, btn| row.child(btn)),
            )
    }

    fn render_issue_list_rows(
        &mut self,
        issues: &[SpaceIssue],
        zh: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut col = div()
            .id("space-list-scroll")
            .size_full()
            .overflow_y_scroll()
            .px(px(22.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.));

        if issues.is_empty() {
            return col
                .child(
                    card_box(s)
                        .p(px(28.))
                        .text_center()
                        .text_size(s.font_size(FS_UI))
                        .text_color(s.muted)
                        .child(if zh {
                            "当前暂无任务，点击右上角「新建任务」开始指派 Agent 或小队。"
                        } else {
                            "No issues yet. Click New Issue to assign an Agent or Squad."
                        }),
                )
                .into_any_element();
        }

        for group_col in IssueColumn::ALL {
            let group: Vec<&SpaceIssue> = issues.iter().filter(|i| i.column == group_col).collect();
            if group.is_empty() {
                continue;
            }
            let mut card = card_box(s).flex().flex_col();
            for (idx, issue) in group.into_iter().enumerate() {
                if idx > 0 {
                    card = card.child(settings_divider(s));
                }
                let id = issue.id;
                let selected = self.agent_space_ui.selected_issue_id == Some(id);
                let assignee = self.agent_space.assignee_display_name(&issue.assignee, zh);
                let age = localized_relative_age(Some(issue.updated_ms), now_epoch_ms(), self.ui_locale);
                card = card.child(
                    Tactile::ghost(SharedString::from(format!("space-row-{id}")), s)
                        .lit(selected)
                        .w_full()
                        .px(px(14.))
                        .py(px(10.))
                        .gap(px(10.))
                        .child(render_priority_bars(issue.priority, s))
                        .child(
                            div()
                                .w(px(56.))
                                .flex_none()
                                .font_family(mono_font(cx))
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(issue.key.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child(issue.title.clone()),
                        )
                        .child(pro_badge(assignee, ProTone::Neutral, false, cx))
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(age),
                        )
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.selected_issue_id = Some(id);
                            cx.notify();
                        }),
                );
            }
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(settings_section_title(group_col.label(zh), s))
                    .child(card),
            );
        }

        col.into_any_element()
    }

    // ── Right Slide-In Issue Inspector Drawer ────────────────────────────────

    fn render_issue_inspector(
        &mut self,
        issue: SpaceIssue,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let id = issue.id;

        // Column switcher pills
        let mut status_row = div().flex().items_center().flex_wrap().gap(px(4.));
        for col in IssueColumn::ALL {
            let active = issue.column == col;
            status_row = status_row.child(
                Tactile::soft(SharedString::from(format!("insp-col-{col:?}")), s)
                    .lit(active)
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(R_PILL))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(if active { s.ink } else { s.muted })
                    .child(col.label(zh))
                    .on_press(cx, move |wb, _, cx| {
                        let actor = wb.agent_space.owner_name();
                        if let Ok(woken) = wb.agent_space.move_issue(id, col, &actor) {
                            wb.persist_and_sync_agent_space();
                            if !woken.is_empty() {
                                wb.claim_next_agent_space_queued(cx);
                            }
                        }
                        cx.notify();
                    }),
            );
        }

        // Review Gate Banner (when PendingReview / InReview)
        let review_gate_card = (issue.column == IssueColumn::InReview).then(|| {
            let summary = match &issue.review_state {
                ReviewGateState::PendingReview { summary, .. } => summary.clone(),
                _ => issue
                    .last_output_summary
                    .clone()
                    .unwrap_or_else(|| loc.pick("智能体已完成执行，请审核交付物。", "Agent finished execution. Ready for review.").to_owned()),
            };
            let linked = issue.linked_chat_id;
            div()
                .p(px(14.))
                .rounded(px(R_CARD))
                .bg(s.pro.amber_soft)
                .border_1()
                .border_color(s.pro.amber.opacity(0.55))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(pro_icon(ProIcon::Shield, ICON_SM, s.pro.amber_ink))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(s.pro.amber_ink)
                                        .child(loc.pick("人工评审门禁 · Review Gate", "Human Review Gate")),
                                ),
                        )
                        .when_some(linked, |row, cid| {
                            row.child(
                                soft_button_sm("insp-review-open-diff", loc.pick("打开对话与 Diff", "Open Diff"), s)
                                    .on_press(cx, move |wb, window, cx| wb.open_chat(cid, window, cx)),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .line_height(px(18.))
                        .text_color(s.ink)
                        .child(truncate_chars(&summary, 360)),
                )
                .child(self.agent_space_ui.review_feedback_input.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            primary_button_sm("insp-approve-gate", loc.pick("批准完成", "Approve & Ship"), s)
                                .child(pro_icon(ProIcon::Check, ICON_XS, s.on_primary))
                                .on_press(cx, move |wb, _, cx| {
                                    let actor = wb.agent_space.owner_name();
                                    match wb.agent_space.approve_review(id, &actor, SpaceRole::Owner) {
                                        Ok(woken) => {
                                            let key = wb
                                                .agent_space
                                                .issues
                                                .iter()
                                                .find(|i| i.id == id)
                                                .map(|i| format!("{} · {}", i.key, i.title))
                                                .unwrap_or_default();
                                            wb.persist_and_sync_agent_space();
                                            wb.notify_enabled_channels(
                                                format!("[已完成] {key} 已通过人工评审。"),
                                                false,
                                                false,
                                                true,
                                            );
                                            if !woken.is_empty() {
                                                wb.claim_next_agent_space_queued(cx);
                                                wb.notify_toast(
                                                    format!(
                                                        "{}（自动唤醒 {} 个下游任务）",
                                                        wb.ui_locale.pick("评审已通过", "Approved"),
                                                        woken.len()
                                                    ),
                                                    cx,
                                                );
                                            } else {
                                                wb.notify_toast(
                                                    wb.ui_locale.pick("评审已通过，任务完成", "Approved & Done"),
                                                    cx,
                                                );
                                            }
                                        }
                                        Err(e) => wb.notify_warning(e.to_string(), cx),
                                    }
                                    cx.notify();
                                }),
                        )
                        .child(
                            outline_button("insp-reject-gate", loc.pick("退回修改", "Request Changes"), s)
                                .on_press(cx, move |wb, window, cx| {
                                    let fb = wb
                                        .agent_space_ui
                                        .review_feedback_input
                                        .read(cx)
                                        .value(cx)
                                        .trim()
                                        .to_owned();
                                    let actor = wb.agent_space.owner_name();
                                    match wb.agent_space.request_changes(id, &actor, SpaceRole::Owner, fb) {
                                        Ok(()) => {
                                            wb.agent_space_ui
                                                .review_feedback_input
                                                .update(cx, |f, cx| f.set_value("", window, cx));
                                            wb.persist_and_sync_agent_space();
                                            wb.dispatch_agent_space_issue(id, cx);
                                        }
                                        Err(e) => wb.notify_warning(e.to_string(), cx),
                                    }
                                }),
                        ),
                )
        });

        // Assignee quick switcher
        let mut assignee_row = div().flex().items_center().flex_wrap().gap(px(5.));
        for agent in self.agent_space.agents.clone() {
            let aid = agent.id.clone();
            let active = matches!(&issue.assignee, IssueAssignee::Agent { agent_id } if agent_id == &aid);
            assignee_row = assignee_row.child(
                Tactile::soft(SharedString::from(format!("insp-asg-a-{aid}")), s)
                    .lit(active)
                    .h(px(24.))
                    .px(px(7.))
                    .rounded(px(R_PILL))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(if active { s.ink } else { s.muted })
                    .child(agent.display_name)
                    .on_press(cx, move |wb, _, cx| {
                        let actor = wb.agent_space.owner_name();
                        let _ = wb.agent_space.assign_issue(
                            id,
                            IssueAssignee::Agent { agent_id: aid.clone() },
                            &actor,
                            SpaceRole::Owner,
                        );
                        wb.persist_and_sync_agent_space();
                        cx.notify();
                    }),
            );
        }
        for sq in self.agent_space.squads.clone() {
            let sq_id = sq.id;
            let active = matches!(issue.assignee, IssueAssignee::Squad { squad_id } if squad_id == sq_id);
            assignee_row = assignee_row.child(
                Tactile::soft(SharedString::from(format!("insp-asg-sq-{sq_id}")), s)
                    .lit(active)
                    .h(px(24.))
                    .px(px(7.))
                    .rounded(px(R_PILL))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(if active { s.primary } else { s.muted })
                    .child(format!("Squad · {}", sq.name))
                    .on_press(cx, move |wb, _, cx| {
                        let actor = wb.agent_space.owner_name();
                        let _ = wb.agent_space.assign_issue(
                            id,
                            IssueAssignee::Squad { squad_id: sq_id },
                            &actor,
                            SpaceRole::Owner,
                        );
                        wb.persist_and_sync_agent_space();
                        cx.notify();
                    }),
            );
        }

        // Upstream dependencies toggle chips
        let other_issues: Vec<(Uuid, String, bool)> = self
            .agent_space
            .issues
            .iter()
            .filter(|o| o.id != id)
            .take(8)
            .map(|o| (o.id, o.key.clone(), issue.blocked_by.contains(&o.id)))
            .collect();
        let mut dep_row = div().flex().items_center().flex_wrap().gap(px(5.));
        for (oid, okey, linked) in other_issues {
            dep_row = dep_row.child(
                Tactile::soft(SharedString::from(format!("insp-dep-{oid}")), s)
                    .lit(linked)
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(R_PILL))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(if linked { s.pro.red_ink } else { s.muted })
                    .child(if linked { format!("依赖 {okey} ×") } else { format!("+ {okey}") })
                    .on_press(cx, move |wb, _, cx| {
                        let actor = wb.agent_space.owner_name();
                        if let Err(e) = wb.agent_space.toggle_dependency(id, oid, &actor) {
                            wb.notify_warning(e.to_string(), cx);
                        } else {
                            wb.persist_and_sync_agent_space();
                        }
                        cx.notify();
                    }),
            );
        }

        let insp_machines = self.agent_space.available_machines(&self.remote_infra);
        let mut insp_machine_row = div().flex().items_center().flex_wrap().gap(px(5.));
        for (mix, mach) in insp_machines.into_iter().enumerate() {
            let active = issue.target_machine == mach;
            let badge = mach.badge(zh);
            insp_machine_row = insp_machine_row.child(
                Tactile::soft(SharedString::from(format!("insp-mach-{mix}")), s)
                    .lit(active)
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(R_PILL))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(if active { s.ink } else { s.muted })
                    .child(badge)
                    .on_press(cx, move |wb, _, cx| {
                        if let Some(i) = wb.agent_space.issues.iter_mut().find(|x| x.id == id) {
                            i.target_machine = mach.clone();
                            i.updated_ms = now_epoch_ms();
                            wb.persist_and_sync_agent_space();
                            cx.notify();
                        }
                    }),
            );
        }
        let insp_prio = issue.priority;
        let insp_wt = issue.worktree_isolation;
        let can_live_steer = issue.column == IssueColumn::InProgress && issue.linked_chat_id.is_some();

        // Compound to SKILL.md inline panel
        let issue_for_draft = issue.clone();
        let skill_panel = self.agent_space_ui.skill_drawer_open.then(|| {
            sub_card_box(s)
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(s.font_size(FS_CONTROL))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.ink)
                        .child(loc.pick("沉淀为团队可复用技能（SKILL.md）", "Compound into Reusable SKILL.md")),
                )
                .child(self.agent_space_ui.skill_name_input.clone())
                .child(self.agent_space_ui.skill_desc_input.clone())
                .child(self.agent_space_ui.skill_body_input.clone())
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            soft_button_sm("insp-skill-cancel", loc.pick("取消", "Cancel"), s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.skill_drawer_open = false;
                                    cx.notify();
                                }),
                        )
                        .child(
                            primary_button_sm("insp-skill-write", loc.pick("写入 .agents/skills 并绑定", "Write SKILL.md & Bind"), s)
                                .on_press(cx, move |wb, _, cx| {
                                    let name = wb.agent_space_ui.skill_name_input.read(cx).value(cx).to_string();
                                    let desc = wb.agent_space_ui.skill_desc_input.read(cx).value(cx).to_string();
                                    let body = wb.agent_space_ui.skill_body_input.read(cx).value(cx).to_string();
                                    let ws = wb.effective_workspace_dir();
                                    wb.bridge.send(KarCommand::CompoundSkill {
                                        issue_id: Some(id),
                                        workspace: ws,
                                        name,
                                        description: desc,
                                        playbook_body: body,
                                    });
                                    wb.agent_space_ui.skill_drawer_open = false;
                                    cx.notify();
                                }),
                        ),
                )
        });

        // Sub-issues list
        let mut subs_col = div().flex().flex_col().gap(px(5.));
        for sub in &issue.sub_issues {
            let sid = sub.id;
            let done = sub.done;
            subs_col = subs_col.child(
                Tactile::ghost(SharedString::from(format!("insp-sub-{sid}")), s)
                    .w_full()
                    .px(px(6.))
                    .py(px(5.))
                    .gap(px(8.))
                    .child(
                        div()
                            .size(px(15.))
                            .rounded_full()
                            .border_1()
                            .border_color(if done { s.pro.green } else { s.line_strong })
                            .bg(if done { s.pro.green } else { transparent_black() })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(done, |d| d.child(pro_icon(ProIcon::Check, 10., white()))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(s.font_size(FS_META))
                            .text_color(if done { s.muted } else { s.ink })
                            .child(sub.title.clone()),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        let _ = wb.agent_space.toggle_sub_issue(id, sid);
                        wb.persist_and_sync_agent_space();
                        cx.notify();
                    }),
            );
        }

        // Comments
        let mut comments_col = div().flex().flex_col().gap(px(7.));
        for c in &issue.comments {
            comments_col = comments_col.child(
                sub_card_box(s)
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if c.is_agent { s.primary } else { s.ink })
                                    .child(c.author.clone()),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.faint)
                                    .child(localized_relative_age(Some(c.created_ms), now_epoch_ms(), loc)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .line_height(px(18.))
                            .text_color(s.text)
                            .child(c.body.clone()),
                    ),
            );
        }

        // Audit timeline
        let mut audit_col = div().flex().flex_col().gap(px(5.));
        for ev in issue.activity.iter().rev().take(8) {
            audit_col = audit_col.child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(format!("{} · {}", ev.actor, ev.summary)),
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(localized_relative_age(Some(ev.created_ms), now_epoch_ms(), loc)),
                    ),
            );
        }

        let linked_chat_id = issue.linked_chat_id;

        div()
            .w(px(396.))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(s.line)
            .bg(s.surface)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_family(mono_font(cx))
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.muted)
                                    .child(issue.key.clone()),
                            )
                            .child(pro_badge(issue.column.label(zh), column_tone(issue.column), true, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                icon_button_sm("insp-delete-issue", ProIcon::Trash, loc.pick("删除", "Delete"), s)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.agent_space.issues.retain(|i| i.id != id);
                                        wb.agent_space.reconcile_active_counts();
                                        wb.agent_space_ui.selected_issue_id = None;
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }),
                            )
                            .child(
                                icon_button_sm("insp-close-drawer", ProIcon::Close, loc.pick("关闭", "Close"), s)
                                    .on_press(cx, |wb, _, cx| {
                                        wb.agent_space_ui.selected_issue_id = None;
                                        cx.notify();
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .id("space-inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(issue.title.clone()),
                    )
                    .when(!issue.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(s.font_size(FS_CONTROL))
                                .line_height(px(20.))
                                .text_color(s.text)
                                .child(issue.description.clone()),
                        )
                    })
                    .when_some(review_gate_card, |d, card| d.child(card))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                primary_button_sm("insp-dispatch-now", loc.pick("立即派发执行", "Dispatch Now"), s)
                                    .child(pro_icon(ProIcon::Play, ICON_XS, s.on_primary))
                                    .on_press(cx, move |wb, _, cx| wb.dispatch_agent_space_issue(id, cx)),
                            )
                            .when_some(linked_chat_id, |row, cid| {
                                row.child(
                                    soft_button_sm("insp-open-thread", loc.pick("打开关联对话", "Open Thread"), s)
                                        .child(pro_icon(ProIcon::Thread, ICON_XS, s.ink))
                                        .on_press(cx, move |wb, window, cx| wb.open_chat(cid, window, cx)),
                                )
                            })
                            .child(
                                outline_button("insp-compound-skill", loc.pick("沉淀为 SKILL.md", "Compound Skill"), s)
                                    .on_press(cx, move |wb, window, cx| {
                                        let (name, desc, body) = draft_skill_from_issue(&issue_for_draft);
                                        wb.agent_space_ui
                                            .skill_name_input
                                            .update(cx, |f, cx| f.set_value(name, window, cx));
                                        wb.agent_space_ui
                                            .skill_desc_input
                                            .update(cx, |f, cx| f.set_value(desc, window, cx));
                                        wb.agent_space_ui
                                            .skill_body_input
                                            .update(cx, |f, cx| f.set_value(body, window, cx));
                                        wb.agent_space_ui.skill_drawer_open =
                                            !wb.agent_space_ui.skill_drawer_open;
                                        cx.notify();
                                    }),
                            ),
                    )
                    .when_some(skill_panel, |d, p| d.child(p))
                    .child(
                        sub_card_box(s)
                            .p(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick("状态列", "Status")),
                            )
                            .child(status_row)
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick("指派对象", "Assignee")),
                            )
                            .child(assignee_row)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .child(
                                        Tactile::soft("insp-prio-cycle", s)
                                            .h(px(24.))
                                            .px(px(8.))
                                            .rounded(px(R_PILL))
                                            .gap(px(5.))
                                            .child(render_priority_bars(insp_prio, s))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(s.ink)
                                                    .child(format!(
                                                        "{}: {}",
                                                        loc.pick("优先级", "Priority"),
                                                        insp_prio.label(zh)
                                                    )),
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(i) = wb.agent_space.issues.iter_mut().find(|x| x.id == id) {
                                                    i.priority = i.priority.next();
                                                    i.updated_ms = now_epoch_ms();
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                    )
                                    .child(
                                        Tactile::soft("insp-wt-toggle", s)
                                            .lit(insp_wt)
                                            .h(px(24.))
                                            .px(px(8.))
                                            .rounded(px(R_PILL))
                                            .gap(px(4.))
                                            .child(pro_icon(
                                                ProIcon::GitBranch,
                                                ICON_XS,
                                                if insp_wt { s.primary } else { s.muted },
                                            ))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(if insp_wt { s.ink } else { s.muted })
                                                    .child(loc.pick("Worktree 隔离", "Worktree")),
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(i) = wb.agent_space.issues.iter_mut().find(|x| x.id == id) {
                                                    i.worktree_isolation = !i.worktree_isolation;
                                                    i.updated_ms = now_epoch_ms();
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick("执行算力主机", "Execution Host")),
                            )
                            .child(insp_machine_row)
                            .when(!self.agent_space.issues.is_empty(), |box_d| {
                                box_d
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.muted)
                                            .child(loc.pick("前置依赖（完成后自动唤醒本任务）", "Dependencies (auto-wakes when Done)")),
                                    )
                                    .child(dep_row)
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(settings_section_title(loc.pick("子任务清单", "Sub-issues"), s))
                            .child(subs_col)
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(self.agent_space_ui.sub_issue_input.clone()))
                                    .child(
                                        soft_button_sm("insp-add-sub", loc.pick("添加", "Add"), s)
                                            .on_press(cx, move |wb, window, cx| {
                                                let txt = wb
                                                    .agent_space_ui
                                                    .sub_issue_input
                                                    .read(cx)
                                                    .value(cx)
                                                    .to_string();
                                                if wb.agent_space.add_sub_issue(id, txt).is_ok() {
                                                    wb.agent_space_ui
                                                        .sub_issue_input
                                                        .update(cx, |f, cx| f.set_value("", window, cx));
                                                    wb.persist_and_sync_agent_space();
                                                }
                                                cx.notify();
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(settings_section_title(loc.pick("协作评论与插话", "Comments & Steering"), s))
                            .child(comments_col)
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(self.agent_space_ui.comment_input.clone()))
                                    .when(can_live_steer, |row| {
                                        let cid = linked_chat_id.unwrap_or_default();
                                        row.child(
                                            soft_button_sm("insp-steer-live", loc.pick("插话纠偏", "Steer"), s)
                                                .child(pro_icon(ProIcon::Bolt, ICON_XS, s.primary))
                                                .on_press(cx, move |wb, window, cx| {
                                                    let txt = wb
                                                        .agent_space_ui
                                                        .comment_input
                                                        .read(cx)
                                                        .value(cx)
                                                        .trim()
                                                        .to_owned();
                                                    if txt.is_empty() {
                                                        return;
                                                    }
                                                    let actor = wb.agent_space.owner_name();
                                                    if wb.agent_space.add_comment(
                                                        id,
                                                        &actor,
                                                        false,
                                                        format!("[实时插话] {txt}"),
                                                    ).is_ok() {
                                                        wb.agent_space_ui
                                                            .comment_input
                                                            .update(cx, |f, cx| f.set_value("", window, cx));
                                                        wb.persist_and_sync_agent_space();
                                                        wb.bridge.send(KarCommand::SteerSpaceIssue {
                                                            chat_id: cid,
                                                            text: txt,
                                                        });
                                                    }
                                                    cx.notify();
                                                }),
                                        )
                                    })
                                    .child(
                                        primary_button_sm("insp-send-comment", loc.pick("发送", "Post"), s)
                                            .on_press(cx, move |wb, window, cx| {
                                                let txt = wb
                                                    .agent_space_ui
                                                    .comment_input
                                                    .read(cx)
                                                    .value(cx)
                                                    .trim()
                                                    .to_owned();
                                                if txt.is_empty() {
                                                    return;
                                                }
                                                let actor = wb.agent_space.owner_name();
                                                if wb.agent_space.add_comment(id, &actor, false, txt).is_ok() {
                                                    wb.agent_space_ui
                                                        .comment_input
                                                        .update(cx, |f, cx| f.set_value("", window, cx));
                                                    wb.persist_and_sync_agent_space();
                                                }
                                                cx.notify();
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(settings_section_title(loc.pick("审计记录", "Audit Log"), s))
                            .child(audit_col),
                    ),
            )
    }

    // ── Sub-View 2: Multi-Agent Squads & Pipeline Handoffs ───────────────────

    fn render_space_squads_view(
        &mut self,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;

        let mut page = div()
            .id("space-squads-scroll")
            .size_full()
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(18.))
            .flex()
            .flex_col()
            .gap(px(18.));

        page = page.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(loc.pick("智能体编排小队 · Squads", "Agent Squads & Handoff Pipelines")),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(loc.pick(
                                    "把任务指派给小队后，各阶段智能体会按流水线自动接力交接，最终进入人工 Review Gate。",
                                    "Assign an issue to a Squad: agents execute stages sequentially, hand off context automatically, and land in the human Review Gate.",
                                )),
                        ),
                )
                .child(
                    primary_button_sm("space-new-squad-btn", loc.pick("新建编排小队", "New Squad"), s)
                        .child(pro_icon(ProIcon::Plus, ICON_XS, s.on_primary))
                        .on_press(cx, |wb, _, cx| {
                            wb.agent_space_ui.squad_creator_open =
                                !wb.agent_space_ui.squad_creator_open;
                            cx.notify();
                        }),
                ),
        );

        if self.agent_space_ui.squad_creator_open {
            let agents_snap = self.agent_space.agents.clone();
            let mut st1_row = div().flex().items_center().flex_wrap().gap(px(5.));
            let mut st2_row = div().flex().items_center().flex_wrap().gap(px(5.));
            for a in &agents_snap {
                let id1 = a.id.clone();
                let id2 = a.id.clone();
                let active1 = self.agent_space_ui.squad_stage1_agent == id1;
                let active2 = self.agent_space_ui.squad_stage2_agent == id2;
                st1_row = st1_row.child(
                    Tactile::soft(SharedString::from(format!("sq-st1-{id1}")), s)
                        .lit(active1)
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(R_PILL))
                        .text_size(s.font_size(FS_TAG))
                        .text_color(if active1 { s.ink } else { s.muted })
                        .child(a.display_name.clone())
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.squad_stage1_agent = id1.clone();
                            cx.notify();
                        }),
                );
                st2_row = st2_row.child(
                    Tactile::soft(SharedString::from(format!("sq-st2-{id2}")), s)
                        .lit(active2)
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(R_PILL))
                        .text_size(s.font_size(FS_TAG))
                        .text_color(if active2 { s.ink } else { s.muted })
                        .child(a.display_name.clone())
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.squad_stage2_agent = id2.clone();
                            cx.notify();
                        }),
                );
            }

            page = page.child(
                card_box(s)
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.agent_space_ui.squad_name_input.clone())
                    .child(self.agent_space_ui.squad_desc_input.clone())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().text_size(s.font_size(FS_TAG)).text_color(s.muted).child(loc.pick("阶段 1（主实现 / 队长）", "Stage 1 (Leader / Implementer)")))
                            .child(st1_row)
                            .child(div().text_size(s.font_size(FS_TAG)).text_color(s.muted).child(loc.pick("阶段 2（交叉审查 / 验证）", "Stage 2 (Reviewer / Verifier)")))
                            .child(st2_row),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                primary_button_sm("sq-save-btn", loc.pick("创建小队", "Create Squad"), s)
                                    .on_press(cx, |wb, window, cx| {
                                        let name = wb.agent_space_ui.squad_name_input.read(cx).value(cx).trim().to_owned();
                                        if name.is_empty() {
                                            wb.notify_warning(wb.ui_locale.pick("请输入小队名称", "Enter squad name"), cx);
                                            return;
                                        }
                                        let desc = wb.agent_space_ui.squad_desc_input.read(cx).value(cx).trim().to_owned();
                                        let a1 = wb.agent_space_ui.squad_stage1_agent.clone();
                                        let a2 = wb.agent_space_ui.squad_stage2_agent.clone();
                                        wb.agent_space.squads.push(AgentSquad {
                                            id: Uuid::new_v4(),
                                            name,
                                            description: if desc.is_empty() {
                                                "两阶段自动交接研发小队".into()
                                            } else {
                                                desc
                                            },
                                            leader_agent_id: a1.clone(),
                                            stages: vec![
                                                SquadStage {
                                                    name: "主实现 · Implement".into(),
                                                    agent_id: a1,
                                                    instruction: "完成功能开发并运行测试".into(),
                                                    require_review_gate: false,
                                                },
                                                SquadStage {
                                                    name: "交叉评审 · Review".into(),
                                                    agent_id: a2,
                                                    instruction: "审查改动与测试覆盖率，汇总结论".into(),
                                                    require_review_gate: true,
                                                },
                                            ],
                                            human_reviewer_ids: Vec::new(),
                                            bound_skills: Vec::new(),
                                            color_rgb: 0x4779e9,
                                            total_handoffs: 0,
                                        });
                                        wb.agent_space_ui.squad_name_input.update(cx, |f, cx| f.set_value("", window, cx));
                                        wb.agent_space_ui.squad_desc_input.update(cx, |f, cx| f.set_value("", window, cx));
                                        wb.agent_space_ui.squad_creator_open = false;
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }),
                            ),
                    ),
            );
        }

        let all_squad_skills = self.merged_space_skills();
        for squad in self.agent_space.squads.clone() {
            let sq_id = squad.id;
            let mut squad_skill_row = div().flex().items_center().flex_wrap().gap(px(5.));
            for sk in &all_squad_skills {
                let bound = squad.bound_skills.contains(sk);
                let sk_s = sk.clone();
                squad_skill_row = squad_skill_row.child(
                    Tactile::soft(SharedString::from(format!("sq-sk-{sq_id}-{sk}")), s)
                        .lit(bound)
                        .h(px(22.))
                        .px(px(7.))
                        .rounded(px(R_PILL))
                        .text_size(s.font_size(FS_TAG))
                        .text_color(if bound { s.primary } else { s.muted })
                        .child(if bound { format!("✓ {sk}") } else { format!("+ {sk}") })
                        .on_press(cx, move |wb, _, cx| {
                            if let Some(sq) = wb.agent_space.squads.iter_mut().find(|x| x.id == sq_id)
                            {
                                if let Some(pos) = sq.bound_skills.iter().position(|x| x == &sk_s) {
                                    sq.bound_skills.remove(pos);
                                } else {
                                    sq.bound_skills.push(sk_s.clone());
                                }
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }
                        }),
                );
            }
            let active_in_squad = self
                .agent_space
                .issues
                .iter()
                .filter(|i| matches!(i.assignee, IssueAssignee::Squad { squad_id } if squad_id == sq_id) && !i.column.is_done())
                .count();

            let mut pipeline = div().flex().items_center().flex_wrap().gap(px(8.));
            for (idx, stage) in squad.stages.iter().enumerate() {
                if idx > 0 {
                    pipeline = pipeline.child(pro_icon(ProIcon::ArrowRight, ICON_SM, s.muted));
                }
                let color = self
                    .agent_space
                    .agents
                    .iter()
                    .find(|a| a.id == stage.agent_id)
                    .map(|a| Hsla::from(rgb(a.color_rgb)))
                    .unwrap_or(s.primary);
                pipeline = pipeline.child(
                    sub_card_box(s)
                        .px(px(12.))
                        .py(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(pro_agent_avatar(&stage.agent_id, color, 22., false, 0., cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(format!("{}. {}", idx + 1, stage.name)),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(runtime_display_name(&stage.agent_id)),
                                ),
                        ),
                );
            }
            pipeline = pipeline
                .child(pro_icon(ProIcon::ArrowRight, ICON_SM, s.muted))
                .child(pro_badge(
                    if zh { "人工 Review Gate" } else { "Human Review Gate" },
                    ProTone::Amber,
                    true,
                    cx,
                ));

            page = page.child(
                card_box(s)
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_SECTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(s.ink)
                                                    .child(squad.name.clone()),
                                            )
                                            .child(pro_badge(
                                                format!("{} {}", active_in_squad, loc.pick("进行中", "active")),
                                                ProTone::Blue,
                                                false,
                                                cx,
                                            ))
                                            .child(pro_badge(
                                                format!("{} {}", squad.total_handoffs, loc.pick("次自动交接", "handoffs")),
                                                ProTone::Neutral,
                                                false,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(squad.description.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        primary_button_sm(
                                            SharedString::from(format!("sq-dispatch-{sq_id}")),
                                            loc.pick("派发任务到此小队", "Assign Task"),
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            wb.agent_space_ui.new_issue_assignee =
                                                IssueAssignee::Squad { squad_id: sq_id };
                                            wb.agent_space_ui.sub_view = AgentSpaceSubView::Board;
                                            wb.agent_space_ui.new_issue_open = true;
                                            cx.notify();
                                        }),
                                    )
                                    .when(self.agent_space.squads.len() > 1, |r| {
                                        r.child(
                                            danger_button_sm(
                                                SharedString::from(format!("sq-del-{sq_id}")),
                                                loc.pick("删除", "Delete"),
                                                s,
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                wb.agent_space.squads.retain(|x| x.id != sq_id);
                                                wb.persist_and_sync_agent_space();
                                                cx.notify();
                                            }),
                                        )
                                    }),
                            ),
                    )
                    .child(pipeline)
                    .when(!all_squad_skills.is_empty(), |card| {
                        card.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(loc.pick("小队绑定技能：", "Squad skills:")),
                                )
                                .child(squad_skill_row),
                        )
                    }),
            );
        }

        page.into_any_element()
    }

    // ── Sub-View 3: Shared Agent Pool & Office Monitoring ────────────────────

    fn render_space_office_view(
        &mut self,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let machines = self.agent_space.available_machines(&self.remote_infra);
        let online_cnt = self
            .agent_space
            .agents
            .iter()
            .filter(|a| a.status != crate::agent_space::AgentPoolStatus::Offline)
            .count();
        let active_slots: usize = self
            .agent_space
            .agents
            .iter()
            .map(|a| a.active_runs as usize)
            .sum();
        let total_slots: usize = self
            .agent_space
            .agents
            .iter()
            .filter(|a| a.status != crate::agent_space::AgentPoolStatus::Offline)
            .map(|a| a.max_concurrent as usize)
            .sum();
        let total_tokens: u64 = self.agent_space.agents.iter().map(|a| a.total_tokens).sum();

        let metric_card = |label: &str, value: String, tone: Hsla| {
            card_box(s)
                .flex_1()
                .min_w(px(160.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(label.to_owned()),
                )
                .child(
                    div()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_METRIC))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tone)
                        .child(value),
                )
        };

        let kpis = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .child(metric_card(
                loc.pick("在线智能体", "Online Agents"),
                format!("{online_cnt}/{}", self.agent_space.agents.len()),
                s.ink,
            ))
            .child(metric_card(
                loc.pick("并发槽位占用", "Pool Concurrency"),
                format!("{active_slots}/{total_slots}"),
                s.primary,
            ))
            .child(metric_card(
                loc.pick("已连算力主机", "Compute Machines"),
                format!("{}", machines.len()),
                s.pro.green_ink,
            ))
            .child(metric_card(
                loc.pick("空间累计消耗", "Space Tokens"),
                format_compact_tokens(total_tokens),
                s.ink,
            ));

        // Connected Machines Strip (Local + SSH + Peer Kar)
        let mut machine_strip = div().flex().items_center().flex_wrap().gap(px(8.));
        for m in &machines {
            machine_strip = machine_strip.child(pro_badge(
                m.badge(zh),
                if m.is_remote() { ProTone::Blue } else { ProTone::Green },
                true,
                cx,
            ));
        }

        let mut agents_col = div().flex().flex_col().gap(px(10.));
        let all_skills = self.merged_space_skills();
        for agent in self.agent_space.agents.clone() {
            let aid = agent.id.clone();
            let ratio = if agent.max_concurrent == 0 {
                0.0
            } else {
                (agent.active_runs as f32 / agent.max_concurrent as f32).clamp(0.0, 1.0)
            };
            let rate = agent.success_rate();
            let color = Hsla::from(rgb(agent.color_rgb));
            let busy = agent.active_runs > 0;
            let tone = match agent.status {
                crate::agent_space::AgentPoolStatus::Busy => ProTone::Blue,
                crate::agent_space::AgentPoolStatus::Idle => ProTone::Green,
                crate::agent_space::AgentPoolStatus::Offline => ProTone::Neutral,
            };

            let mut skill_row = div().flex().items_center().flex_wrap().gap(px(5.));
            for sk in &all_skills {
                let bound = agent.bound_skills.contains(sk);
                let aid_s = aid.clone();
                let sk_s = sk.clone();
                skill_row = skill_row.child(
                    Tactile::soft(SharedString::from(format!("ag-sk-{aid}-{sk}")), s)
                        .lit(bound)
                        .h(px(22.))
                        .px(px(7.))
                        .rounded(px(R_PILL))
                        .text_size(s.font_size(FS_TAG))
                        .text_color(if bound { s.primary } else { s.muted })
                        .child(if bound { format!("✓ {sk}") } else { format!("+ {sk}") })
                        .on_press(cx, move |wb, _, cx| {
                            if let Some(a) = wb.agent_space.agents.iter_mut().find(|x| x.id == aid_s)
                            {
                                if let Some(pos) = a.bound_skills.iter().position(|x| x == &sk_s) {
                                    a.bound_skills.remove(pos);
                                } else {
                                    a.bound_skills.push(sk_s.clone());
                                }
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }
                        }),
                );
            }

            let aid_scope = aid.clone();
            let aid_inc = aid.clone();
            let aid_dec = aid.clone();
            let aid_retry = aid.clone();
            let aid_mach = aid.clone();
            let machines_clone = machines.clone();

            agents_col = agents_col.child(
                card_box(s)
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(pro_agent_avatar(&aid, color, 34., busy, 0., cx))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .text_size(s.font_size(FS_UI))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(s.ink)
                                                            .child(agent.display_name.clone()),
                                                    )
                                                    .child(pro_badge(agent.status.label(zh), tone, true, cx))
                                                    .child(pro_badge(agent.machine.badge(zh), ProTone::Neutral, false, cx)),
                                            )
                                            .child(
                                                div()
                                                    .font_features(tnum_features())
                                                    .text_size(s.font_size(FS_META))
                                                    .text_color(s.muted)
                                                    .child(format!(
                                                        "{} · {} {} · {}",
                                                        agent.model.as_deref().unwrap_or("default"),
                                                        agent.total_runs,
                                                        loc.pick("次运行", "runs"),
                                                        format_compact_tokens(agent.total_tokens)
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(pro_progress_ring(rate, 30., 3., s.pro.green, s.soft))
                                    .child(
                                        Tactile::soft(SharedString::from(format!("ag-scope-{aid}")), s)
                                            .h(px(26.))
                                            .px(px(9.))
                                            .rounded(px(R_PILL))
                                            .gap(px(5.))
                                            .child(pro_icon(ProIcon::Shield, ICON_XS, s.primary))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_META))
                                                    .text_color(s.ink)
                                                    .child(agent.access_scope.label(zh)),
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(a) = wb.agent_space.agents.iter_mut().find(|x| x.id == aid_scope) {
                                                    a.access_scope = a.access_scope.next();
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w(px(220.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .font_features(tnum_features())
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.muted)
                                            .child(format!(
                                                "{} {}/{}",
                                                loc.pick("并发槽位", "Concurrency"),
                                                agent.active_runs,
                                                agent.max_concurrent
                                            )),
                                    )
                                    .child(pro_spring_bar(
                                        SharedString::from(format!("ag-bar-{aid}")),
                                        ratio,
                                        6.,
                                        3.,
                                        s.soft,
                                        s.primary,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        soft_button_sm(SharedString::from(format!("ag-dec-{aid}")), "−", s)
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(a) = wb.agent_space.agents.iter_mut().find(|x| x.id == aid_dec) {
                                                    a.max_concurrent = a.max_concurrent.saturating_sub(1).max(1);
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                    )
                                    .child(
                                        soft_button_sm(SharedString::from(format!("ag-inc-{aid}")), "+", s)
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(a) = wb.agent_space.agents.iter_mut().find(|x| x.id == aid_inc) {
                                                    a.max_concurrent = (a.max_concurrent + 1).min(8);
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                    )
                                    .child(
                                        soft_button_sm(
                                            SharedString::from(format!("ag-retry-{aid}")),
                                            format!("{} {}", loc.pick("自动重试", "Retries"), agent.auto_retry),
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            if let Some(a) = wb.agent_space.agents.iter_mut().find(|x| x.id == aid_retry) {
                                                a.auto_retry = (a.auto_retry + 1) % 4;
                                                wb.persist_and_sync_agent_space();
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .when(machines_clone.len() > 1, |row| {
                                        row.child(
                                            soft_button_sm(
                                                SharedString::from(format!("ag-mach-{aid}")),
                                                loc.pick("切换执行主机", "Switch Host"),
                                                s,
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(a) = wb.agent_space.agents.iter_mut().find(|x| x.id == aid_mach) {
                                                    let cur = machines_clone
                                                        .iter()
                                                        .position(|m| m == &a.machine)
                                                        .unwrap_or(0);
                                                    let next = (cur + 1) % machines_clone.len();
                                                    a.machine = machines_clone[next].clone();
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                    }),
                            ),
                    )
                    .when(!all_skills.is_empty(), |card| {
                        card.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(loc.pick("绑定技能：", "Bound skills:")),
                                )
                                .child(skill_row),
                        )
                    }),
            );
        }

        div()
            .id("space-office-scroll")
            .size_full()
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(18.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(kpis)
            .child(
                card_box(s)
                    .p(px(14.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(loc.pick("已连接算力主机", "Connected Runtimes")),
                            )
                            .child(machine_strip),
                    )
                    .child(
                        outline_button("office-manage-remote", loc.pick("管理 SSH / Tailscale / Peer 主机", "Manage SSH / Tailscale / Peers"), s)
                            .on_press(cx, |wb, _, cx| {
                                wb.toggle_settings(SettingsTab::Remote, cx);
                                wb.bridge
                                    .send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
                            }),
                    ),
            )
            .child(settings_section_title(
                loc.pick("共享智能体池 · Agent Office", "Shared Agent Pool"),
                s,
            ))
            .child(agents_col)
            .into_any_element()
    }

    // ── Sub-View 4: Team Members RBAC & IM / Webhook Channels Bridge ─────────

    fn render_space_team_channels_view(
        &mut self,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let host_base = self
            .remote_infra
            .tailscale
            .https_endpoints
            .first()
            .cloned()
            .or_else(|| self.remote_telemetry.lan_url.clone())
            .or_else(|| self.remote_telemetry.listen_url.clone())
            .unwrap_or_else(|| "http://<本机IP>:<端口>".into());

        // Members Roster (KUI settings_members.rs aesthetic)
        let mut roster = card_box(s).flex().flex_col();
        for (idx, m) in self.agent_space.members.clone().into_iter().enumerate() {
            if idx > 0 {
                roster = roster.child(settings_divider(s));
            }
            let mid = m.id;
            let is_owner = m.role == SpaceRole::Owner;
            let role_tone = match m.role {
                SpaceRole::Owner | SpaceRole::Admin => ProTone::Blue,
                SpaceRole::Member => ProTone::Green,
                SpaceRole::Viewer | SpaceRole::Guest => ProTone::Neutral,
            };
            roster = roster.child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(pro_person_avatar(
                                &m.name,
                                32.,
                                false,
                                m.online.then_some(ProPresence::Online),
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_UI))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(s.ink)
                                                    .child(m.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_META))
                                                    .text_color(s.muted)
                                                    .child(m.handle.clone()),
                                            ),
                                    )
                                    .when_some(m.device_label.clone(), |d, dev| {
                                        d.child(
                                            div()
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.faint)
                                                .child(dev),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(if is_owner {
                                pro_badge(m.role.label(zh), role_tone, false, cx).into_any_element()
                            } else {
                                Tactile::soft(SharedString::from(format!("mem-role-{mid}")), s)
                                    .h(px(24.))
                                    .px(px(9.))
                                    .rounded(px(R_PILL))
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.ink)
                                    .child(m.role.label(zh))
                                    .on_press(cx, move |wb, _, cx| {
                                        if let Some(mem) = wb.agent_space.members.iter_mut().find(|x| x.id == mid) {
                                            mem.role = match mem.role {
                                                SpaceRole::Admin => SpaceRole::Member,
                                                SpaceRole::Member => SpaceRole::Viewer,
                                                SpaceRole::Viewer => SpaceRole::Guest,
                                                SpaceRole::Guest => SpaceRole::Admin,
                                                SpaceRole::Owner => SpaceRole::Owner,
                                            };
                                            wb.persist_and_sync_agent_space();
                                            cx.notify();
                                        }
                                    })
                                    .into_any_element()
                            })
                            .when(!is_owner, |r| {
                                r.child(
                                    danger_button_sm(
                                        SharedString::from(format!("mem-rm-{mid}")),
                                        loc.pick("移除", "Remove"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.agent_space.members.retain(|x| x.id != mid);
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }),
                                )
                            }),
                    ),
            );
        }

        // Add member inline bar
        let invite_role = self.agent_space_ui.member_invite_role;
        let add_member_card = card_box(s)
            .p(px(14.))
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(div().flex_1().min_w(px(140.)).child(self.agent_space_ui.member_name_input.clone()))
            .child(div().flex_1().min_w(px(140.)).child(self.agent_space_ui.member_handle_input.clone()))
            .child(
                soft_button_sm("invite-role-cycle", invite_role.label(zh), s).on_press(cx, |wb, _, cx| {
                    wb.agent_space_ui.member_invite_role = match wb.agent_space_ui.member_invite_role {
                        SpaceRole::Admin => SpaceRole::Member,
                        SpaceRole::Member => SpaceRole::Viewer,
                        SpaceRole::Viewer => SpaceRole::Guest,
                        _ => SpaceRole::Admin,
                    };
                    cx.notify();
                }),
            )
            .child(
                primary_button_sm("invite-member-submit", loc.pick("添加协作成员", "Add Member"), s)
                    .on_press(cx, |wb, window, cx| {
                        let name = wb.agent_space_ui.member_name_input.read(cx).value(cx).trim().to_owned();
                        if name.is_empty() {
                            wb.notify_warning(wb.ui_locale.pick("请输入成员名称", "Enter member name"), cx);
                            return;
                        }
                        let raw_h = wb.agent_space_ui.member_handle_input.read(cx).value(cx).trim().to_owned();
                        let handle = if raw_h.is_empty() {
                            format!("@{}", name.to_ascii_lowercase())
                        } else {
                            raw_h
                        };
                        wb.agent_space.members.push(SpaceMember {
                            id: Uuid::new_v4(),
                            name,
                            handle,
                            role: wb.agent_space_ui.member_invite_role,
                            online: false,
                            device_label: None,
                            invited: true,
                            joined_ms: now_epoch_ms(),
                        });
                        wb.agent_space.mode = SpaceMode::SharedTeam;
                        wb.agent_space_ui.member_name_input.update(cx, |f, cx| f.set_value("", window, cx));
                        wb.agent_space_ui.member_handle_input.update(cx, |f, cx| f.set_value("", window, cx));
                        wb.persist_and_sync_agent_space();
                        wb.notify_toast(wb.ui_locale.pick("已添加团队成员并开启团队共享模式", "Member added (Shared Team enabled)"), cx);
                        cx.notify();
                    }),
            );

        // IM & Webhook Channels section
        let mut channels_col = div().flex().flex_col().gap(px(10.));
        if self.agent_space_ui.channel_creator_open {
            let mut kind_row = div().flex().items_center().flex_wrap().gap(px(6.));
            for k in ChannelKind::ALL {
                let active = self.agent_space_ui.channel_kind == k;
                kind_row = kind_row.child(
                    Tactile::soft(SharedString::from(format!("ch-kind-{k:?}")), s)
                        .lit(active)
                        .h(px(26.))
                        .px(px(9.))
                        .rounded(px(R_PILL))
                        .text_size(s.font_size(FS_META))
                        .text_color(if active { s.ink } else { s.muted })
                        .child(k.label(zh))
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.channel_kind = k;
                            cx.notify();
                        }),
                );
            }
            channels_col = channels_col.child(
                card_box(s)
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(kind_row)
                    .child(self.agent_space_ui.channel_name_input.clone())
                    .child(self.agent_space_ui.channel_outbound_input.clone())
                    .child(self.agent_space_ui.channel_secret_input.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Tactile::soft("ch-auto-dispatch-toggle", s)
                                    .lit(self.agent_space_ui.channel_auto_dispatch)
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(R_PILL))
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.ink)
                                    .child(if self.agent_space_ui.channel_auto_dispatch {
                                        loc.pick("✓ 收到消息后自动派发给 Agent", "✓ Auto-dispatch inbound messages")
                                    } else {
                                        loc.pick("收到消息仅进入待办列", "Add inbound messages to Backlog")
                                    })
                                    .on_press(cx, |wb, _, cx| {
                                        wb.agent_space_ui.channel_auto_dispatch =
                                            !wb.agent_space_ui.channel_auto_dispatch;
                                        cx.notify();
                                    }),
                            )
                            .child(
                                primary_button_sm("ch-create-save", loc.pick("创建渠道连接器", "Create Channel"), s)
                                    .on_press(cx, |wb, window, cx| {
                                        let kind = wb.agent_space_ui.channel_kind;
                                        let raw_name = wb.agent_space_ui.channel_name_input.read(cx).value(cx).trim().to_owned();
                                        let name = if raw_name.is_empty() {
                                            kind.label(wb.ui_locale == UiLocale::Zh).to_owned()
                                        } else {
                                            raw_name
                                        };
                                        let outbound = wb.agent_space_ui.channel_outbound_input.read(cx).value(cx).trim().to_owned();
                                        let secret = wb.agent_space_ui.channel_secret_input.read(cx).value(cx).trim().to_owned();
                                        let default_asg = wb
                                            .agent_space
                                            .agents
                                            .first()
                                            .map(|a| IssueAssignee::Agent { agent_id: a.id.clone() })
                                            .unwrap_or(IssueAssignee::Unassigned);
                                        wb.agent_space.channels.push(ChannelConnector {
                                            id: Uuid::new_v4(),
                                            kind,
                                            name,
                                            enabled: true,
                                            outbound_webhook_url: outbound,
                                            inbound_secret: secret,
                                            default_assignee: default_asg,
                                            auto_dispatch_inbound: wb.agent_space_ui.channel_auto_dispatch,
                                            notify_on_review: true,
                                            notify_on_blocked: true,
                                            notify_on_done: false,
                                            deliveries_in: 0,
                                            deliveries_out: 0,
                                            last_event_ms: None,
                                        });
                                        wb.agent_space_ui.channel_name_input.update(cx, |f, cx| f.set_value("", window, cx));
                                        wb.agent_space_ui.channel_outbound_input.update(cx, |f, cx| f.set_value("", window, cx));
                                        wb.agent_space_ui.channel_secret_input.update(cx, |f, cx| f.set_value("", window, cx));
                                        wb.agent_space_ui.channel_creator_open = false;
                                        wb.persist_and_sync_agent_space();
                                        wb.notify_toast(wb.ui_locale.pick("渠道连接器已就绪（请开启远端共享以接收公网/内网 Webhook）", "Channel created"), cx);
                                        cx.notify();
                                    }),
                            ),
                    ),
            );
        }

        for ch in self.agent_space.channels.clone() {
            let cid = ch.id;
            let full_inbound = format!("{}{}", host_base.trim_end_matches('/'), ch.inbound_path());
            let copy_url = full_inbound.clone();
            let ch_for_ping = ch.clone();
            channels_col = channels_col.child(
                card_box(s)
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .size(px(10.))
                                            .rounded_full()
                                            .bg(Hsla::from(rgb(ch.kind.accent_rgb()))),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(ch.name.clone()),
                                    )
                                    .child(pro_badge(ch.kind.label(zh), ProTone::Neutral, false, cx))
                                    .child(pro_badge(
                                        format!("入站 {} · 出站 {}", ch.deliveries_in, ch.deliveries_out),
                                        ProTone::Blue,
                                        false,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        soft_button_sm(
                                            SharedString::from(format!("ch-toggle-{cid}")),
                                            if ch.enabled {
                                                loc.pick("已启用", "Enabled")
                                            } else {
                                                loc.pick("已停用", "Disabled")
                                            },
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            if let Some(c) = wb.agent_space.channels.iter_mut().find(|x| x.id == cid) {
                                                c.enabled = !c.enabled;
                                                wb.persist_and_sync_agent_space();
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .when(!ch.outbound_webhook_url.is_empty(), |r| {
                                        r.child(
                                            soft_button_sm(
                                                SharedString::from(format!("ch-ping-{cid}")),
                                                loc.pick("测试推送", "Test Ping"),
                                                s,
                                            )
                                            .on_press(cx, move |wb, _, _| {
                                                wb.bridge.send(KarCommand::SendChannelNotification {
                                                    connector: ch_for_ping.clone(),
                                                    message: "来自 Kwork Agent Space 的连接测试消息：Review Gate 与任务通知链路畅通。".into(),
                                                    is_test_ping: true,
                                                });
                                            }),
                                        )
                                    })
                                    .child(
                                        danger_button_sm(
                                            SharedString::from(format!("ch-del-{cid}")),
                                            loc.pick("删除", "Delete"),
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            wb.agent_space.channels.retain(|x| x.id != cid);
                                            wb.persist_and_sync_agent_space();
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(R_CTRL))
                            .bg(s.soft)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_font(cx))
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.text)
                                    .child(format!("POST {full_inbound}")),
                            )
                            .child(
                                text_button_sm(
                                    SharedString::from(format!("ch-copy-{cid}")),
                                    loc.pick("复制入站地址", "Copy URL"),
                                    s,
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                                    wb.notify_toast(wb.ui_locale.pick("已复制渠道入站 Webhook 地址", "Copied channel webhook URL"), cx);
                                }),
                            ),
                    ),
            );
        }

        div()
            .id("space-team-scroll")
            .size_full()
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(18.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(settings_section_title(
                        loc.pick("空间成员与 RBAC 角色", "Workspace Members & Roles"),
                        s,
                    ))
                    .child(
                        outline_button("team-open-qr", loc.pick("扫码 / 手机双向接入", "QR & Mobile Pairing"), s)
                            .on_press(cx, |wb, _, cx| wb.toggle_settings(SettingsTab::Remote, cx)),
                    ),
            )
            .child(roster)
            .child(add_member_card)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(settings_section_title(
                        loc.pick(
                            "IM 与外部渠道桥接（飞书 / 钉钉 / 企微 / Slack / Telegram / Webhook）",
                            "IM & Webhook Channels (Feishu / DingTalk / WeCom / Slack / Telegram)",
                        ),
                        s,
                    ))
                    .child(
                        primary_button_sm("team-add-channel", loc.pick("添加渠道", "Add Channel"), s)
                            .child(pro_icon(ProIcon::Plus, ICON_XS, s.on_primary))
                            .on_press(cx, |wb, _, cx| {
                                wb.agent_space_ui.channel_creator_open =
                                    !wb.agent_space_ui.channel_creator_open;
                                cx.notify();
                            }),
                    ),
            )
            .child(channels_col)
            .into_any_element()
    }
}
