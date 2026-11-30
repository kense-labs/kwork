//! Pure-GPUI + KUI Human-Centric Agent Space ("智能体空间"):
//!
//! Designed so non-AI / non-technical teammates can collaborate effortlessly AND continuously
//! improve team quality, while preserving 100% of Kwork's engineering power via progressive disclosure:
//! - Unified single-bar macOS native chrome with translucent frosted depth (`surface_ground` / `frosted_composer` / `frosted_card` / `frosted_panel`)
//! - Natural-language Hero "交代一件事" composer with real-time smart routing & 6 one-click scenario starters
//! - Calm 4-lane Focus Board (`待我拍板` · `正在推进` · `计划中` · `已交付`) + Pro 6-column & List views
//! - Visual multi-step Collaboration Teams + friendly AI Assistant roster (with collapsible concurrency/RBAC/host controls)
//! - Dedicated Continuous Optimization & Team Playbooks center (first-pass quality ring, auto-detected revision insights, 1-click team-wide learning backed by real `SKILL.md`)
//! - 1-click live QR Code colleague invitation, Team RBAC roster, IM Group Bots (Feishu/DingTalk/WeCom/Slack/Telegram), and remote compute infra links

use std::time::Instant;

use gpui::{prelude::*, *};
use kui::{
    components::{
        input::Input,
        pro_chrome::{
            ProPresence, ProTone, pro_agent_avatar, pro_badge, pro_fold, pro_person_avatar,
            pro_progress_ring, pro_spring_bar, pro_view_transition_fill,
        },
    },
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        pro_icons::{ProIcon, pro_icon},
    },
};
use uuid::Uuid;

use crate::{
    agent_space::{
        AgentPoolStatus, AgentSquad, ChannelConnector, ChannelKind, FocusLane, IssueAssignee,
        IssueColumn, IssuePriority, MachineTarget, OptimizationSuggestionKind, SpaceIssue,
        SpaceMember, SpaceMode, SpaceRole, SquadStage, draft_skill_from_issue,
        friendly_agent_persona, sanitize_skill_slug, starter_team_playbooks, truncate_chars,
    },
    kar_bridge::{KarCommand, RemoteInfraAction},
    qr::render_qr_canvas,
    remote_link::now_epoch_ms,
    types::localized_relative_age,
    ui_motion::{
        Tactile, danger_button_sm, icon_button_sm, primary_button, primary_button_sm, pulse_beacon,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        CTRL_SM_H, FS_CONTROL, FS_META, FS_METRIC, FS_READ, FS_SECTION, FS_TAG, FS_TITLE, FS_UI,
        ICON_SM, ICON_XS, LH_META, LH_UI, R_CARD, R_CTRL, R_PILL, R_SM, R_XS, SkillCardGlyph,
        StudioPalette, UiLocale, frosted_card, frosted_composer, frosted_panel, macos_traffic_pad,
        material::surface_ground, mono_font, titlebar_row, tnum_features,
    },
    ui_settings::SettingsTab,
    workbench::KarWorkbench,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentSpaceSubView {
    #[default]
    Board,
    Squads,
    Playbooks,
    TeamChannels,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardPresentation {
    #[default]
    Focus4,
    Kanban6,
    List,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectorTab {
    #[default]
    Overview,
    Discussion,
    Timeline,
}

pub struct AgentSpaceUiState {
    pub sub_view: AgentSpaceSubView,
    pub board_mode: BoardPresentation,
    pub search_editor: Entity<Editor>,
    pub quick_editor: Entity<Editor>,
    pub composer_picker_open: bool,
    pub composer_options_open: bool,
    pub show_templates: bool,
    pub selected_issue_id: Option<Uuid>,
    pub inspector_tab: InspectorTab,
    pub inspector_advanced_open: bool,
    pub expanded_agent_id: Option<String>,
    pub infra_advanced_open: bool,
    pub boot_instant: Instant,
    // Task options & drawer inputs
    pub new_issue_desc: Entity<Input>,
    pub new_issue_priority: IssuePriority,
    pub new_issue_assignee: IssueAssignee,
    pub new_issue_machine: MachineTarget,
    pub new_issue_worktree: bool,
    pub new_issue_blocker: Option<Uuid>,
    pub comment_input: Entity<Input>,
    pub sub_issue_input: Entity<Input>,
    pub review_feedback_input: Entity<Input>,
    // Shared with ui_skills_mcp.rs for SKILL.md compounding
    pub skill_drawer_open: bool,
    pub skill_source_issue_id: Option<Uuid>,
    pub skill_name_input: Entity<Input>,
    pub skill_desc_input: Entity<Input>,
    pub skill_body_input: Entity<Input>,
    // Collaboration Team creator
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
            ed.set_placeholder("搜索事项或负责人…");
            ed.font_size = FS_META;
            ed
        });
        cx.subscribe(&search_editor, |_, _, _: &EditEvent, cx| {
            cx.notify();
        })
        .detach();

        let quick_editor = cx.new(|cx| {
            let mut ed = Editor::new("交代一件事", InputMode::Single, window, cx);
            ed.set_placeholder("说一句想让团队完成的事，按回车立刻交给他们…");
            ed.font_size = FS_READ;
            ed
        });
        cx.subscribe_in(&quick_editor, window, |wb, _, ev: &EditEvent, window, cx| match ev {
            EditEvent::Changed => cx.notify(),
            EditEvent::Submitted => {
                wb.submit_quick_agent_space_task(true, window, cx);
            }
            _ => {}
        })
        .detach();

        let mk = |id: &'static str,
                  label: &'static str,
                  ph: &'static str,
                  window: &mut Window,
                  cx: &mut Context<KarWorkbench>| {
            cx.new(|cx| Input::new(id, label, window, cx).with_placeholder(ph, cx))
        };

        Self {
            sub_view: AgentSpaceSubView::Board,
            board_mode: BoardPresentation::Focus4,
            search_editor,
            quick_editor,
            composer_picker_open: false,
            composer_options_open: false,
            show_templates: false,
            selected_issue_id: None,
            inspector_tab: InspectorTab::Overview,
            inspector_advanced_open: false,
            expanded_agent_id: None,
            infra_advanced_open: false,
            boot_instant: Instant::now(),
            new_issue_desc: mk(
                "space-new-desc",
                "补充说明（可选）",
                "可补充背景、受众、格式要求或参考文件…",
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
                "留言或补充指引",
                "输入讨论内容，或在推进过程中直接补充一句…",
                window,
                cx,
            ),
            sub_issue_input: mk(
                "space-sub-issue",
                "新增子步骤",
                "拆分一个可勾选的小步骤…",
                window,
                cx,
            ),
            review_feedback_input: mk(
                "space-review-note",
                "修改建议",
                "告诉团队哪里需要调整，例如：开头先给结论、数据做成对比表…",
                window,
                cx,
            ),
            skill_drawer_open: false,
            skill_source_issue_id: None,
            skill_name_input: mk(
                "space-skill-name",
                "经验名称",
                "例如：周报结论先行规范",
                window,
                cx,
            ),
            skill_desc_input: mk(
                "space-skill-desc",
                "何时自动生效",
                "例如：撰写汇报、方案或总结文档时自动遵循…",
                window,
                cx,
            ),
            skill_body_input: mk(
                "space-skill-body",
                "团队标准做法",
                "写下希望助理们以后一直遵守的要点或检查清单…",
                window,
                cx,
            ),
            squad_creator_open: false,
            squad_name_input: mk(
                "space-squad-name",
                "团队名称",
                "例如：客户方案与报价团队",
                window,
                cx,
            ),
            squad_desc_input: mk(
                "space-squad-desc",
                "擅长什么任务",
                "描述这支团队的协作分工和交付标准…",
                window,
                cx,
            ),
            squad_stage1_agent: "aster".into(),
            squad_stage2_agent: "claude".into(),
            member_name_input: mk("space-member-name", "同事姓名", "例如：林知行", window, cx),
            member_handle_input: mk("space-member-handle", "昵称或邮箱", "@lin", window, cx),
            member_invite_role: SpaceRole::Member,
            channel_creator_open: false,
            channel_kind: ChannelKind::Feishu,
            channel_name_input: mk(
                "space-ch-name",
                "群聊名称",
                "例如：产品日常协作群 / 运营汇报群",
                window,
                cx,
            ),
            channel_outbound_input: mk(
                "space-ch-out",
                "群机器人 Webhook 地址（可选）",
                "https://open.feishu.cn/open-apis/bot/v2/hook/...",
                window,
                cx,
            ),
            channel_secret_input: mk(
                "space-ch-sec",
                "安全校验密钥（可选）",
                "用于校验入站消息，留空也可直接使用",
                window,
                cx,
            ),
            channel_default_assignee: IssueAssignee::Unassigned,
            channel_auto_dispatch: true,
        }
    }
}

// ── Scenario Starters for Non-AI & Hybrid Teams ──────────────────────────────

struct ScenarioCardSpec {
    id: &'static str,
    title_zh: &'static str,
    title_en: &'static str,
    desc_zh: &'static str,
    desc_en: &'static str,
    prompt_zh: &'static str,
    prompt_en: &'static str,
    glyph: SkillCardGlyph,
    is_schedule_shortcut: bool,
}

const SCENARIO_STARTERS: [ScenarioCardSpec; 6] = [
    ScenarioCardSpec {
        id: "docs-report",
        title_zh: "写周报与项目方案",
        title_en: "Weekly report & proposal",
        desc_zh: "起草结构清晰、结论先行的汇报或行动计划",
        desc_en: "Draft structured briefs and executive-ready updates",
        prompt_zh: "帮我整理本周核心进展与下周计划，按「核心成果 / 风险与需拍板 / 下周重点」输出汇报文档",
        prompt_en: "Draft a crisp weekly progress report with Key Outcomes, Decisions Needed, and Next Week Priorities",
        glyph: SkillCardGlyph::Report,
        is_schedule_shortcut: false,
    },
    ScenarioCardSpec {
        id: "slides-data",
        title_zh: "做汇报 PPT 与表格",
        title_en: "Deck outline & data sheet",
        desc_zh: "把零散数据整理成对比表和可演示大纲",
        desc_en: "Turn raw notes into comparison tables and slide outlines",
        prompt_zh: "整理项目关键指标并设计一份 8 页汇报 PPT 大纲，每页给出主结论和建议配图/表格",
        prompt_en: "Build an 8-slide executive deck outline with key metrics, headline takeaways, and visual table layouts",
        glyph: SkillCardGlyph::Slides,
        is_schedule_shortcut: false,
    },
    ScenarioCardSpec {
        id: "deep-research",
        title_zh: "竞品调研与资料深挖",
        title_en: "Competitor & market research",
        desc_zh: "收集对比要点，提炼差异与可执行建议",
        desc_en: "Gather sources, compare options, and distill recommendations",
        prompt_zh: "做一份竞品功能与定价调研对比，列出核心优缺点差异并给出 3 条差异化建议",
        prompt_en: "Research top competitors, compare pricing and positioning in a table, and propose 3 clear differentiators",
        glyph: SkillCardGlyph::Globe,
        is_schedule_shortcut: false,
    },
    ScenarioCardSpec {
        id: "review-polish",
        title_zh: "审合同、查风险、润色文案",
        title_en: "Review, audit & polish",
        desc_zh: "逐条排查漏洞与模糊表达，给出修改建议",
        desc_en: "Spot ambiguities, risks, and sharpen tone before sending",
        prompt_zh: "帮我仔细审校当前工作区里的最新文档/文案，指出逻辑漏洞、潜在风险与更专业的改写建议",
        prompt_en: "Carefully review the latest draft in our workspace, flag risks or unclear points, and suggest crisp edits",
        glyph: SkillCardGlyph::Feather,
        is_schedule_shortcut: false,
    },
    ScenarioCardSpec {
        id: "build-review",
        title_zh: "功能开发与交叉复核",
        title_en: "Build & cross-review",
        desc_zh: "实现改动、跑通验证并由第二位助理把关",
        desc_en: "Implement changes, verify tests, and run an automated second-pair review",
        prompt_zh: "实现需求改动并补齐验证测试，完成后由审校专家复核边界条件与回归风险",
        prompt_en: "Implement the requested feature with verification tests, then hand off for automated peer review",
        glyph: SkillCardGlyph::PullRequest,
        is_schedule_shortcut: false,
    },
    ScenarioCardSpec {
        id: "routine-schedule",
        title_zh: "每周自动巡检与例行汇报",
        title_en: "Recurring routine & digest",
        desc_zh: "设定定时规则，每周自动汇总进度送到面前",
        desc_en: "Set recurring schedules so digests run automatically every week",
        prompt_zh: "",
        prompt_en: "",
        glyph: SkillCardGlyph::Chart,
        is_schedule_shortcut: true,
    },
];

// ── Shared Visual Helpers ────────────────────────────────────────────────────

fn render_priority_bars(priority: IssuePriority, s: &StudioPalette) -> Div {
    let active = priority.active_bars();
    let color = match priority {
        IssuePriority::Low => s.muted,
        IssuePriority::Medium => s.pro.amber,
        IssuePriority::High | IssuePriority::Urgent => s.pro.red,
    };
    let mut row = div().flex().items_end().gap(px(2.)).h(px(11.)).flex_none();
    for bar in 1..=3u8 {
        let h = match bar {
            1 => 4.5,
            2 => 7.5,
            _ => 10.5,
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

fn lane_accent_color(lane: FocusLane, s: &StudioPalette) -> Hsla {
    match lane {
        FocusLane::NeedsYou => s.pro.amber,
        FocusLane::Active => s.pro.accent_info,
        FocusLane::UpNext => s.muted,
        FocusLane::Delivered => s.pro.green_ink,
    }
}

fn column_dot_color(col: IssueColumn, s: &StudioPalette) -> Hsla {
    match col {
        IssueColumn::Backlog => s.muted,
        IssueColumn::Queued => s.pro.purple,
        IssueColumn::InProgress => s.pro.accent_info,
        IssueColumn::InReview => s.pro.amber,
        IssueColumn::Blocked => s.pro.red,
        IssueColumn::Done => s.pro.green_ink,
    }
}

fn scenario_accent(idx: usize, s: &StudioPalette) -> Hsla {
    match idx {
        0 => s.pro.accent_info,
        1 => s.pro.amber_ink,
        2 => s.pro.teal,
        3 => s.pro.purple,
        4 => s.pro.blue,
        _ => s.pro.green_ink,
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

fn friendly_role_label(role: SpaceRole, zh: bool) -> &'static str {
    match (role, zh) {
        (SpaceRole::Owner, true) => "空间负责人",
        (SpaceRole::Owner, false) => "Owner",
        (SpaceRole::Admin, true) => "管理员",
        (SpaceRole::Admin, false) => "Admin",
        (SpaceRole::Member, true) => "协作成员",
        (SpaceRole::Member, false) => "Member",
        (SpaceRole::Viewer, true) => "只读观察",
        (SpaceRole::Viewer, false) => "Viewer",
        (SpaceRole::Guest, true) => "外部访客",
        (SpaceRole::Guest, false) => "Guest",
    }
}

// ── State Sync, Smart Dispatch & Playbook Compounding ────────────────────────

impl KarWorkbench {
    pub(crate) fn persist_and_sync_agent_space(&mut self) {
        let _ = self.agent_space.save(&self.config.chat_dir);
        self.bridge
            .send(KarCommand::SyncAgentSpaceSnapshot(Box::new(
                self.agent_space.clone(),
            )));
    }

    pub(crate) fn submit_quick_agent_space_task(
        &mut self,
        dispatch_now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zh = self.ui_locale == UiLocale::Zh;
        let title = self
            .agent_space_ui
            .quick_editor
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if title.is_empty() {
            self.notify_warning(
                self.ui_locale
                    .pick("请先写一句想让团队完成的事", "Describe what you want the team to do"),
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
        let combined = format!("{title} {desc}");
        let (assignee, labels) = if self.agent_space_ui.new_issue_assignee == IssueAssignee::Unassigned
        {
            let rec = self.agent_space.smart_route_intent(&combined, zh);
            let tags = if rec.suggested_tag.is_empty() {
                Vec::new()
            } else {
                vec![rec.suggested_tag]
            };
            (rec.assignee, tags)
        } else {
            (self.agent_space_ui.new_issue_assignee.clone(), Vec::new())
        };

        let actor = self.agent_space.owner_name();
        let ws = self.effective_workspace_dir();
        let blockers = self
            .agent_space_ui
            .new_issue_blocker
            .into_iter()
            .collect::<Vec<_>>();
        let can_dispatch = dispatch_now
            && matches!(
                assignee,
                IssueAssignee::Agent { .. } | IssueAssignee::Squad { .. }
            );
        let issue = self.agent_space.create_issue(
            title,
            desc,
            self.agent_space_ui.new_issue_priority,
            assignee.clone(),
            self.agent_space_ui.new_issue_machine.clone(),
            self.agent_space_ui.new_issue_worktree,
            blockers,
            labels,
            &actor,
            None,
            Some(ws),
            can_dispatch,
        );

        self.agent_space_ui.quick_editor.update(cx, |ed, cx| {
            ed.set_value("", window, cx);
        });
        self.agent_space_ui.new_issue_desc.update(cx, |f, cx| {
            f.set_value("", window, cx);
        });
        self.agent_space_ui.composer_options_open = false;
        self.agent_space_ui.composer_picker_open = false;
        self.agent_space_ui.show_templates = false;
        self.agent_space_ui.new_issue_priority = IssuePriority::Medium;
        self.agent_space_ui.new_issue_worktree = false;
        self.agent_space_ui.new_issue_blocker = None;
        self.agent_space_ui.selected_issue_id = Some(issue.id);

        if can_dispatch && issue.column == IssueColumn::Queued {
            self.dispatch_agent_space_issue(issue.id, cx);
        } else {
            let who = self.agent_space.assignee_display_name(&assignee, zh);
            self.persist_and_sync_agent_space();
            self.notify_toast(
                if zh {
                    format!("已加入计划 · {}（{}）", issue.key, who)
                } else {
                    format!("Added to Up Next · {} ({who})", issue.key)
                },
                cx,
            );
            cx.notify();
        }
    }

    pub(crate) fn save_team_playbook(
        &mut self,
        title: String,
        when_to_use: String,
        body: String,
        source_issue_id: Option<Uuid>,
        apply_to_all: bool,
        cx: &mut Context<Self>,
    ) {
        let clean_title = title.trim().to_owned();
        if clean_title.is_empty() {
            self.notify_warning(
                self.ui_locale
                    .pick("请填写经验名称", "Please enter a playbook name"),
                cx,
            );
            return;
        }
        let slug = sanitize_skill_slug(&clean_title);
        let summary = truncate_chars(
            if when_to_use.trim().is_empty() {
                body.trim()
            } else {
                when_to_use.trim()
            },
            120,
        );
        self.agent_space.record_compounded_playbook(
            slug,
            clean_title.clone(),
            when_to_use.trim().to_owned(),
            summary,
            source_issue_id,
            apply_to_all,
        );
        self.persist_and_sync_agent_space();
        let ws = self.effective_workspace_dir();
        self.bridge.send(KarCommand::CompoundSkill {
            issue_id: source_issue_id,
            workspace: ws,
            name: clean_title.clone(),
            description: when_to_use,
            playbook_body: body,
        });
        self.notify_toast(
            if self.ui_locale == UiLocale::Zh {
                format!("已沉淀团队经验「{clean_title}」，后续任务将自动遵循")
            } else {
                format!("Saved team playbook \"{clean_title}\" — applied to future tasks")
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn dispatch_agent_space_issue(&mut self, issue_id: Uuid, cx: &mut Context<Self>) {
        let zh = self.ui_locale == UiLocale::Zh;
        let ws = self.effective_workspace_dir();
        let actor = self.agent_space.owner_name();
        match self
            .agent_space
            .prepare_dispatch(issue_id, &ws, &actor, SpaceRole::Owner)
        {
            Ok(plan) => {
                let key = plan.issue_key.clone();
                let (role_title, _) = friendly_agent_persona(&plan.runtime_id, zh);
                self.persist_and_sync_agent_space();
                self.bridge
                    .send(KarCommand::DispatchSpaceIssue(Box::new(plan)));
                self.notify_toast(
                    if zh {
                        format!("已交给 {role_title} 推进 · {key}")
                    } else {
                        format!("Assigned to {role_title} · {key}")
                    },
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
            self.bridge
                .send(KarCommand::DispatchSpaceIssue(Box::new(plan)));
        }
        self.persist_and_sync_agent_space();
        cx.notify();
    }

    pub(crate) fn merged_space_skills(&self) -> Vec<String> {
        let mut out = Vec::new();
        for pb in &self.agent_space.playbook_notes {
            if !out.contains(&pb.slug) {
                out.push(pb.slug.clone());
            }
        }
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

    fn render_assignee_avatar(
        &self,
        assignee: &IssueAssignee,
        side: f32,
        working: bool,
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &App,
    ) -> AnyElement {
        match assignee {
            IssueAssignee::Human { member_id } => {
                let name = self
                    .agent_space
                    .members
                    .iter()
                    .find(|m| m.id == *member_id)
                    .map(|m| m.name.as_str())
                    .unwrap_or("Me");
                pro_person_avatar(name, side, false, None, cx)
            }
            IssueAssignee::Agent { agent_id } => {
                let color = self
                    .agent_space
                    .agents
                    .iter()
                    .find(|a| a.id == *agent_id)
                    .map(|a| rgb(a.color_rgb).into())
                    .unwrap_or(s.pro.accent_info);
                pro_agent_avatar(agent_id, color, side, working, elapsed_ms, cx)
            }
            IssueAssignee::Squad { squad_id } => {
                let color = self
                    .agent_space
                    .squads
                    .iter()
                    .find(|sq| sq.id == *squad_id)
                    .map(|sq| rgb(sq.color_rgb).into())
                    .unwrap_or(s.pro.accent_info);
                let seed = self
                    .agent_space
                    .squads
                    .iter()
                    .find(|sq| sq.id == *squad_id)
                    .map(|sq| sq.leader_agent_id.as_str())
                    .unwrap_or("squad");
                pro_agent_avatar(seed, color, side, working, elapsed_ms, cx)
            }
            IssueAssignee::Unassigned => div()
                .size(px(side))
                .flex_none()
                .rounded(px((side * 0.3).clamp(4., 7.)))
                .bg(s.soft)
                .border_1()
                .border_color(s.line)
                .flex()
                .items_center()
                .justify_center()
                .child(pro_icon(ProIcon::Sparkles, side * 0.56, s.muted))
                .into_any_element(),
        }
    }

    fn friendly_assignee_label(&self, assignee: &IssueAssignee, zh: bool) -> String {
        match assignee {
            IssueAssignee::Agent { agent_id } => {
                let (role, _) = friendly_agent_persona(agent_id, zh);
                role.to_owned()
            }
            other => self.agent_space.assignee_display_name(other, zh),
        }
    }

    // ── Top-Level Unified Single-Bar macOS Screen Renderer ───────────────────

    pub(crate) fn render_agent_space_screen(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let s = StudioPalette::get(cx);
        let compact = avail_w < 920.;
        let ultra_narrow = avail_w < 680.;
        let needs_you_count = self.agent_space.focus_lane_count(FocusLane::NeedsYou);
        let running_count = self.agent_space.running_count();
        let elapsed_ms = self.agent_space_ui.boot_instant.elapsed().as_secs_f32() * 1000.;
        if running_count > 0 && self.agent_space_ui.sub_view == AgentSpaceSubView::Board {
            window.request_animation_frame();
        }

        let online_members: Vec<&SpaceMember> = self
            .agent_space
            .members
            .iter()
            .filter(|m| m.online || m.role == SpaceRole::Owner)
            .take(3)
            .collect();

        // Single unified native macOS titlebar (zero stacked double headers!)
        let left_inset =
            20. + (macos_traffic_pad(window) - 20.) * (1. - self.inline_sidebar_reveal);

        let mode_pill = Tactile::soft("space-mode-toggle", &s)
            .h(px(26.))
            .px(px(9.))
            .rounded(px(R_PILL))
            .gap(px(5.))
            .child(pro_icon(
                if self.agent_space.mode == SpaceMode::SharedTeam {
                    ProIcon::Users
                } else {
                    ProIcon::User
                },
                ICON_XS,
                if self.agent_space.mode == SpaceMode::SharedTeam {
                    s.pro.accent_info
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
            .tip(loc.pick(
                "点击在「个人空间」与「团队共享」之间一键切换",
                "Switch between Personal Studio and Shared Team Space",
            ))
            .on_press(cx, |wb, _, cx| {
                wb.agent_space.mode = match wb.agent_space.mode {
                    SpaceMode::Solo => SpaceMode::SharedTeam,
                    SpaceMode::SharedTeam => SpaceMode::Solo,
                };
                wb.persist_and_sync_agent_space();
                let msg = match wb.agent_space.mode {
                    SpaceMode::Solo => wb
                        .ui_locale
                        .pick("已切换为个人空间", "Switched to Personal Studio"),
                    SpaceMode::SharedTeam => wb.ui_locale.pick(
                        "已切换为团队共享空间，同事可扫码一起派活与拍板",
                        "Switched to Shared Team Space — colleagues can scan & collaborate",
                    ),
                };
                wb.notify_toast(msg, cx);
                cx.notify();
            });

        let sub_tabs = SelectionStrip::options(
            "agent-space-subtabs",
            loc.pick("智能体空间导航", "Agent Space navigation"),
            Group::Tabs,
            [
                (AgentSpaceSubView::Board, loc.pick("协作台", "Workspace")),
                (AgentSpaceSubView::Squads, loc.pick("协作团队", "Teams")),
                (AgentSpaceSubView::Playbooks, loc.pick("团队经验", "Playbooks")),
                (AgentSpaceSubView::TeamChannels, loc.pick("成员与连接", "People")),
            ],
            self.agent_space_ui.sub_view,
            &s,
            cx,
            |wb, view, _, cx| {
                wb.agent_space_ui.sub_view = view;
                if matches!(
                    view,
                    AgentSpaceSubView::Squads | AgentSpaceSubView::TeamChannels
                ) {
                    wb.bridge
                        .send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
                }
                cx.notify();
            },
        );

        let sharing_online = self.remote_telemetry.listen_url.is_some()
            || self.active_http_server_url.is_some();
        let invite_pill = Tactile::ghost("space-invite-qr-cta", &s)
            .h(px(28.))
            .px(px(9.))
            .rounded(px(R_PILL))
            .gap(px(6.))
            .child(
                div()
                    .size(px(6.5))
                    .rounded_full()
                    .bg(if sharing_online { s.pro.green } else { s.muted }),
            )
            .child(
                div()
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(if sharing_online {
                        loc.pick("扫码协同在线", "Live Share")
                    } else {
                        loc.pick("邀请同事", "Invite")
                    }),
            )
            .on_press(cx, |wb, _, cx| {
                wb.agent_space_ui.sub_view = AgentSpaceSubView::TeamChannels;
                wb.bridge
                    .send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
                cx.notify();
            });

        let active_schedules = self
            .schedule_registry
            .tasks
            .iter()
            .filter(|t| t.enabled)
            .count();
        let routine_btn = Tactile::ghost("space-routine-btn", &s)
            .h(px(28.))
            .px(px(8.))
            .rounded(px(R_PILL))
            .gap(px(5.))
            .child(pro_icon(ProIcon::Clock, ICON_XS, s.muted))
            .when(!compact, |d| {
                d.child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(if active_schedules > 0 {
                            format!("{} {active_schedules}", loc.pick("例行", "Routines"))
                        } else {
                            loc.pick("例行巡检", "Routines").into()
                        }),
                )
            })
            .on_press(cx, |wb, _, cx| {
                wb.toggle_settings(SettingsTab::Schedules, cx);
            });

        let mut left_group = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .when(!self.sidebar_open, |d| {
                d.child(div().size(px(CTRL_SM_H)).flex_none())
            })
            .when(!ultra_narrow, |d| {
                d.child(
                    div()
                        .text_size(s.font_size(FS_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.ink)
                        .whitespace_nowrap()
                        .child(loc.pick("智能体空间", "Agent Space")),
                )
            })
            .child(mode_pill);

        if self.agent_space.mode == SpaceMode::SharedTeam && !online_members.is_empty() && !compact
        {
            let mut stack = div().flex().items_center().gap(px(2.));
            for m in online_members {
                stack = stack.child(pro_person_avatar(
                    &m.name,
                    20.,
                    false,
                    m.online.then_some(ProPresence::Online),
                    cx,
                ));
            }
            left_group = left_group.child(stack);
        }

        if needs_you_count > 0 && !compact {
            left_group = left_group.child(
                Tactile::soft("space-needs-you-jump", &s)
                    .fills(s.pro.amber_soft, s.pro.amber_soft)
                    .h(px(22.))
                    .px(px(8.))
                    .radius(R_PILL)
                    .gap(px(5.))
                    .ink(s.pro.amber_ink, s.pro.amber_ink)
                    .child(pulse_beacon(s.pro.amber, 6., true, window, cx))
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!(
                                "{needs_you_count} {}",
                                loc.pick("待拍板", "need you")
                            )),
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.sub_view = AgentSpaceSubView::Board;
                        if let Some(first) = wb
                            .agent_space
                            .issues
                            .iter()
                            .find(|i| i.column.focus_lane() == FocusLane::NeedsYou)
                        {
                            wb.agent_space_ui.selected_issue_id = Some(first.id);
                            wb.agent_space_ui.inspector_tab = InspectorTab::Overview;
                        }
                        cx.notify();
                    }),
            );
        }

        let unified_topbar = titlebar_row(window)
            .w_full()
            .pl(px(left_inset))
            .pr(px(16.))
            .border_b_1()
            .border_color(s.line_soft)
            .justify_between()
            .gap(px(12.))
            .child(left_group)
            .child(div().flex_none().child(sub_tabs))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(routine_btn)
                    .child(invite_pill),
            );

        let (sub_key, body) = match self.agent_space_ui.sub_view {
            AgentSpaceSubView::Board => (
                "space-sub-board",
                self.render_space_board_view(avail_w, elapsed_ms, &s, window, cx),
            ),
            AgentSpaceSubView::Squads => (
                "space-sub-squads",
                self.render_space_teams_view(elapsed_ms, &s, window, cx),
            ),
            AgentSpaceSubView::Playbooks => (
                "space-sub-playbooks",
                self.render_space_playbooks_view(&s, window, cx),
            ),
            AgentSpaceSubView::TeamChannels => (
                "space-sub-people",
                self.render_space_people_connect_view(&s, window, cx),
            ),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(surface_ground(&s))
            .child(unified_topbar)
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

    // ── View 1: 协作台 (Hero Composer + Starter Gallery + Calm 4-Lane Board) ─

    fn render_space_board_view(
        &mut self,
        avail_w: f32,
        elapsed_ms: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let compact = avail_w < 920.;
        let has_selected = self
            .agent_space_ui
            .selected_issue_id
            .is_some_and(|id| self.agent_space.issues.iter().any(|i| i.id == id));

        let query = self
            .agent_space_ui
            .search_editor
            .read(cx)
            .value()
            .trim()
            .to_lowercase();

        let filtered_issues: Vec<SpaceIssue> = self
            .agent_space
            .issues
            .iter()
            .filter(|issue| {
                if query.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{} {} {} {} {}",
                    issue.key,
                    issue.title,
                    issue.description,
                    issue.labels.join(" "),
                    self.friendly_assignee_label(&issue.assignee, zh)
                )
                .to_lowercase();
                hay.contains(&query)
            })
            .cloned()
            .collect();

        let hero_composer = self.render_hero_composer(compact, s, window, cx);
        let show_starters =
            self.agent_space.issues.is_empty() || self.agent_space_ui.show_templates;
        let starter_gallery = show_starters.then(|| self.render_scenario_starters(s, cx));

        let queued_ready = self
            .agent_space
            .issues
            .iter()
            .filter(|i| {
                i.column == IssueColumn::Queued && !self.agent_space.is_blocked_by_dependencies(i)
            })
            .count();

        let presentation_strip = SelectionStrip::options(
            "space-board-layout",
            loc.pick("视图模式", "View layout"),
            Group::Choices,
            [
                (BoardPresentation::Focus4, loc.pick("聚焦看板", "Focus")),
                (BoardPresentation::Kanban6, loc.pick("全流程 6 列", "6 Columns")),
                (BoardPresentation::List, loc.pick("清单", "List")),
            ],
            self.agent_space_ui.board_mode,
            s,
            cx,
            |wb, mode, _, cx| {
                wb.agent_space_ui.board_mode = mode;
                cx.notify();
            },
        );

        let control_strip = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(presentation_strip)
                    .child(
                        Tactile::ghost("space-toggle-templates", s)
                            .h(px(28.))
                            .px(px(10.))
                            .radius(R_PILL)
                            .gap(px(5.))
                            .lit(show_starters && !self.agent_space.issues.is_empty())
                            .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.pro.accent_info))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.text)
                                    .child(loc.pick("场景模板", "Templates")),
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.agent_space_ui.show_templates =
                                    !wb.agent_space_ui.show_templates;
                                cx.notify();
                            }),
                    )
                    .when(self.agent_space.has_demo_issues(), |row| {
                        row.child(
                            text_button_sm(
                                "space-clear-demo-btn",
                                loc.pick("清空演示", "Clear demo"),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                let removed = wb.agent_space.clear_demo_issues();
                                wb.agent_space_ui.selected_issue_id = None;
                                wb.persist_and_sync_agent_space();
                                wb.notify_toast(
                                    if wb.ui_locale == UiLocale::Zh {
                                        format!("已清空 {removed} 条演示事项")
                                    } else {
                                        format!("Cleared {removed} demo items")
                                    },
                                    cx,
                                );
                                cx.notify();
                            }),
                        )
                    })
                    .when(queued_ready > 0, |row| {
                        row.child(
                            soft_button_sm(
                                "space-claim-queued-pill",
                                format!(
                                    "{} ({queued_ready})",
                                    loc.pick("启动排队任务", "Start queued")
                                ),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| wb.claim_next_agent_space_queued(cx)),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(if compact { 170. } else { 210. }))
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(R_PILL))
                    .bg(s.card.opacity(if s.dark { 0.55 } else { 0.8 }))
                    .border_1()
                    .border_color(s.line)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(pro_icon(ProIcon::Search, ICON_XS, s.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.agent_space_ui.search_editor.clone()),
                    ),
            );

        let board_surface = match self.agent_space_ui.board_mode {
            BoardPresentation::Focus4 => {
                self.render_focus_4_board(&filtered_issues, compact || has_selected, elapsed_ms, s, cx)
            }
            BoardPresentation::Kanban6 => {
                self.render_pro_6_board(&filtered_issues, elapsed_ms, s, cx)
            }
            BoardPresentation::List => self.render_list_view(&filtered_issues, elapsed_ms, s, cx),
        };

        let main_col = div()
            .id("space-workspace-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(1460.))
                    .mx_auto()
                    .px(px(if compact { 14. } else { 26. }))
                    .pt(px(18.))
                    .pb(px(32.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(hero_composer)
                    .when_some(starter_gallery, |col, gallery| col.child(gallery))
                    .when(self.agent_space.issues.is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .max_w(px(980.))
                                .mx_auto()
                                .pt(px(6.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(10.))
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(loc.pick("1. 说一句想办的事", "1. Describe a goal"))
                                        .child(pro_icon(ProIcon::ArrowRight, 11., s.faint))
                                        .child(loc.pick("2. 团队接力推进", "2. Team executes"))
                                        .child(pro_icon(ProIcon::ArrowRight, 11., s.faint))
                                        .child(loc.pick(
                                            "3. 你来拍板并沉淀经验",
                                            "3. Approve & save playbooks",
                                        )),
                                )
                                .child(
                                    soft_button_sm(
                                        "space-seed-demo-cta",
                                        loc.pick("✨ 体验 3 条演示协作案例", "Try 3 sample items"),
                                        s,
                                    )
                                    .on_press(cx, |wb, _, cx| {
                                        let zh = wb.ui_locale == UiLocale::Zh;
                                        let added = wb.agent_space.seed_friendly_demo_showcase(zh);
                                        if added > 0 {
                                            wb.persist_and_sync_agent_space();
                                            wb.notify_toast(
                                                wb.ui_locale.pick(
                                                    "已加载演示案例：可试试「认可通过」，再到「团队经验」一键沉淀规范",
                                                    "Sample items loaded — try approving a card or saving a playbook!",
                                                ),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    }),
                                ),
                        )
                    })
                    .when(!self.agent_space.issues.is_empty(), |col| {
                        col.child(control_strip).child(board_surface)
                    }),
            );

        let mut split = div()
            .size_full()
            .flex()
            .min_h_0()
            .overflow_hidden()
            .child(main_col);

        if has_selected
            && let Some(selected_id) = self.agent_space_ui.selected_issue_id
            && let Some(issue) = self
                .agent_space
                .issues
                .iter()
                .find(|i| i.id == selected_id)
                .cloned()
        {
            split = split.child(self.render_issue_inspector(&issue, elapsed_ms, s, window, cx));
        }

        split.into_any_element()
    }

    /// Apple/Kwork signature frosted-glass "交代一件事" hero composer.
    fn render_hero_composer(
        &self,
        compact: bool,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let draft_text = self.agent_space_ui.quick_editor.read(cx).value().to_string();
        let smart_rec = self.agent_space.smart_route_intent(&draft_text, zh);
        let is_auto = self.agent_space_ui.new_issue_assignee == IssueAssignee::Unassigned;
        let active_assignee = if is_auto {
            smart_rec.assignee.clone()
        } else {
            self.agent_space_ui.new_issue_assignee.clone()
        };
        let route_label = if is_auto {
            format!(
                "{} {}",
                loc.pick("自动安排：", "Auto:"),
                smart_rec.display_label
            )
        } else {
            format!(
                "{} {}",
                loc.pick("指定：", "Assigned:"),
                self.friendly_assignee_label(&active_assignee, zh)
            )
        };

        let greeting = if self.agent_space.issues.is_empty() {
            Some(
                div()
                    .w_full()
                    .pb(px(4.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick(
                                "交代一件事，让 AI 助理和同事协同推进",
                                "Describe a goal — your human & AI team handles the rest",
                            )),
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_CONTROL))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "不用懂模型和参数，直接说清想要的结果；成果做好后会送到「待我拍板」",
                                "No AI jargon needed. Say what you want done — finished work arrives in Needs You.",
                            )),
                    ),
            )
        } else {
            None
        };

        let picker_open = self.agent_space_ui.composer_picker_open;
        let options_open = self.agent_space_ui.composer_options_open;

        // Build inline assignee picker panel
        let picker_content = {
            let mut row = div().pt(px(10.)).flex().flex_wrap().items_center().gap(px(6.));
            row = row.child(
                Tactile::soft("space-pick-auto", s)
                    .h(px(28.))
                    .px(px(10.))
                    .radius(R_PILL)
                    .gap(px(5.))
                    .lit(is_auto)
                    .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.pro.accent_info))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.ink)
                            .child(loc.pick("智能自动匹配（推荐）", "Smart Auto (Recommended)")),
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.new_issue_assignee = IssueAssignee::Unassigned;
                        wb.agent_space_ui.composer_picker_open = false;
                        cx.notify();
                    }),
            );
            for sq in &self.agent_space.squads {
                let sid = sq.id;
                let active = matches!(
                    self.agent_space_ui.new_issue_assignee,
                    IssueAssignee::Squad { squad_id } if squad_id == sid
                );
                row = row.child(
                    Tactile::soft(format!("space-pick-sq-{sid}"), s)
                        .h(px(28.))
                        .px(px(10.))
                        .radius(R_PILL)
                        .gap(px(6.))
                        .lit(active)
                        .child(
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(rgb(sq.color_rgb)),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.ink)
                                .child(sq.name.clone()),
                        )
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.new_issue_assignee =
                                IssueAssignee::Squad { squad_id: sid };
                            wb.agent_space_ui.composer_picker_open = false;
                            cx.notify();
                        }),
                );
            }
            for ag in &self.agent_space.agents {
                if ag.status == AgentPoolStatus::Offline {
                    continue;
                }
                let aid = ag.id.clone();
                let (role_title, _) = friendly_agent_persona(&ag.runtime_id, zh);
                let active = matches!(
                    self.agent_space_ui.new_issue_assignee,
                    IssueAssignee::Agent { ref agent_id } if agent_id == &aid
                );
                row = row.child(
                    Tactile::soft(format!("space-pick-ag-{aid}"), s)
                        .h(px(28.))
                        .px(px(10.))
                        .radius(R_PILL)
                        .gap(px(6.))
                        .lit(active)
                        .child(pro_agent_avatar(&ag.id, rgb(ag.color_rgb).into(), 16., false, 0., cx))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.ink)
                                .child(role_title),
                        )
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.new_issue_assignee = IssueAssignee::Agent {
                                agent_id: aid.clone(),
                            };
                            wb.agent_space_ui.composer_picker_open = false;
                            cx.notify();
                        }),
                );
            }
            for m in &self.agent_space.members {
                let mid = m.id;
                let active = matches!(
                    self.agent_space_ui.new_issue_assignee,
                    IssueAssignee::Human { member_id } if member_id == mid
                );
                row = row.child(
                    Tactile::soft(format!("space-pick-hm-{mid}"), s)
                        .h(px(28.))
                        .px(px(10.))
                        .radius(R_PILL)
                        .gap(px(6.))
                        .lit(active)
                        .child(pro_person_avatar(&m.name, 16., false, None, cx))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.ink)
                                .child(m.name.clone()),
                        )
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.new_issue_assignee =
                                IssueAssignee::Human { member_id: mid };
                            wb.agent_space_ui.composer_picker_open = false;
                            cx.notify();
                        }),
                );
            }
            row.into_any_element()
        };

        // Build progressive-disclosure options panel
        let machines = self.agent_space.available_machines(&self.remote_infra);
        let options_content = {
            let mut panel = div()
                .pt(px(12.))
                .mt(px(10.))
                .border_t_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(self.agent_space_ui.new_issue_desc.clone());

            let mut meta_row = div().flex().flex_wrap().items_center().gap(px(8.));
            meta_row = meta_row.child(
                Tactile::soft("space-opt-priority", s)
                    .h(px(26.))
                    .px(px(10.))
                    .radius(R_PILL)
                    .gap(px(6.))
                    .child(render_priority_bars(self.agent_space_ui.new_issue_priority, s))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.ink)
                            .child(format!(
                                "{}：{}",
                                loc.pick("紧急度", "Priority"),
                                self.agent_space_ui.new_issue_priority.label(zh)
                            )),
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.new_issue_priority =
                            wb.agent_space_ui.new_issue_priority.next();
                        cx.notify();
                    }),
            );
            meta_row = meta_row.child(
                Tactile::soft("space-opt-worktree", s)
                    .h(px(26.))
                    .px(px(10.))
                    .radius(R_PILL)
                    .gap(px(5.))
                    .lit(self.agent_space_ui.new_issue_worktree)
                    .child(pro_icon(ProIcon::GitBranch, ICON_XS, s.muted))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.ink)
                            .child(loc.pick(
                                "独立分支安全修改（研发用）",
                                "Isolated branch copy (dev)",
                            )),
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.new_issue_worktree =
                            !wb.agent_space_ui.new_issue_worktree;
                        cx.notify();
                    }),
            );
            if machines.len() > 1 {
                for (ix, m) in machines.iter().enumerate() {
                    let m_clone = m.clone();
                    let active = self.agent_space_ui.new_issue_machine == *m;
                    meta_row = meta_row.child(
                        Tactile::soft(format!("space-opt-machine-{ix}"), s)
                            .h(px(26.))
                            .px(px(9.))
                            .radius(R_PILL)
                            .lit(active)
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.ink)
                                    .child(m.badge(zh)),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                wb.agent_space_ui.new_issue_machine = m_clone.clone();
                                cx.notify();
                            }),
                    );
                }
            }
            panel = panel.child(meta_row);
            panel.into_any_element()
        };

        let composer_box = frosted_composer(s)
            .w_full()
            .max_w(px(980.))
            .mx_auto()
            .px(px(if compact { 14. } else { 18. }))
            .py(px(13.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(30.))
                            .flex_none()
                            .rounded(px(9.))
                            .bg(s.pro.accent_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(pro_icon(ProIcon::Sparkles, 15., s.pro.accent_info)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(s.font_size(FS_READ))
                            .child(self.agent_space_ui.quick_editor.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(!compact, |row| {
                                row.child(
                                    text_button_sm(
                                        "space-hero-plan",
                                        loc.pick("先放计划", "Plan"),
                                        s,
                                    )
                                    .on_press(cx, |wb, window, cx| {
                                        wb.submit_quick_agent_space_task(false, window, cx);
                                    }),
                                )
                            })
                            .child(
                                Tactile::primary("space-hero-submit", s)
                                    .h(px(32.))
                                    .px(px(14.))
                                    .radius(R_PILL)
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(loc.pick("交给团队", "Assign")),
                                    )
                                    .child(pro_icon(ProIcon::ArrowUp, 13., s.on_primary))
                                    .on_press(cx, |wb, window, cx| {
                                        wb.submit_quick_agent_space_task(true, window, cx);
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_w_0()
                            .child(
                                Tactile::ghost("space-route-picker-trigger", s)
                                    .h(px(24.))
                                    .px(px(8.))
                                    .radius(R_PILL)
                                    .gap(px(5.))
                                    .lit(picker_open)
                                    .child(self.render_assignee_avatar(
                                        &active_assignee,
                                        15.,
                                        false,
                                        0.,
                                        s,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if is_auto {
                                                s.pro.accent_info
                                            } else {
                                                s.ink
                                            })
                                            .child(route_label),
                                    )
                                    .child(pro_icon(ProIcon::ChevronDown, 11., s.muted))
                                    .on_press(cx, |wb, _, cx| {
                                        wb.agent_space_ui.composer_picker_open =
                                            !wb.agent_space_ui.composer_picker_open;
                                        cx.notify();
                                    }),
                            )
                            .when(is_auto && !compact && !draft_text.trim().is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .truncate()
                                        .child(smart_rec.reason),
                                )
                            }),
                    )
                    .child(
                        Tactile::ghost("space-more-options-trigger", s)
                            .h(px(24.))
                            .px(px(8.))
                            .radius(R_PILL)
                            .gap(px(4.))
                            .lit(options_open)
                            .child(pro_icon(ProIcon::Sliders, 11.5, s.muted))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(loc.pick("更多要求", "More options")),
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.agent_space_ui.composer_options_open =
                                    !wb.agent_space_ui.composer_options_open;
                                cx.notify();
                            }),
                    ),
            )
            .child(pro_fold(
                "space-composer-picker-fold",
                picker_open,
                56.,
                0.,
                move || picker_content,
            ))
            .child(pro_fold(
                "space-composer-opts-fold",
                options_open,
                110.,
                0.,
                move || options_content,
            ));

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .when_some(greeting, |d, g| d.child(g))
            .child(composer_box)
    }

    /// 6 sculpted everyday scenario cards so non-technical teammates start in 1 click.
    fn render_scenario_starters(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let mut grid = div()
            .w_full()
            .max_w(px(980.))
            .mx_auto()
            .flex()
            .flex_wrap()
            .gap(px(10.));

        for (idx, spec) in SCENARIO_STARTERS.iter().enumerate() {
            let accent = scenario_accent(idx, s);
            let title = if zh { spec.title_zh } else { spec.title_en };
            let desc = if zh { spec.desc_zh } else { spec.desc_en };
            let prompt = if zh { spec.prompt_zh } else { spec.prompt_en };
            let is_sched = spec.is_schedule_shortcut;

            grid = grid.child(
                div()
                    .id(SharedString::from(format!("space-starter-{}", spec.id)))
                    .flex_1()
                    .min_w(px(270.))
                    .cursor_pointer()
                    .child(
                        frosted_card(s)
                            .p(px(13.))
                            .hover(|st| st.border_color(s.line_strong))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(spec.glyph.render_tile(34., accent))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .truncate()
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .line_height(s.line_height(LH_META))
                                            .text_color(s.muted)
                                            .truncate()
                                            .child(desc),
                                    ),
                            )
                            .child(pro_icon(ProIcon::ArrowRight, 13., s.faint)),
                    )
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        if is_sched {
                            wb.toggle_settings(SettingsTab::Schedules, cx);
                            return;
                        }
                        wb.agent_space_ui.new_issue_assignee = IssueAssignee::Unassigned;
                        wb.agent_space_ui.quick_editor.update(cx, |ed, cx| {
                            ed.set_value(prompt, window, cx);
                        });
                        let fh = wb.agent_space_ui.quick_editor.focus_handle(cx);
                        window.focus(&fh, cx);
                        wb.notify_toast(
                            wb.ui_locale.pick(
                                "已填入场景模板，可微调后按回车「交给团队」",
                                "Template ready — tweak if needed and press Enter to assign",
                            ),
                            cx,
                        );
                        cx.notify();
                    })),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .max_w(px(980.))
                    .mx_auto()
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.muted)
                            .child(loc.pick("常用协作场景 · 点一下直接开始", "Popular team workflows · click to start")),
                    )
                    .when(!self.agent_space.issues.is_empty(), |row| {
                        row.child(
                            text_button_sm("space-hide-starters", loc.pick("收起", "Hide"), s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.show_templates = false;
                                    cx.notify();
                                }),
                        )
                    }),
            )
            .child(grid)
    }

    /// Gallery-grade 4-Lane Focus Board (responsive, zero horizontal scrollbar on desktop!).
    fn render_focus_4_board(
        &self,
        issues: &[SpaceIssue],
        narrow: bool,
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let zh = self.ui_locale == UiLocale::Zh;
        let lane_bg = if s.dark {
            hsla(0., 0., 1., 0.028)
        } else {
            hsla(0., 0., 0., 0.025)
        };

        let mut board = div()
            .w_full()
            .flex()
            .when(narrow, |d| d.flex_wrap())
            .items_start()
            .gap(px(12.));

        for lane in FocusLane::ALL {
            let lane_issues: Vec<&SpaceIssue> = issues
                .iter()
                .filter(|i| i.column.focus_lane() == lane)
                .collect();
            let accent = lane_accent_color(lane, s);
            let is_attention = lane == FocusLane::NeedsYou && !lane_issues.is_empty();

            let col_header = div()
                .px(px(6.))
                .pt(px(4.))
                .pb(px(10.))
                .flex()
                .flex_col()
                .gap(px(2.))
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
                                .gap(px(7.))
                                .child(
                                    div()
                                        .size(px(7.5))
                                        .rounded_full()
                                        .bg(accent),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_attention {
                                            s.pro.amber_ink
                                        } else {
                                            s.ink
                                        })
                                        .child(lane.label(zh)),
                                ),
                        )
                        .child(
                            div()
                                .min_w(px(20.))
                                .h(px(19.))
                                .px(px(6.))
                                .rounded(px(R_PILL))
                                .bg(if is_attention {
                                    s.pro.amber_soft
                                } else {
                                    s.soft
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_TAG))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_attention {
                                    s.pro.amber_ink
                                } else {
                                    s.muted
                                })
                                .child(lane_issues.len().to_string()),
                        ),
                )
                .child(
                    div()
                        .pl(px(14.))
                        .text_size(s.font_size(FS_TAG))
                        .text_color(s.muted)
                        .truncate()
                        .child(lane.subtitle(zh)),
                );

            let mut cards = div().flex().flex_col().gap(px(8.));
            if lane_issues.is_empty() {
                cards = cards.child(
                    div()
                        .px(px(10.))
                        .py(px(18.))
                        .rounded(px(R_CARD))
                        .border_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.faint)
                        .child(lane.empty_hint(zh)),
                );
            } else {
                for issue in lane_issues {
                    cards = cards.child(self.render_focus_card(issue, lane, elapsed_ms, s, cx));
                }
            }

            board = board.child(
                div()
                    .flex_1()
                    .min_w(px(if narrow { 240. } else { 210. }))
                    .p(px(8.))
                    .rounded(px(14.))
                    .bg(if is_attention {
                        s.pro.amber_soft.opacity(if s.dark { 0.30 } else { 0.35 })
                    } else {
                        lane_bg
                    })
                    .border_1()
                    .border_color(if is_attention {
                        s.pro.amber.opacity(0.28)
                    } else {
                        s.line_soft
                    })
                    .flex()
                    .flex_col()
                    .child(col_header)
                    .child(cards),
            );
        }

        board
    }

    fn render_focus_card(
        &self,
        issue: &SpaceIssue,
        lane: FocusLane,
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let issue_id = issue.id;
        let selected = self.agent_space_ui.selected_issue_id == Some(issue_id);
        let is_running = issue.column == IssueColumn::InProgress;
        let assignee_name = self.friendly_assignee_label(&issue.assignee, zh);
        let age = localized_relative_age(Some(issue.updated_ms), now_epoch_ms(), loc);

        // Squad progress info if assigned to a multi-step team
        let stage_progress = if let IssueAssignee::Squad { squad_id } = issue.assignee {
            self.agent_space
                .squads
                .iter()
                .find(|sq| sq.id == squad_id)
                .and_then(|sq| {
                    let total = sq.stages.len().max(1);
                    let cur = issue.current_stage_idx.min(total - 1);
                    sq.stages
                        .get(cur)
                        .map(|st| (cur + 1, total, st.name.clone()))
                })
        } else {
            None
        };

        // Preview line showing real human-readable outcome or blocker
        let preview_text: Option<(String, bool)> = if issue.column == IssueColumn::Blocked {
            let blockers = self.agent_space.unresolved_blockers(issue);
            if !blockers.is_empty() {
                Some((
                    format!(
                        "{} {}",
                        loc.pick("等待前置事项完成：", "Waiting on:"),
                        blockers.join(", ")
                    ),
                    true,
                ))
            } else {
                issue
                    .last_error
                    .as_ref()
                    .map(|e| (truncate_chars(e, 72), true))
            }
        } else if let Some(ref summary) = issue.last_output_summary {
            Some((truncate_chars(summary, 78), false))
        } else if !issue.description.is_empty() {
            Some((truncate_chars(&issue.description, 72), false))
        } else {
            None
        };

        // Direct one-click action right on the card!
        let direct_action: Option<AnyElement> = match lane {
            FocusLane::NeedsYou if issue.column == IssueColumn::InReview => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Tactile::soft(format!("card-approve-{issue_id}"), s)
                            .fills(s.pro.green_soft, s.pro.green_soft)
                            .h(px(24.))
                            .px(px(9.))
                            .radius(R_PILL)
                            .gap(px(4.))
                            .ink(s.pro.green_ink, s.pro.green_ink)
                            .child(pro_icon(ProIcon::Check, 11., s.pro.green_ink))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(loc.pick("认可通过", "Approve")),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let actor = wb.agent_space.owner_name();
                                if let Ok(woken) =
                                    wb.agent_space
                                        .approve_review(issue_id, &actor, SpaceRole::Owner)
                                {
                                    wb.persist_and_sync_agent_space();
                                    for wid in woken {
                                        wb.dispatch_agent_space_issue(wid, cx);
                                    }
                                    wb.notify_toast(
                                        wb.ui_locale.pick(
                                            "已认可通过！可随时把好做法存为团队经验",
                                            "Approved! Save this pattern to Team Playbooks anytime",
                                        ),
                                        cx,
                                    );
                                    cx.notify();
                                }
                            }),
                    )
                    .child(
                        Tactile::ghost(format!("card-revise-{issue_id}"), s)
                            .h(px(24.))
                            .px(px(7.))
                            .radius(R_PILL)
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick("提意见", "Revise")),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                wb.agent_space_ui.selected_issue_id = Some(issue_id);
                                wb.agent_space_ui.inspector_tab = InspectorTab::Overview;
                                cx.notify();
                            }),
                    )
                    .into_any_element(),
            ),
            FocusLane::NeedsYou => Some(
                soft_button_sm(
                    format!("card-retry-{issue_id}"),
                    loc.pick("重试", "Retry"),
                    s,
                )
                .h(px(24.))
                .px(px(9.))
                .on_press(cx, move |wb, _, cx| {
                    wb.dispatch_agent_space_issue(issue_id, cx);
                })
                .into_any_element(),
            ),
            FocusLane::UpNext => Some(
                Tactile::soft(format!("card-start-{issue_id}"), s)
                    .h(px(24.))
                    .px(px(9.))
                    .radius(R_PILL)
                    .gap(px(4.))
                    .child(pro_icon(ProIcon::Play, 10., s.ink))
                    .child(
                        div()
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(loc.pick("开始推进", "Start")),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        // Auto-assign if unassigned before dispatching
                        if wb
                            .agent_space
                            .issues
                            .iter()
                            .find(|i| i.id == issue_id)
                            .is_some_and(|i| i.assignee == IssueAssignee::Unassigned)
                        {
                            let title = wb
                                .agent_space
                                .issues
                                .iter()
                                .find(|i| i.id == issue_id)
                                .map(|i| i.title.clone())
                                .unwrap_or_default();
                            let rec = wb
                                .agent_space
                                .smart_route_intent(&title, wb.ui_locale == UiLocale::Zh);
                            let actor = wb.agent_space.owner_name();
                            let _ = wb.agent_space.assign_issue(
                                issue_id,
                                rec.assignee,
                                &actor,
                                SpaceRole::Owner,
                            );
                        }
                        wb.dispatch_agent_space_issue(issue_id, cx);
                    })
                    .into_any_element(),
            ),
            FocusLane::Delivered => {
                if issue.compounded_skill_slug.is_some() {
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.pro.green_ink)
                            .child(pro_icon(ProIcon::Check, 11., s.pro.green_ink))
                            .child(loc.pick("已存经验", "Saved"))
                            .into_any_element(),
                    )
                } else {
                    let issue_snapshot = issue.clone();
                    Some(
                        Tactile::ghost(format!("card-save-pb-{issue_id}"), s)
                            .h(px(24.))
                            .px(px(8.))
                            .radius(R_PILL)
                            .gap(px(4.))
                            .child(pro_icon(ProIcon::Sparkles, 11., s.pro.accent_info))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.pro.accent_info)
                                    .child(loc.pick("存为经验", "Save playbook")),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let (title, desc, body) = draft_skill_from_issue(&issue_snapshot);
                                let friendly_title = if wb.ui_locale == UiLocale::Zh {
                                    format!("{} · 标准做法", truncate_chars(&issue_snapshot.title, 18))
                                } else {
                                    title
                                };
                                wb.save_team_playbook(
                                    friendly_title,
                                    desc,
                                    body,
                                    Some(issue_id),
                                    true,
                                    cx,
                                );
                            })
                            .into_any_element(),
                    )
                }
            }
            FocusLane::Active => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(if is_running {
                        s.pro.accent_info
                    } else {
                        s.muted
                    })
                    .child(if is_running {
                        loc.pick("推进中…", "Working…")
                    } else {
                        loc.pick("排队中", "Queued")
                    })
                    .into_any_element(),
            ),
        };

        let mut card = frosted_card(s)
            .p(px(13.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(selected, |c| c.border_color(s.pro.accent_info))
            .when(!selected && lane == FocusLane::NeedsYou, |c| {
                c.border_color(s.pro.amber.opacity(0.45))
            })
            .hover(|st| st.border_color(s.line_strong))
            // Title Row
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(9.))
                    .child(
                        div().pt(px(1.)).child(self.render_assignee_avatar(
                            &issue.assignee,
                            20.,
                            is_running,
                            elapsed_ms,
                            s,
                            cx,
                        )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(s.font_size(FS_CONTROL))
                            .line_height(s.line_height(19.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(issue.title.clone()),
                    )
                    .when(
                        matches!(issue.priority, IssuePriority::High | IssuePriority::Urgent),
                        |row| row.child(div().pt(px(3.)).child(render_priority_bars(issue.priority, s))),
                    ),
            );

        // Optional Stage Progress Bar when actively executing in a multi-step Team
        if lane == FocusLane::Active
            && let Some((step, total, stage_name)) = stage_progress
        {
            let ratio = (step as f32 / total as f32).clamp(0.15, 1.0);
            card = card.child(
                div()
                    .pl(px(29.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(stage_name)
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .child(format!("{step}/{total}")),
                            ),
                    )
                    .child(pro_spring_bar(
                        format!("card-stage-bar-{issue_id}"),
                        ratio,
                        3.5,
                        2.,
                        s.line_soft,
                        s.pro.accent_info,
                    )),
            );
        } else if let Some((preview, is_warn)) = preview_text {
            card = card.child(
                div()
                    .pl(px(29.))
                    .text_size(s.font_size(FS_META))
                    .line_height(s.line_height(LH_META))
                    .text_color(if is_warn { s.pro.red_ink } else { s.muted })
                    .child(preview),
            );
        }

        // Clean Footer Row: Assignee + Age on left, 1 contextual direct action on right
        card = card.child(
            div()
                .pl(px(29.))
                .pt(px(2.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(s.font_size(FS_TAG))
                        .text_color(s.faint)
                        .child(div().truncate().child(assignee_name))
                        .child("·")
                        .child(div().flex_none().child(age)),
                )
                .when_some(direct_action, |row, act| row.child(act)),
        );

        div()
            .id(SharedString::from(format!("space-focus-card-{issue_id}")))
            .cursor_pointer()
            .child(card)
            .on_click(cx.listener(move |wb, _, _, cx| {
                wb.agent_space_ui.selected_issue_id = Some(issue_id);
                cx.notify();
            }))
    }

    /// Power-User 6-Column Kanban Board (same elevated frosted aesthetic).
    fn render_pro_6_board(
        &self,
        issues: &[SpaceIssue],
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let zh = self.ui_locale == UiLocale::Zh;
        let lane_bg = if s.dark {
            hsla(0., 0., 1., 0.026)
        } else {
            hsla(0., 0., 0., 0.022)
        };
        let mut board = div()
            .id("space-pro-6-scroll")
            .w_full()
            .overflow_x_scroll()
            .pb(px(8.))
            .flex()
            .items_start()
            .gap(px(10.));

        for col in IssueColumn::ALL {
            let col_issues: Vec<&SpaceIssue> =
                issues.iter().filter(|i| i.column == col).collect();
            let mut col_el = div()
                .w(px(268.))
                .flex_none()
                .p(px(8.))
                .rounded(px(14.))
                .bg(lane_bg)
                .border_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .px(px(6.))
                        .py(px(4.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(
                                    div()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(column_dot_color(col, s)),
                                )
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
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.muted)
                                .child(col_issues.len().to_string()),
                        ),
                );
            for issue in col_issues {
                col_el = col_el.child(self.render_focus_card(
                    issue,
                    col.focus_lane(),
                    elapsed_ms,
                    s,
                    cx,
                ));
            }
            board = board.child(col_el);
        }

        div().w_full().child(board)
    }

    /// Clean Serene List View grouped by the 4 human lanes.
    fn render_list_view(
        &self,
        issues: &[SpaceIssue],
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let mut container = div().w_full().flex().flex_col().gap(px(16.));

        for lane in FocusLane::ALL {
            let lane_issues: Vec<&SpaceIssue> = issues
                .iter()
                .filter(|i| i.column.focus_lane() == lane)
                .collect();
            if lane_issues.is_empty() {
                continue;
            }
            let mut group = frosted_card(s).overflow_hidden().flex().flex_col();
            group = group.child(
                div()
                    .px(px(14.))
                    .py(px(9.))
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
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(lane_accent_color(lane, s)),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(lane.label(zh)),
                            ),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(lane_issues.len().to_string()),
                    ),
            );
            for (ix, issue) in lane_issues.iter().enumerate() {
                let issue_id = issue.id;
                let selected = self.agent_space_ui.selected_issue_id == Some(issue_id);
                let is_running = issue.column == IssueColumn::InProgress;
                group = group.child(
                    div()
                        .id(SharedString::from(format!("space-list-row-{issue_id}")))
                        .px(px(14.))
                        .py(px(10.))
                        .when(ix > 0, |d| d.border_t_1().border_color(s.line_soft))
                        .when(selected, |d| d.bg(s.pro.accent_soft.opacity(0.4)))
                        .hover(|st| st.bg(s.hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(self.render_assignee_avatar(
                            &issue.assignee,
                            20.,
                            is_running,
                            elapsed_ms,
                            s,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .truncate()
                                .child(issue.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(self.friendly_assignee_label(&issue.assignee, zh)),
                        )
                        .child(
                            div()
                                .font_family(mono_font(cx))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(issue.key.clone()),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(localized_relative_age(
                                    Some(issue.updated_ms),
                                    now_epoch_ms(),
                                    loc,
                                )),
                        )
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            wb.agent_space_ui.selected_issue_id = Some(issue_id);
                            cx.notify();
                        })),
                );
            }
            container = container.child(group);
        }

        container
    }

    // ── Slide-Over Frosted Inspector Drawer (3 Clean Tabs + Progressive Disclosure) ──

    fn render_issue_inspector(
        &self,
        issue: &SpaceIssue,
        elapsed_ms: f32,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let issue_id = issue.id;
        let is_running = issue.column == IssueColumn::InProgress;

        let tabs = SelectionStrip::options(
            "space-inspector-tabs",
            loc.pick("详情页签", "Detail tabs"),
            Group::Tabs,
            [
                (InspectorTab::Overview, loc.pick("概览与拍板", "Overview")),
                (InspectorTab::Discussion, loc.pick("团队讨论", "Discuss")),
                (InspectorTab::Timeline, loc.pick("过程轨迹", "History")),
            ],
            self.agent_space_ui.inspector_tab,
            s,
            cx,
            |wb, tab, _, cx| {
                wb.agent_space_ui.inspector_tab = tab;
                cx.notify();
            },
        );

        let header = div()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(12.))
            .border_b_1()
            .border_color(s.line_soft)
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
                            .child(pro_badge(
                                issue.column.focus_lane().label(zh),
                                column_tone(issue.column),
                                true,
                                cx,
                            ))
                            .child(
                                div()
                                    .font_family(mono_font(cx))
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.faint)
                                    .child(issue.key.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when_some(issue.linked_chat_id, |row, cid| {
                                row.child(
                                    Tactile::ghost("insp-open-chat", s)
                                        .h(px(26.))
                                        .px(px(8.))
                                        .radius(R_PILL)
                                        .gap(px(4.))
                                        .child(pro_icon(ProIcon::ExternalArrow, 11.5, s.muted))
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.muted)
                                                .child(loc.pick("看完整对话", "Open thread")),
                                        )
                                        .on_press(cx, move |wb, win, cx| {
                                            wb.open_chat(cid, win, cx);
                                        }),
                                )
                            })
                            .child(
                                icon_button_sm(
                                    "insp-close",
                                    ProIcon::Close,
                                    loc.pick("关闭", "Close"),
                                    s,
                                )
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.selected_issue_id = None;
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(s.font_size(FS_SECTION))
                    .line_height(s.line_height(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink)
                    .child(issue.title.clone()),
            )
            .when(!issue.description.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .line_height(s.line_height(18.))
                        .text_color(s.muted)
                        .child(issue.description.clone()),
                )
            })
            .child(tabs);

        let body: AnyElement = match self.agent_space_ui.inspector_tab {
            InspectorTab::Overview => {
                let mut col = div().flex().flex_col().gap(px(14.));

                // 1. Human Decision / Outcome Card
                if issue.column == IssueColumn::InReview
                    || issue.column == IssueColumn::Done
                    || issue.last_output_summary.is_some()
                {
                    let is_pending = issue.column == IssueColumn::InReview;
                    let issue_for_pb = issue.clone();
                    let mut decision_box = div()
                        .p(px(14.))
                        .rounded(px(R_CARD))
                        .bg(if is_pending {
                            s.pro.amber_soft.opacity(if s.dark { 0.45 } else { 0.65 })
                        } else {
                            s.pro.green_soft.opacity(if s.dark { 0.32 } else { 0.55 })
                        })
                        .border_1()
                        .border_color(if is_pending {
                            s.pro.amber.opacity(0.45)
                        } else {
                            s.pro.green_ink.opacity(0.28)
                        })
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
                                        .text_size(s.font_size(FS_CONTROL))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_pending {
                                            s.pro.amber_ink
                                        } else {
                                            s.pro.green_ink
                                        })
                                        .child(if is_pending {
                                            loc.pick("成果已就绪，等你拍板", "Ready for your decision")
                                        } else {
                                            loc.pick("交付成果摘要", "Delivered outcome")
                                        }),
                                ),
                        );

                    if let Some(ref summary) = issue.last_output_summary {
                        decision_box = decision_box.child(
                            div()
                                .p(px(10.))
                                .rounded(px(R_CTRL))
                                .bg(s.card.opacity(0.85))
                                .text_size(s.font_size(FS_META))
                                .line_height(s.line_height(18.))
                                .text_color(s.ink)
                                .child(truncate_chars(summary, 520)),
                        );
                    }

                    if is_pending {
                        decision_box = decision_box
                            .child(self.agent_space_ui.review_feedback_input.clone())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        primary_button_sm(
                                            "insp-approve",
                                            loc.pick("认可通过", "Approve"),
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            let actor = wb.agent_space.owner_name();
                                            match wb.agent_space.approve_review(
                                                issue_id,
                                                &actor,
                                                SpaceRole::Owner,
                                            ) {
                                                Ok(woken) => {
                                                    wb.persist_and_sync_agent_space();
                                                    for wid in woken {
                                                        wb.dispatch_agent_space_issue(wid, cx);
                                                    }
                                                    wb.notify_toast(
                                                        wb.ui_locale.pick(
                                                            "已通过验收！",
                                                            "Approved and marked delivered!",
                                                        ),
                                                        cx,
                                                    );
                                                    cx.notify();
                                                }
                                                Err(e) => wb.notify_warning(e.to_string(), cx),
                                            }
                                        }),
                                    )
                                    .child(
                                        soft_button_sm(
                                            "insp-revise",
                                            loc.pick("按意见修改", "Request revision"),
                                            s,
                                        )
                                        .on_press(cx, move |wb, window, cx| {
                                            let fb = wb
                                                .agent_space_ui
                                                .review_feedback_input
                                                .read(cx)
                                                .value(cx)
                                                .to_string();
                                            let actor = wb.agent_space.owner_name();
                                            match wb.agent_space.request_changes(
                                                issue_id,
                                                &actor,
                                                SpaceRole::Owner,
                                                fb,
                                            ) {
                                                Ok(()) => {
                                                    wb.agent_space_ui
                                                        .review_feedback_input
                                                        .update(cx, |f, cx| {
                                                            f.set_value("", window, cx)
                                                        });
                                                    wb.dispatch_agent_space_issue(issue_id, cx);
                                                }
                                                Err(e) => wb.notify_warning(e.to_string(), cx),
                                            }
                                        }),
                                    ),
                            );
                    } else if issue.compounded_skill_slug.is_none() {
                        decision_box = decision_box.child(
                            soft_button_sm(
                                "insp-save-playbook",
                                loc.pick("✨ 把这次好做法存为团队经验", "Save as Team Playbook"),
                                s,
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let (title, desc, body) = draft_skill_from_issue(&issue_for_pb);
                                let friendly = if wb.ui_locale == UiLocale::Zh {
                                    format!("{} · 标准做法", truncate_chars(&issue_for_pb.title, 18))
                                } else {
                                    title
                                };
                                wb.save_team_playbook(
                                    friendly,
                                    desc,
                                    body,
                                    Some(issue_id),
                                    true,
                                    cx,
                                );
                            }),
                        );
                    }
                    col = col.child(decision_box);
                } else if matches!(issue.column, IssueColumn::Backlog | IssueColumn::Blocked) {
                    col = col.child(
                        primary_button("insp-start-now", loc.pick("立即交给团队推进", "Start now"), s)
                            .on_press(cx, move |wb, _, cx| {
                                wb.dispatch_agent_space_issue(issue_id, cx);
                            }),
                    );
                }

                // 2. Visual Multi-Step Progress (if assigned to a Team)
                if let IssueAssignee::Squad { squad_id } = issue.assignee
                    && let Some(sq) = self.agent_space.squads.iter().find(|sq| sq.id == squad_id)
                {
                    let mut steps_row = div().flex().flex_wrap().items_center().gap(px(6.));
                    for (idx, stage) in sq.stages.iter().enumerate() {
                        let done = issue.column == IssueColumn::Done
                            || issue.column == IssueColumn::InReview
                            || idx < issue.current_stage_idx;
                        let current = !done && idx == issue.current_stage_idx;
                        if idx > 0 {
                            steps_row =
                                steps_row.child(pro_icon(ProIcon::ArrowRight, 11., s.faint));
                        }
                        steps_row = steps_row.child(
                            div()
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(R_PILL))
                                .bg(if done {
                                    s.pro.green_soft
                                } else if current {
                                    s.pro.accent_soft
                                } else {
                                    s.soft
                                })
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(s.font_size(FS_TAG))
                                .font_weight(if current {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if done {
                                    s.pro.green_ink
                                } else if current {
                                    s.pro.accent_info
                                } else {
                                    s.muted
                                })
                                .child(format!("{}. {}", idx + 1, stage.name)),
                        );
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.muted)
                                    .child(format!("{} · {}", loc.pick("协作工序", "Workflow"), sq.name)),
                            )
                            .child(steps_row),
                    );
                }

                // 3. Assignee Quick Switcher (Plain language)
                let mut assignees = div().flex().flex_wrap().gap(px(6.));
                for sq in &self.agent_space.squads {
                    let sid = sq.id;
                    let active = matches!(
                        issue.assignee,
                        IssueAssignee::Squad { squad_id } if squad_id == sid
                    );
                    assignees = assignees.child(
                        Tactile::soft(format!("insp-asg-sq-{sid}"), s)
                            .h(px(26.))
                            .px(px(9.))
                            .radius(R_PILL)
                            .gap(px(5.))
                            .lit(active)
                            .child(div().size(px(6.5)).rounded_full().bg(rgb(sq.color_rgb)))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.ink)
                                    .child(sq.name.clone()),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let actor = wb.agent_space.owner_name();
                                let _ = wb.agent_space.assign_issue(
                                    issue_id,
                                    IssueAssignee::Squad { squad_id: sid },
                                    &actor,
                                    SpaceRole::Owner,
                                );
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }),
                    );
                }
                for ag in &self.agent_space.agents {
                    if ag.status == AgentPoolStatus::Offline {
                        continue;
                    }
                    let aid = ag.id.clone();
                    let (role_title, _) = friendly_agent_persona(&ag.runtime_id, zh);
                    let active = matches!(
                        issue.assignee,
                        IssueAssignee::Agent { ref agent_id } if agent_id == &aid
                    );
                    assignees = assignees.child(
                        Tactile::soft(format!("insp-asg-ag-{aid}"), s)
                            .h(px(26.))
                            .px(px(9.))
                            .radius(R_PILL)
                            .gap(px(5.))
                            .lit(active)
                            .child(pro_agent_avatar(&ag.id, rgb(ag.color_rgb).into(), 14., false, 0., cx))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.ink)
                                    .child(role_title),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let actor = wb.agent_space.owner_name();
                                let _ = wb.agent_space.assign_issue(
                                    issue_id,
                                    IssueAssignee::Agent {
                                        agent_id: aid.clone(),
                                    },
                                    &actor,
                                    SpaceRole::Owner,
                                );
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }),
                    );
                }
                for m in &self.agent_space.members {
                    let mid = m.id;
                    let active = matches!(
                        issue.assignee,
                        IssueAssignee::Human { member_id } if member_id == mid
                    );
                    assignees = assignees.child(
                        Tactile::soft(format!("insp-asg-hm-{mid}"), s)
                            .h(px(26.))
                            .px(px(9.))
                            .radius(R_PILL)
                            .gap(px(5.))
                            .lit(active)
                            .child(pro_person_avatar(&m.name, 14., false, None, cx))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.ink)
                                    .child(m.name.clone()),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let actor = wb.agent_space.owner_name();
                                let _ = wb.agent_space.assign_issue(
                                    issue_id,
                                    IssueAssignee::Human { member_id: mid },
                                    &actor,
                                    SpaceRole::Owner,
                                );
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.muted)
                                .child(loc.pick("负责团队或成员", "Assigned to")),
                        )
                        .child(assignees),
                );

                // 4. Checklist (Sub-steps)
                let mut checklist = div().flex().flex_col().gap(px(6.));
                for sub in &issue.sub_issues {
                    let sub_id = sub.id;
                    let done = sub.done;
                    checklist = checklist.child(
                        Tactile::ghost(format!("insp-sub-{sub_id}"), s)
                            .px(px(6.))
                            .py(px(5.))
                            .radius(R_SM)
                            .gap(px(8.))
                            .child(
                                div()
                                    .size(px(15.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(if done { s.pro.green_ink } else { s.line_strong })
                                    .bg(if done { s.pro.green_soft } else { transparent_black() })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(done, |d| d.child(pro_icon(ProIcon::Check, 10., s.pro.green_ink))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(if done { s.muted } else { s.ink })
                                    .child(sub.title.clone()),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let _ = wb.agent_space.toggle_sub_issue(issue_id, sub_id);
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }),
                    );
                }
                checklist = checklist.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().child(self.agent_space_ui.sub_issue_input.clone()))
                        .child(
                            soft_button_sm("insp-sub-add", loc.pick("添加", "Add"), s).on_press(
                                cx,
                                move |wb, window, cx| {
                                    let txt = wb
                                        .agent_space_ui
                                        .sub_issue_input
                                        .read(cx)
                                        .value(cx)
                                        .to_string();
                                    if wb.agent_space.add_sub_issue(issue_id, txt).is_ok() {
                                        wb.agent_space_ui
                                            .sub_issue_input
                                            .update(cx, |f, cx| f.set_value("", window, cx));
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }
                                },
                            ),
                        ),
                );
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.muted)
                                .child(loc.pick("拆解子步骤", "Checklist")),
                        )
                        .child(checklist),
                );

                // 5. Progressive Disclosure: Advanced Engineering & Workflow Controls
                let adv_open = self.agent_space_ui.inspector_advanced_open;
                let machines = self.agent_space.available_machines(&self.remote_infra);
                let other_issues: Vec<(Uuid, String, String)> = self
                    .agent_space
                    .issues
                    .iter()
                    .filter(|o| o.id != issue_id)
                    .take(5)
                    .map(|o| (o.id, o.key.clone(), o.title.clone()))
                    .collect();

                let adv_body = {
                    let mut adv = div()
                        .pt(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(10.));

                    // Exact 6-column state switcher
                    let mut states = div().flex().flex_wrap().gap(px(5.));
                    for col_opt in IssueColumn::ALL {
                        let active = issue.column == col_opt;
                        states = states.child(
                            Tactile::soft(format!("insp-col-{col_opt:?}"), s)
                                .h(px(24.))
                                .px(px(8.))
                                .radius(R_PILL)
                                .lit(active)
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.ink)
                                        .child(col_opt.label(zh)),
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    let actor = wb.agent_space.owner_name();
                                    if let Ok(woken) =
                                        wb.agent_space.move_issue(issue_id, col_opt, &actor)
                                    {
                                        wb.persist_and_sync_agent_space();
                                        for wid in woken {
                                            wb.dispatch_agent_space_issue(wid, cx);
                                        }
                                        cx.notify();
                                    }
                                }),
                        );
                    }
                    adv = adv.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick("精确状态流转", "Exact stage")),
                            )
                            .child(states),
                    );

                    // Worktree & Machine Target
                    let mut dev_row = div().flex().flex_wrap().gap(px(6.));
                    dev_row = dev_row.child(
                        Tactile::soft("insp-toggle-wt", s)
                            .h(px(24.))
                            .px(px(8.))
                            .radius(R_PILL)
                            .lit(issue.worktree_isolation)
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.ink)
                                    .child(loc.pick("Git Worktree 隔离", "Worktree isolation")),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                if let Some(it) =
                                    wb.agent_space.issues.iter_mut().find(|i| i.id == issue_id)
                                {
                                    it.worktree_isolation = !it.worktree_isolation;
                                    wb.persist_and_sync_agent_space();
                                    cx.notify();
                                }
                            }),
                    );
                    for (ix, m) in machines.iter().enumerate() {
                        let m_clone = m.clone();
                        let active = issue.target_machine == *m;
                        dev_row = dev_row.child(
                            Tactile::soft(format!("insp-mach-{ix}"), s)
                                .h(px(24.))
                                .px(px(8.))
                                .radius(R_PILL)
                                .lit(active)
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.ink)
                                        .child(m.badge(zh)),
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    if let Some(it) =
                                        wb.agent_space.issues.iter_mut().find(|i| i.id == issue_id)
                                    {
                                        it.target_machine = m_clone.clone();
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }
                                }),
                        );
                    }
                    adv = adv.child(dev_row);

                    // Dependencies
                    if !other_issues.is_empty() {
                        let mut deps = div().flex().flex_wrap().gap(px(5.));
                        for (oid, okey, otitle) in other_issues {
                            let active = issue.blocked_by.contains(&oid);
                            deps = deps.child(
                                Tactile::soft(format!("insp-dep-{oid}"), s)
                                    .h(px(24.))
                                    .px(px(8.))
                                    .radius(R_PILL)
                                    .lit(active)
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.ink)
                                            .child(format!(
                                                "{okey} {}",
                                                truncate_chars(&otitle, 12)
                                            )),
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        let actor = wb.agent_space.owner_name();
                                        let _ = wb
                                            .agent_space
                                            .toggle_dependency(issue_id, oid, &actor);
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }),
                            );
                        }
                        adv = adv.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(loc.pick("前置依赖（完成后自动唤醒）", "Blocked by")),
                                )
                                .child(deps),
                        );
                    }

                    // Stats & Delete
                    adv = adv.child(
                        div()
                            .pt(px(4.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.faint)
                                    .child(format!(
                                        "{} · {} {}",
                                        format_compact_tokens(issue.tokens_used),
                                        issue.revision_count,
                                        loc.pick("次修改", "revisions")
                                    )),
                            )
                            .child(
                                danger_button_sm("insp-delete-issue", loc.pick("删除事项", "Delete"), s)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.agent_space.issues.retain(|i| i.id != issue_id);
                                        wb.agent_space.reconcile_active_counts();
                                        wb.agent_space_ui.selected_issue_id = None;
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }),
                            ),
                    );
                    adv.into_any_element()
                };

                col = col.child(
                    div()
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(s.line_soft)
                        .flex()
                        .flex_col()
                        .child(
                            Tactile::ghost("insp-toggle-adv", s)
                                .h(px(28.))
                                .px(px(6.))
                                .radius(R_SM)
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(loc.pick("高级与工程选项", "Advanced & dev options")),
                                )
                                .child(pro_icon(
                                    if adv_open {
                                        ProIcon::ChevronUp
                                    } else {
                                        ProIcon::ChevronDown
                                    },
                                    12.,
                                    s.muted,
                                ))
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.inspector_advanced_open =
                                        !wb.agent_space_ui.inspector_advanced_open;
                                    cx.notify();
                                }),
                        )
                        .child(pro_fold("insp-adv-fold", adv_open, 180., 0., move || adv_body)),
                );

                col.into_any_element()
            }
            InspectorTab::Discussion => {
                let mut col = div().flex().flex_col().gap(px(10.));
                if issue.comments.is_empty() {
                    col = col.child(
                        div()
                            .py(px(24.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(6.))
                            .child(pro_icon(ProIcon::Thread, 20., s.faint))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(loc.pick(
                                        "在这里留言讨论，任务推进中可直接插话补充要求",
                                        "Discuss with teammates or send a live mid-run note",
                                    )),
                            ),
                    );
                } else {
                    for c in &issue.comments {
                        col = col.child(
                            div()
                                .p(px(11.))
                                .rounded(px(R_CARD))
                                .bg(if c.is_agent {
                                    s.soft.opacity(0.75)
                                } else {
                                    s.card
                                })
                                .border_1()
                                .border_color(s.line_soft)
                                .flex()
                                .flex_col()
                                .gap(px(5.))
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
                                                .child(if c.is_agent {
                                                    pro_agent_avatar(
                                                        &c.author,
                                                        s.pro.accent_info,
                                                        16.,
                                                        false,
                                                        elapsed_ms,
                                                        cx,
                                                    )
                                                } else {
                                                    pro_person_avatar(&c.author, 16., false, None, cx)
                                                })
                                                .child(
                                                    div()
                                                        .text_size(s.font_size(FS_META))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(s.ink)
                                                        .child(c.author.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.faint)
                                                .child(localized_relative_age(
                                                    Some(c.created_ms),
                                                    now_epoch_ms(),
                                                    loc,
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .line_height(s.line_height(18.))
                                        .text_color(s.text)
                                        .child(c.body.clone()),
                                ),
                        );
                    }
                }
                let linked_cid = issue.linked_chat_id;
                col = col.child(
                    div()
                        .pt(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(self.agent_space_ui.comment_input.clone())
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .child(
                                    primary_button_sm(
                                        "insp-send-comment",
                                        if is_running {
                                            loc.pick("发送并补充给进行中的助理", "Send live note")
                                        } else {
                                            loc.pick("发布留言", "Post note")
                                        },
                                        s,
                                    )
                                    .on_press(cx, move |wb, window, cx| {
                                        let body = wb
                                            .agent_space_ui
                                            .comment_input
                                            .read(cx)
                                            .value(cx)
                                            .to_string();
                                        let actor = wb.agent_space.owner_name();
                                        if wb
                                            .agent_space
                                            .add_comment(issue_id, &actor, false, body.clone())
                                            .is_ok()
                                        {
                                            if is_running && let Some(cid) = linked_cid {
                                                wb.bridge.send(KarCommand::SteerSpaceIssue {
                                                    chat_id: cid,
                                                    text: body,
                                                });
                                            }
                                            wb.agent_space_ui
                                                .comment_input
                                                .update(cx, |f, cx| f.set_value("", window, cx));
                                            wb.persist_and_sync_agent_space();
                                            cx.notify();
                                        }
                                    }),
                                ),
                        ),
                );
                col.into_any_element()
            }
            InspectorTab::Timeline => {
                let mut col = div().flex().flex_col().gap(px(10.));
                for act in issue.activity.iter().rev() {
                    col = col.child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .child(
                                div()
                                    .mt(px(5.))
                                    .size(px(6.5))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(s.pro.accent_info.opacity(0.65)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.ink)
                                            .child(act.summary.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(format!(
                                                "{} · {}",
                                                act.actor,
                                                localized_relative_age(
                                                    Some(act.created_ms),
                                                    now_epoch_ms(),
                                                    loc,
                                                )
                                            )),
                                    ),
                            ),
                    );
                }
                col.into_any_element()
            }
        };

        div()
            .w(px(410.))
            .flex_none()
            .h_full()
            .p(px(12.))
            .pl_0()
            .child(
                frosted_panel(s)
                    .size_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(
                        div()
                            .id("space-inspector-body-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(px(18.))
                            .child(body),
                    ),
            )
    }

    // ── View 2: 协作团队 (Visual Multi-Step Workflows + Friendly AI Assistants) ─

    fn render_space_teams_view(
        &self,
        elapsed_ms: f32,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let creator_open = self.agent_space_ui.squad_creator_open;
        let missing_starters = self.agent_space.squads.len() < 3;

        let creator_body = {
            let mut agent_picks_1 = div().flex().flex_wrap().gap(px(6.));
            let mut agent_picks_2 = div().flex().flex_wrap().gap(px(6.));
            for ag in &self.agent_space.agents {
                let id1 = ag.id.clone();
                let id2 = ag.id.clone();
                let (role_title, _) = friendly_agent_persona(&ag.runtime_id, zh);
                agent_picks_1 = agent_picks_1.child(
                    Tactile::soft(format!("sq-s1-{id1}"), s)
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_PILL)
                        .lit(self.agent_space_ui.squad_stage1_agent == id1)
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.ink)
                                .child(role_title),
                        )
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.squad_stage1_agent = id1.clone();
                            cx.notify();
                        }),
                );
                agent_picks_2 = agent_picks_2.child(
                    Tactile::soft(format!("sq-s2-{id2}"), s)
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_PILL)
                        .lit(self.agent_space_ui.squad_stage2_agent == id2)
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.ink)
                                .child(role_title),
                        )
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.squad_stage2_agent = id2.clone();
                            cx.notify();
                        }),
                );
            }
            frosted_card(s)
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
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(loc.pick("第 1 棒 · 起草与执行", "Step 1 · Draft & execute")),
                        )
                        .child(agent_picks_1),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(loc.pick("第 2 棒 · 审校与把关", "Step 2 · Review & refine")),
                        )
                        .child(agent_picks_2),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            text_button_sm("sq-create-cancel", loc.pick("取消", "Cancel"), s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.squad_creator_open = false;
                                    cx.notify();
                                }),
                        )
                        .child(
                            primary_button_sm("sq-create-save", loc.pick("创建协作团队", "Create team"), s)
                                .on_press(cx, |wb, window, cx| {
                                    let name = wb
                                        .agent_space_ui
                                        .squad_name_input
                                        .read(cx)
                                        .value(cx)
                                        .trim()
                                        .to_owned();
                                    let desc = wb
                                        .agent_space_ui
                                        .squad_desc_input
                                        .read(cx)
                                        .value(cx)
                                        .trim()
                                        .to_owned();
                                    if name.is_empty() {
                                        wb.notify_warning(
                                            wb.ui_locale.pick("请输入团队名称", "Enter a team name"),
                                            cx,
                                        );
                                        return;
                                    }
                                    let s1 = wb.agent_space_ui.squad_stage1_agent.clone();
                                    let s2 = wb.agent_space_ui.squad_stage2_agent.clone();
                                    let owner_ids: Vec<Uuid> = wb
                                        .agent_space
                                        .members
                                        .iter()
                                        .filter(|m| m.role == SpaceRole::Owner)
                                        .map(|m| m.id)
                                        .collect();
                                    wb.agent_space.squads.push(AgentSquad {
                                        id: Uuid::new_v4(),
                                        name: name.clone(),
                                        description: if desc.is_empty() {
                                            "自动完成初稿与二次审校后交给人工拍板。".into()
                                        } else {
                                            desc
                                        },
                                        leader_agent_id: s1.clone(),
                                        stages: vec![
                                            SquadStage {
                                                name: "起草执行".into(),
                                                agent_id: s1,
                                                instruction: "理解任务目标并完成第一版高质量产出。".into(),
                                                require_review_gate: false,
                                            },
                                            SquadStage {
                                                name: "审校把关".into(),
                                                agent_id: s2,
                                                instruction: "核查逻辑、细节与格式，优化并总结关键结论供拍板。".into(),
                                                require_review_gate: true,
                                            },
                                        ],
                                        human_reviewer_ids: owner_ids,
                                        bound_skills: Vec::new(),
                                        color_rgb: 0x0070d6,
                                        total_handoffs: 0,
                                    });
                                    wb.agent_space_ui
                                        .squad_name_input
                                        .update(cx, |f, cx| f.set_value("", window, cx));
                                    wb.agent_space_ui
                                        .squad_desc_input
                                        .update(cx, |f, cx| f.set_value("", window, cx));
                                    wb.agent_space_ui.squad_creator_open = false;
                                    wb.persist_and_sync_agent_space();
                                    wb.notify_toast(format!("已创建协作团队「{name}」"), cx);
                                    cx.notify();
                                }),
                        ),
                )
                .into_any_element()
        };

        // Visual Multi-Step Team Cards
        let mut teams_grid = div().w_full().flex().flex_col().gap(px(12.));
        for sq in &self.agent_space.squads {
            let sid = sq.id;
            let accent: Hsla = rgb(sq.color_rgb).into();
            let mut pipeline = div().flex().flex_wrap().items_center().gap(px(8.));
            for (idx, st) in sq.stages.iter().enumerate() {
                let (role_title, _) = friendly_agent_persona(&st.agent_id, zh);
                if idx > 0 {
                    pipeline = pipeline.child(pro_icon(ProIcon::ArrowRight, 13., s.faint));
                }
                pipeline = pipeline.child(
                    div()
                        .px(px(11.))
                        .py(px(8.))
                        .rounded(px(10.))
                        .bg(s.soft.opacity(0.75))
                        .border_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(pro_agent_avatar(&st.agent_id, accent, 20., false, elapsed_ms, cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(format!("{}. {}", idx + 1, st.name)),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(role_title),
                                ),
                        ),
                );
            }
            pipeline = pipeline
                .child(pro_icon(ProIcon::ArrowRight, 13., s.faint))
                .child(
                    div()
                        .px(px(11.))
                        .py(px(8.))
                        .rounded(px(10.))
                        .bg(s.pro.amber_soft.opacity(0.65))
                        .border_1()
                        .border_color(s.pro.amber.opacity(0.3))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(pro_icon(ProIcon::Check, 13., s.pro.amber_ink))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.pro.amber_ink)
                                .child(loc.pick("你来拍板", "Your sign-off")),
                        ),
                );

            teams_grid = teams_grid.child(
                frosted_card(s)
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(div().size(px(9.)).rounded_full().bg(accent))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_SECTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(s.ink)
                                                    .child(sq.name.clone()),
                                            )
                                            .when(sq.total_handoffs > 0, |row| {
                                                row.child(pro_badge(
                                                    format!(
                                                        "{} {}",
                                                        sq.total_handoffs,
                                                        loc.pick("次自动交接", "handoffs")
                                                    ),
                                                    ProTone::Neutral,
                                                    false,
                                                    cx,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .line_height(s.line_height(18.))
                                            .text_color(s.muted)
                                            .child(sq.description.clone()),
                                    ),
                            )
                            .child(
                                primary_button_sm(
                                    format!("team-use-{sid}"),
                                    loc.pick("让这支团队接活", "Assign to team"),
                                    s,
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    wb.agent_space_ui.new_issue_assignee =
                                        IssueAssignee::Squad { squad_id: sid };
                                    wb.agent_space_ui.sub_view = AgentSpaceSubView::Board;
                                    wb.notify_toast(
                                        wb.ui_locale.pick(
                                            "已选好协作团队，直接输入想办的事即可",
                                            "Team selected — type your request in Workspace",
                                        ),
                                        cx,
                                    );
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(pipeline),
            );
        }

        // Section 2: Friendly AI Assistants Roster (Upgraded Agent Office!)
        let machines = self.agent_space.available_machines(&self.remote_infra);
        let skills = self.merged_space_skills();
        let mut assistants_grid = div().w_full().flex().flex_wrap().gap(px(12.));

        for ag in &self.agent_space.agents {
            let aid = ag.id.clone();
            let (role_title, tagline) = friendly_agent_persona(&ag.runtime_id, zh);
            let accent: Hsla = rgb(ag.color_rgb).into();
            let is_busy = ag.status == AgentPoolStatus::Busy;
            let is_online = ag.status != AgentPoolStatus::Offline;
            let expanded = self.agent_space_ui.expanded_agent_id.as_deref() == Some(&aid);
            let load_ratio = if ag.max_concurrent == 0 {
                0.
            } else {
                (ag.active_runs as f32 / ag.max_concurrent as f32).clamp(0., 1.)
            };

            let tuning_body = {
                let aid_dec = aid.clone();
                let aid_inc = aid.clone();
                let aid_scope = aid.clone();
                let mut box_el = div()
                    .pt(px(10.))
                    .mt(px(8.))
                    .border_t_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.muted)
                                            .child(loc.pick("同时处理上限", "Concurrency")),
                                    )
                                    .child(
                                        soft_button_sm(format!("ag-dec-{aid_dec}"), "−", s)
                                            .h(px(22.))
                                            .px(px(7.))
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(a) = wb
                                                    .agent_space
                                                    .agents
                                                    .iter_mut()
                                                    .find(|a| a.id == aid_dec)
                                                {
                                                    a.max_concurrent =
                                                        a.max_concurrent.saturating_sub(1).max(1);
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .font_features(tnum_features())
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.ink)
                                            .child(format!("{}", ag.max_concurrent)),
                                    )
                                    .child(
                                        soft_button_sm(format!("ag-inc-{aid_inc}"), "+", s)
                                            .h(px(22.))
                                            .px(px(7.))
                                            .on_press(cx, move |wb, _, cx| {
                                                if let Some(a) = wb
                                                    .agent_space
                                                    .agents
                                                    .iter_mut()
                                                    .find(|a| a.id == aid_inc)
                                                {
                                                    a.max_concurrent = (a.max_concurrent + 1).min(8);
                                                    wb.persist_and_sync_agent_space();
                                                    cx.notify();
                                                }
                                            }),
                                    ),
                            )
                            .when(self.agent_space.mode == SpaceMode::SharedTeam, |row| {
                                row.child(
                                    soft_button_sm(
                                        format!("ag-scope-{aid_scope}"),
                                        format!(
                                            "{}：{}",
                                            loc.pick("权限", "Access"),
                                            ag.access_scope.label(zh)
                                        ),
                                        s,
                                    )
                                    .h(px(24.))
                                    .on_press(cx, move |wb, _, cx| {
                                        if let Some(a) = wb
                                            .agent_space
                                            .agents
                                            .iter_mut()
                                            .find(|a| a.id == aid_scope)
                                        {
                                            a.access_scope = a.access_scope.next();
                                            wb.persist_and_sync_agent_space();
                                            cx.notify();
                                        }
                                    }),
                                )
                            }),
                    );

                if machines.len() > 1 {
                    let mut m_row = div().flex().flex_wrap().gap(px(5.));
                    for (ix, m) in machines.iter().enumerate() {
                        let m_clone = m.clone();
                        let aid_m = aid.clone();
                        m_row = m_row.child(
                            Tactile::soft(format!("ag-mach-{aid_m}-{ix}"), s)
                                .h(px(22.))
                                .px(px(8.))
                                .radius(R_PILL)
                                .lit(ag.machine == *m)
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.ink)
                                        .child(m.badge(zh)),
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    if let Some(a) = wb
                                        .agent_space
                                        .agents
                                        .iter_mut()
                                        .find(|a| a.id == aid_m)
                                    {
                                        a.machine = m_clone.clone();
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }
                                }),
                        );
                    }
                    box_el = box_el.child(m_row);
                }

                if !skills.is_empty() {
                    let mut sk_row = div().flex().flex_wrap().gap(px(5.));
                    for sk in skills.iter().take(6) {
                        let sk_name = sk.clone();
                        let aid_sk = aid.clone();
                        let bound = ag.bound_skills.contains(sk);
                        let label = self
                            .agent_space
                            .playbook_notes
                            .iter()
                            .find(|p| p.slug == *sk)
                            .map(|p| p.title.clone())
                            .unwrap_or_else(|| sk.clone());
                        sk_row = sk_row.child(
                            Tactile::soft(format!("ag-sk-{aid_sk}-{sk_name}"), s)
                                .h(px(22.))
                                .px(px(8.))
                                .radius(R_PILL)
                                .lit(bound)
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.ink)
                                        .child(label),
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    if let Some(a) = wb
                                        .agent_space
                                        .agents
                                        .iter_mut()
                                        .find(|a| a.id == aid_sk)
                                    {
                                        if let Some(pos) =
                                            a.bound_skills.iter().position(|x| x == &sk_name)
                                        {
                                            a.bound_skills.remove(pos);
                                        } else {
                                            a.bound_skills.push(sk_name.clone());
                                        }
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }
                                }),
                        );
                    }
                    box_el = box_el.child(sk_row);
                }
                box_el.into_any_element()
            };

            let aid_toggle = aid.clone();
            let aid_pick = aid.clone();
            assistants_grid = assistants_grid.child(
                frosted_card(s)
                    .flex_1()
                    .min_w(px(320.))
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(11.))
                                    .child(pro_agent_avatar(
                                        &ag.id,
                                        accent,
                                        34.,
                                        is_busy,
                                        elapsed_ms,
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
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(s.ink)
                                                            .child(role_title),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded(px(R_XS))
                                                            .bg(s.soft)
                                                            .text_size(s.font_size(FS_TAG))
                                                            .text_color(s.muted)
                                                            .child(ag.display_name.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_META))
                                                    .text_color(s.muted)
                                                    .child(tagline),
                                            ),
                                    ),
                            )
                            .child(pro_progress_ring(
                                ag.success_rate(),
                                30.,
                                3.,
                                if is_online { s.pro.green_ink } else { s.muted },
                                s.line_strong,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .size(px(6.5))
                                            .rounded_full()
                                            .bg(if is_busy {
                                                s.pro.accent_info
                                            } else if is_online {
                                                s.pro.green
                                            } else {
                                                s.muted
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.muted)
                                            .child(format!(
                                                "{} · {}/{}",
                                                ag.status.label(zh),
                                                ag.active_runs,
                                                ag.max_concurrent
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(is_online, |row| {
                                        row.child(
                                            text_button_sm(
                                                format!("ag-assign-{aid_pick}"),
                                                loc.pick("给 TA 派活", "Assign"),
                                                s,
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                wb.agent_space_ui.new_issue_assignee =
                                                    IssueAssignee::Agent {
                                                        agent_id: aid_pick.clone(),
                                                    };
                                                wb.agent_space_ui.sub_view =
                                                    AgentSpaceSubView::Board;
                                                cx.notify();
                                            }),
                                        )
                                    })
                                    .child(
                                        Tactile::ghost(format!("ag-tune-{aid_toggle}"), s)
                                            .h(px(24.))
                                            .px(px(8.))
                                            .radius(R_PILL)
                                            .lit(expanded)
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(s.muted)
                                                    .child(loc.pick("高级配置", "Tune")),
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                if wb.agent_space_ui.expanded_agent_id.as_deref()
                                                    == Some(&aid_toggle)
                                                {
                                                    wb.agent_space_ui.expanded_agent_id = None;
                                                } else {
                                                    wb.agent_space_ui.expanded_agent_id =
                                                        Some(aid_toggle.clone());
                                                }
                                                cx.notify();
                                            }),
                                    ),
                            ),
                    )
                    .child(pro_spring_bar(
                        format!("ag-load-{aid}"),
                        load_ratio,
                        3.,
                        1.5,
                        s.line_soft,
                        accent,
                    ))
                    .child(pro_fold(
                        format!("ag-tune-fold-{aid}"),
                        expanded,
                        120.,
                        0.,
                        move || tuning_body,
                    )),
            );
        }

        div()
            .id("space-teams-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(1120.))
                    .mx_auto()
                    .px(px(26.))
                    .py(px(22.))
                    .flex()
                    .flex_col()
                    .gap(px(24.))
                    // Section 1: Multi-Step Collaboration Teams
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TITLE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(loc.pick("多角色协作团队", "Collaboration Teams")),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .text_color(s.muted)
                                            .child(loc.pick(
                                                "把事交给一支团队：助理们会自动接力起草、复核，再把成品送到你面前拍板",
                                                "Hand a goal to a team — assistants automatically draft, review, and deliver for sign-off",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .when(missing_starters, |row| {
                                        row.child(
                                            soft_button_sm(
                                                "space-install-starter-teams",
                                                loc.pick("导入推荐团队", "Add starter teams"),
                                                s,
                                            )
                                            .on_press(cx, |wb, _, cx| {
                                                let added = wb.agent_space.install_starter_teams();
                                                wb.persist_and_sync_agent_space();
                                                wb.notify_toast(
                                                    format!("已补充 {added} 支常用协作团队"),
                                                    cx,
                                                );
                                                cx.notify();
                                            }),
                                        )
                                    })
                                    .child(
                                        primary_button_sm(
                                            "space-new-squad-btn",
                                            loc.pick("新建协作团队", "New team"),
                                            s,
                                        )
                                        .on_press(cx, |wb, _, cx| {
                                            wb.agent_space_ui.squad_creator_open =
                                                !wb.agent_space_ui.squad_creator_open;
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    )
                    .child(pro_fold(
                        "space-squad-creator-fold",
                        creator_open,
                        280.,
                        0.,
                        move || creator_body,
                    ))
                    .child(teams_grid)
                    // Section 2: AI Assistants Roster
                    .child(
                        div()
                            .pt(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_SECTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(loc.pick("AI 协作助理们", "AI Assistants")),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(loc.pick(
                                                "每位助理都有清晰专长；需要调并发、权限或远端主机时可点开「高级配置」",
                                                "Each assistant has a clear strength; expand Tune for concurrency, RBAC, or remote hosts",
                                            )),
                                    ),
                            )
                            .child(assistants_grid),
                    ),
            )
            .into_any_element()
    }

    // ── View 3: 团队经验 (Continuous Optimization Center & SOP Playbooks) ────

    fn render_space_playbooks_view(
        &self,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let pulse = self.agent_space.optimization_pulse(zh);
        let pct = (pulse.first_pass_rate * 100.).round() as u32;
        let drawer_open = self.agent_space_ui.skill_drawer_open;

        // 1. Quality Pulse Hero Card
        let pulse_card = frosted_card(s)
            .p(px(20.))
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .relative()
                            .size(px(62.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(pro_progress_ring(
                                pulse.first_pass_rate,
                                62.,
                                5.,
                                s.pro.green_ink,
                                s.line_strong,
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(format!("{pct}%")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick("团队持续进化 · 一次通过率", "Continuous Improvement · First-Pass Quality")),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .text_color(s.muted)
                                    .child(loc.pick(
                                        "把每一次修改意见和好做法存成团队经验，下次所有助理都会自动照做，越用越懂你们",
                                        "Turn revision notes and great deliveries into permanent team habits — every assistant learns automatically",
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_METRIC))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(pulse.delivered_count.to_string()),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick("已交付事项", "Delivered")),
                            ),
                    )
                    .child(div().w(px(1.)).h(px(28.)).bg(s.line_soft))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_METRIC))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.pro.accent_info)
                                    .child(pulse.playbooks_count.to_string()),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick("已沉淀经验", "Playbooks")),
                            ),
                    )
                    .child(
                        primary_button_sm(
                            "pb-new-btn",
                            loc.pick("新建团队经验", "New playbook"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.agent_space_ui.skill_source_issue_id = None;
                            wb.agent_space_ui.skill_drawer_open =
                                !wb.agent_space_ui.skill_drawer_open;
                            cx.notify();
                        }),
                    ),
            );

        // 2. Inline Playbook Editor Drawer
        let drawer_body = frosted_card(s)
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(s.font_size(FS_CONTROL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink)
                    .child(loc.pick(
                        "写一条团队约定（自动写入共享经验库，全员生效）",
                        "Write a team standard (automatically applied to all AI teammates)",
                    )),
            )
            .child(self.agent_space_ui.skill_name_input.clone())
            .child(self.agent_space_ui.skill_desc_input.clone())
            .child(self.agent_space_ui.skill_body_input.clone())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        text_button_sm("pb-drawer-cancel", loc.pick("取消", "Cancel"), s)
                            .on_press(cx, |wb, _, cx| {
                                wb.agent_space_ui.skill_drawer_open = false;
                                cx.notify();
                            }),
                    )
                    .child(
                        primary_button_sm(
                            "pb-drawer-save",
                            loc.pick("保存并让全员生效", "Save for whole team"),
                            s,
                        )
                        .on_press(cx, |wb, window, cx| {
                            let title = wb
                                .agent_space_ui
                                .skill_name_input
                                .read(cx)
                                .value(cx)
                                .to_string();
                            let when = wb
                                .agent_space_ui
                                .skill_desc_input
                                .read(cx)
                                .value(cx)
                                .to_string();
                            let body = wb
                                .agent_space_ui
                                .skill_body_input
                                .read(cx)
                                .value(cx)
                                .to_string();
                            let src = wb.agent_space_ui.skill_source_issue_id.take();
                            wb.save_team_playbook(title, when, body, src, true, cx);
                            wb.agent_space_ui
                                .skill_name_input
                                .update(cx, |f, cx| f.set_value("", window, cx));
                            wb.agent_space_ui
                                .skill_desc_input
                                .update(cx, |f, cx| f.set_value("", window, cx));
                            wb.agent_space_ui
                                .skill_body_input
                                .update(cx, |f, cx| f.set_value("", window, cx));
                            wb.agent_space_ui.skill_drawer_open = false;
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element();

        // 3. Auto-Detected Continuous Improvement Suggestions
        let suggestions_section = (!pulse.suggestions.is_empty()).then(|| {
            let mut list = div().flex().flex_col().gap(px(10.));
            for sugg in pulse.suggestions {
                let is_rev = sugg.kind == OptimizationSuggestionKind::FromRevision;
                let s_quick = sugg.clone();
                let s_edit = sugg.clone();
                list = list.child(
                    frosted_card(s)
                        .p(px(15.))
                        .border_color(if is_rev {
                            s.pro.amber.opacity(0.38)
                        } else {
                            s.pro.green_ink.opacity(0.32)
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(260.))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .child(pro_badge(
                                            if is_rev {
                                                loc.pick("来自修改反馈", "From revision")
                                            } else {
                                                loc.pick("优质交付", "Great delivery")
                                            },
                                            if is_rev { ProTone::Amber } else { ProTone::Green },
                                            true,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_CONTROL))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(s.ink)
                                                .child(sugg.headline),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(format!("“{}”", sugg.lesson_preview)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    text_button_sm(
                                        format!("sugg-edit-{}", sugg.issue_id),
                                        loc.pick("编辑", "Edit"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, window, cx| {
                                        wb.agent_space_ui.skill_source_issue_id =
                                            Some(s_edit.issue_id);
                                        wb.agent_space_ui.skill_name_input.update(cx, |f, cx| {
                                            f.set_value(s_edit.draft_title.clone(), window, cx);
                                        });
                                        wb.agent_space_ui.skill_desc_input.update(cx, |f, cx| {
                                            f.set_value(s_edit.draft_when.clone(), window, cx);
                                        });
                                        wb.agent_space_ui.skill_body_input.update(cx, |f, cx| {
                                            f.set_value(s_edit.draft_body.clone(), window, cx);
                                        });
                                        wb.agent_space_ui.skill_drawer_open = true;
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    primary_button_sm(
                                        format!("sugg-apply-{}", sugg.issue_id),
                                        loc.pick("✨ 全员一键学会", "Teach whole team"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.save_team_playbook(
                                            s_quick.draft_title.clone(),
                                            s_quick.draft_when.clone(),
                                            s_quick.draft_body.clone(),
                                            Some(s_quick.issue_id),
                                            true,
                                            cx,
                                        );
                                    }),
                                ),
                        ),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(s.font_size(FS_SECTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.ink)
                        .child(loc.pick("发现可优化的团队经验", "Detected Improvement Opportunities")),
                )
                .child(list)
        });

        // 4. Active Team Playbooks Gallery
        let mut active_grid = div().w_full().flex().flex_wrap().gap(px(12.));
        for pb in &self.agent_space.playbook_notes {
            let slug = pb.slug.clone();
            let glyph = SkillCardGlyph::from_name(&pb.title);
            let applied = pb.apply_to_all;
            active_grid = active_grid.child(
                frosted_card(s)
                    .flex_1()
                    .min_w(px(300.))
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(glyph.render_tile(32., s.pro.accent_info))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_UI))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(s.ink)
                                                    .child(pb.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(s.muted)
                                                    .child(if pb.when_to_use.is_empty() {
                                                        pb.summary.clone()
                                                    } else {
                                                        pb.when_to_use.clone()
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                Tactile::soft(format!("pb-toggle-all-{slug}"), s)
                                    .h(px(24.))
                                    .px(px(9.))
                                    .radius(R_PILL)
                                    .lit(applied)
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(if applied {
                                                s.pro.green_ink
                                            } else {
                                                s.muted
                                            })
                                            .child(if applied {
                                                loc.pick("全员生效中", "Auto-applied")
                                            } else {
                                                loc.pick("按需绑定", "Manual")
                                            }),
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        if let Some(rec) = wb
                                            .agent_space
                                            .playbook_notes
                                            .iter_mut()
                                            .find(|p| p.slug == slug)
                                        {
                                            rec.apply_to_all = !rec.apply_to_all;
                                            wb.persist_and_sync_agent_space();
                                            cx.notify();
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .child(format!(
                                        "{} {} {}",
                                        loc.pick("已自动助力", "Applied"),
                                        pb.usage_count,
                                        loc.pick("次任务", "times")
                                    )),
                            )
                            .when_some(pb.source_issue_key.clone(), |row, k| {
                                row.child(format!("{} {k}", loc.pick("源自", "From")))
                            }),
                    ),
            );
        }

        // 5. Curated 1-Click Starter Team Standards
        let mut starters_grid = div().w_full().flex().flex_wrap().gap(px(12.));
        for (idx, (title, when, body)) in starter_team_playbooks(zh).into_iter().enumerate() {
            let slug = sanitize_skill_slug(title);
            let enabled = self
                .agent_space
                .playbook_notes
                .iter()
                .any(|p| p.slug == slug)
                || self.agent_space.compounded_skills.contains(&slug);
            let accent = scenario_accent(idx, s);
            starters_grid = starters_grid.child(
                frosted_card(s)
                    .flex_1()
                    .min_w(px(270.))
                    .p(px(15.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(SkillCardGlyph::from_name(title).render_tile(30., accent))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .line_height(s.line_height(LH_META))
                            .text_color(s.muted)
                            .child(when),
                    )
                    .child(
                        div().flex().justify_end().child(if enabled {
                            pro_badge(loc.pick("已启用", "Active"), ProTone::Green, true, cx)
                                .into_any_element()
                        } else {
                            soft_button_sm(
                                format!("pb-starter-adopt-{idx}"),
                                loc.pick("一键启用", "Adopt standard"),
                                s,
                            )
                            .on_press(cx, move |wb, _, cx| {
                                wb.save_team_playbook(
                                    title.to_owned(),
                                    when.to_owned(),
                                    body.to_owned(),
                                    None,
                                    true,
                                    cx,
                                );
                            })
                            .into_any_element()
                        }),
                    ),
            );
        }

        div()
            .id("space-playbooks-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(1120.))
                    .mx_auto()
                    .px(px(26.))
                    .py(px(22.))
                    .flex()
                    .flex_col()
                    .gap(px(22.))
                    .child(pulse_card)
                    .child(pro_fold(
                        "space-pb-drawer-fold",
                        drawer_open,
                        240.,
                        0.,
                        move || drawer_body,
                    ))
                    .when_some(suggestions_section, |col, sec| col.child(sec))
                    .when(!self.agent_space.playbook_notes.is_empty(), |col| {
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_SECTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(s.ink)
                                        .child(loc.pick("已沉淀的团队经验", "Active Team Playbooks")),
                                )
                                .child(active_grid),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_SECTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(loc.pick("推荐团队规范 · 一键启用", "Recommended Team Standards")),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(loc.pick(
                                                "启用后立即生效，团队成员无需反复在对话里强调格式与习惯",
                                                "Enable once and every assistant follows these standards automatically",
                                            )),
                                    ),
                            )
                            .child(starters_grid),
                    ),
            )
            .into_any_element()
    }

    // ── View 4: 成员与连接 (1-Click QR Invite + Roster + Friendly IM Bots) ───

    fn render_space_people_connect_view(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let now_ms = now_epoch_ms();
        let listen_url = self
            .remote_telemetry
            .lan_url
            .clone()
            .or_else(|| self.remote_telemetry.listen_url.clone())
            .or_else(|| self.active_http_server_url.clone());
        let active_ticket = self
            .remote_telemetry
            .active_ticket
            .clone()
            .filter(|t| now_ms < t.expires_ms);
        if active_ticket.is_some() {
            window.request_animation_frame();
        }

        // 1. Hero 1-Click QR Invite Card for Non-AI Colleagues!
        let invite_hero = {
            let mut left = div()
                .flex_1()
                .min_w(px(280.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(loc.pick("扫一扫，拉同事一起协作", "Invite Colleagues via QR")),
                        )
                        .child(pro_badge(
                            if listen_url.is_some() {
                                loc.pick("协同已开启", "Online")
                            } else {
                                loc.pick("未开启", "Offline")
                            },
                            if listen_url.is_some() {
                                ProTone::Green
                            } else {
                                ProTone::Neutral
                            },
                            true,
                            cx,
                        )),
                )
                .child(
                    div()
                        .text_size(s.font_size(FS_CONTROL))
                        .line_height(s.line_height(LH_UI))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "同事用手机或电脑浏览器扫码，无需安装任何软件，就能在同一个空间里交代任务、看进度、帮拍板。",
                            "Colleagues scan with their phone or open the link in any browser — no install needed to assign work, track progress, and approve deliverables.",
                        )),
                );

            if let Some(ref url) = listen_url {
                let remote_url = format!("{}/remote", url.trim_end_matches('/'));
                let remote_url_copy = remote_url.clone();
                if let Some(ref ticket) = active_ticket {
                    let secs = ticket.remaining_seconds(now_ms);
                    let spaced_code = format!(
                        "{} {}",
                        &ticket.code[..3.min(ticket.code.len())],
                        &ticket.code[3.min(ticket.code.len())..]
                    );
                    left = left.child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(
                                div()
                                    .px(px(14.))
                                    .py(px(7.))
                                    .rounded(px(R_CTRL))
                                    .bg(s.soft)
                                    .border_1()
                                    .border_color(s.line_strong)
                                    .font_family(mono_font(cx))
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(spaced_code),
                            )
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(format!(
                                        "{secs}s {}",
                                        loc.pick("后过期", "left")
                                    )),
                            ),
                    );
                }
                left = left.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            primary_button_sm(
                                "people-gen-code",
                                loc.pick("刷新邀请码", "New invite code"),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.agent_space.mode = SpaceMode::SharedTeam;
                                wb.persist_and_sync_agent_space();
                                wb.start_sharing_and_issue_code(cx);
                            }),
                        )
                        .child(
                            soft_button_sm(
                                "people-copy-url",
                                loc.pick("复制协作链接", "Copy invite link"),
                                s,
                            )
                            .on_press(cx, move |wb, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    remote_url_copy.clone(),
                                ));
                                wb.notify_toast(
                                    wb.ui_locale
                                        .pick("已复制协作链接，发给同事即可打开", "Invite link copied"),
                                    cx,
                                );
                            }),
                        ),
                );
            } else {
                left = left.child(
                    div().pt(px(4.)).child(
                        primary_button(
                            "people-start-share",
                            loc.pick("一键开启扫码协同", "Enable QR team sharing"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.agent_space.mode = SpaceMode::SharedTeam;
                            wb.prefs.lan_listen_enabled = true;
                            wb.save_prefs();
                            wb.persist_and_sync_agent_space();
                            wb.start_sharing_and_issue_code(cx);
                            cx.notify();
                        }),
                    ),
                );
            }

            let right_qr = listen_url.as_ref().map(|url| {
                let payload = match &active_ticket {
                    Some(t) => format!("{}/remote?code={}", url.trim_end_matches('/'), t.code),
                    None => format!("{}/remote", url.trim_end_matches('/')),
                };
                div()
                    .p(px(12.))
                    .rounded(px(14.))
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(s.line_strong)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(render_qr_canvas(
                        &payload,
                        136.,
                        rgb(0x18181b).into(),
                        rgb(0xffffff).into(),
                    ))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(0x52525b))
                            .child(loc.pick("微信 / 相机扫码加入", "Scan with phone camera")),
                    )
            });

            frosted_card(s)
                .p(px(20.))
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(20.))
                .child(left)
                .when_some(right_qr, |card, qr| card.child(qr))
        };

        // 2. Team Members Roster
        let mut members_card = frosted_card(s)
            .p(px(18.))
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
                            .text_size(s.font_size(FS_SECTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(format!(
                                "{} ({})",
                                loc.pick("团队成员", "Team Members"),
                                self.agent_space.members.len()
                            )),
                    ),
            );

        for m in &self.agent_space.members {
            let mid = m.id;
            let is_owner = m.role == SpaceRole::Owner;
            members_card = members_card.child(
                div()
                    .py(px(6.))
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
                                30.,
                                false,
                                m.online.then_some(ProPresence::Online),
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(m.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.muted)
                                            .child(m.handle.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(if is_owner {
                                pro_badge(friendly_role_label(m.role, zh), ProTone::Blue, false, cx)
                                    .into_any_element()
                            } else {
                                soft_button_sm(
                                    format!("mem-role-{mid}"),
                                    friendly_role_label(m.role, zh),
                                    s,
                                )
                                .h(px(24.))
                                .on_press(cx, move |wb, _, cx| {
                                    if let Some(mem) =
                                        wb.agent_space.members.iter_mut().find(|x| x.id == mid)
                                    {
                                        mem.role = match mem.role {
                                            SpaceRole::Admin => SpaceRole::Member,
                                            SpaceRole::Member => SpaceRole::Viewer,
                                            SpaceRole::Viewer => SpaceRole::Guest,
                                            _ => SpaceRole::Admin,
                                        };
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }
                                })
                                .into_any_element()
                            })
                            .when(!is_owner, |row| {
                                row.child(
                                    icon_button_sm(
                                        format!("mem-del-{mid}"),
                                        ProIcon::Trash,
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

        members_card = members_card.child(
            div()
                .pt(px(10.))
                .border_t_1()
                .border_color(s.line_soft)
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w(px(160.)).child(self.agent_space_ui.member_name_input.clone()))
                .child(div().flex_1().min_w(px(140.)).child(self.agent_space_ui.member_handle_input.clone()))
                .child(
                    soft_button_sm(
                        "mem-invite-role-cycle",
                        friendly_role_label(self.agent_space_ui.member_invite_role, zh),
                        s,
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.member_invite_role =
                            match wb.agent_space_ui.member_invite_role {
                                SpaceRole::Member => SpaceRole::Admin,
                                SpaceRole::Admin => SpaceRole::Viewer,
                                SpaceRole::Viewer => SpaceRole::Guest,
                                _ => SpaceRole::Member,
                            };
                        cx.notify();
                    }),
                )
                .child(
                    primary_button_sm("mem-add-btn", loc.pick("添加成员", "Add member"), s)
                        .on_press(cx, |wb, window, cx| {
                            let name = wb
                                .agent_space_ui
                                .member_name_input
                                .read(cx)
                                .value(cx)
                                .trim()
                                .to_owned();
                            let handle = wb
                                .agent_space_ui
                                .member_handle_input
                                .read(cx)
                                .value(cx)
                                .trim()
                                .to_owned();
                            if name.is_empty() {
                                wb.notify_warning(
                                    wb.ui_locale.pick("请输入成员姓名", "Enter member name"),
                                    cx,
                                );
                                return;
                            }
                            wb.agent_space.mode = SpaceMode::SharedTeam;
                            wb.agent_space.members.push(SpaceMember {
                                id: Uuid::new_v4(),
                                name: name.clone(),
                                handle: if handle.is_empty() {
                                    format!("@{name}")
                                } else {
                                    handle
                                },
                                role: wb.agent_space_ui.member_invite_role,
                                online: false,
                                device_label: None,
                                invited: true,
                                joined_ms: now_epoch_ms(),
                            });
                            wb.agent_space_ui
                                .member_name_input
                                .update(cx, |f, cx| f.set_value("", window, cx));
                            wb.agent_space_ui
                                .member_handle_input
                                .update(cx, |f, cx| f.set_value("", window, cx));
                            wb.persist_and_sync_agent_space();
                            wb.notify_toast(format!("已添加成员 {name}"), cx);
                            cx.notify();
                        }),
                ),
        );

        // 3. IM Group Bots (Feishu / DingTalk / WeCom / Slack / Telegram)
        let ch_open = self.agent_space_ui.channel_creator_open;
        let ch_creator_body = {
            let mut kinds = div().flex().flex_wrap().gap(px(6.));
            for k in ChannelKind::ALL {
                kinds = kinds.child(
                    Tactile::soft(format!("ch-kind-{k:?}"), s)
                        .h(px(26.))
                        .px(px(10.))
                        .radius(R_PILL)
                        .lit(self.agent_space_ui.channel_kind == k)
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.ink)
                                .child(k.label(zh)),
                        )
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.channel_kind = k;
                            cx.notify();
                        }),
                );
            }
            frosted_card(s)
                .p(px(16.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(kinds)
                .child(self.agent_space_ui.channel_name_input.clone())
                .child(self.agent_space_ui.channel_outbound_input.clone())
                .child(self.agent_space_ui.channel_secret_input.clone())
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            text_button_sm("ch-create-cancel", loc.pick("取消", "Cancel"), s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.channel_creator_open = false;
                                    cx.notify();
                                }),
                        )
                        .child(
                            primary_button_sm("ch-create-save", loc.pick("保存群连接", "Save bot"), s)
                                .on_press(cx, |wb, window, cx| {
                                    let name = wb
                                        .agent_space_ui
                                        .channel_name_input
                                        .read(cx)
                                        .value(cx)
                                        .trim()
                                        .to_owned();
                                    let outbound = wb
                                        .agent_space_ui
                                        .channel_outbound_input
                                        .read(cx)
                                        .value(cx)
                                        .trim()
                                        .to_owned();
                                    let secret = wb
                                        .agent_space_ui
                                        .channel_secret_input
                                        .read(cx)
                                        .value(cx)
                                        .trim()
                                        .to_owned();
                                    let kind = wb.agent_space_ui.channel_kind;
                                    let final_name = if name.is_empty() {
                                        format!("{} 协作群", kind.label(true))
                                    } else {
                                        name
                                    };
                                    wb.agent_space.channels.push(ChannelConnector {
                                        id: Uuid::new_v4(),
                                        kind,
                                        name: final_name.clone(),
                                        enabled: true,
                                        outbound_webhook_url: outbound,
                                        inbound_secret: secret,
                                        default_assignee: IssueAssignee::Unassigned,
                                        auto_dispatch_inbound: true,
                                        notify_on_review: true,
                                        notify_on_blocked: true,
                                        notify_on_done: false,
                                        deliveries_in: 0,
                                        deliveries_out: 0,
                                        last_event_ms: None,
                                    });
                                    wb.agent_space_ui
                                        .channel_name_input
                                        .update(cx, |f, cx| f.set_value("", window, cx));
                                    wb.agent_space_ui
                                        .channel_outbound_input
                                        .update(cx, |f, cx| f.set_value("", window, cx));
                                    wb.agent_space_ui
                                        .channel_secret_input
                                        .update(cx, |f, cx| f.set_value("", window, cx));
                                    wb.agent_space_ui.channel_creator_open = false;
                                    wb.persist_and_sync_agent_space();
                                    wb.notify_toast(format!("已连接群聊「{final_name}」"), cx);
                                    cx.notify();
                                }),
                        ),
                )
                .into_any_element()
        };

        let mut channels_list = div().flex().flex_col().gap(px(10.));
        if self.agent_space.channels.is_empty() {
            channels_list = channels_list.child(
                frosted_card(s)
                    .p(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "支持飞书、钉钉、企业微信、Slack 与 Telegram：在群里 @机器人交代一句，任务自动进入协作台，做好后再通知群里拍板。",
                                "Connect Feishu, DingTalk, WeCom, Slack, or Telegram so messages in your team chat automatically create tasks and notify you when ready.",
                            )),
                    ),
            );
        } else {
            let base_url = listen_url
                .clone()
                .unwrap_or_else(|| "http://127.0.0.1:18090".into());
            for ch in &self.agent_space.channels {
                let cid = ch.id;
                let inbound = format!("{}{}", base_url.trim_end_matches('/'), ch.inbound_path());
                let inbound_copy = inbound.clone();
                let ch_clone = ch.clone();
                channels_list = channels_list.child(
                    frosted_card(s)
                        .p(px(15.))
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
                                .child(
                                    div()
                                        .size(px(10.))
                                        .rounded_full()
                                        .bg(rgb(ch.kind.accent_rgb())),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_CONTROL))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(s.ink)
                                                .child(format!("{} · {}", ch.name, ch.kind.label(zh))),
                                        )
                                        .child(
                                            div()
                                                .font_family(mono_font(cx))
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.faint)
                                                .child(truncate_chars(&inbound, 56)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    soft_button_sm(
                                        format!("ch-copy-{cid}"),
                                        loc.pick("复制回调地址", "Copy URL"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            inbound_copy.clone(),
                                        ));
                                        wb.notify_toast(
                                            wb.ui_locale.pick("已复制回调地址", "Webhook URL copied"),
                                            cx,
                                        );
                                    }),
                                )
                                .when(!ch.outbound_webhook_url.is_empty(), |row| {
                                    row.child(
                                        soft_button_sm(
                                            format!("ch-ping-{cid}"),
                                            loc.pick("测试通知", "Test"),
                                            s,
                                        )
                                        .on_press(cx, move |wb, _, _| {
                                            wb.bridge.send(KarCommand::SendChannelNotification {
                                                connector: ch_clone.clone(),
                                                message: "Kwork 智能体空间测试通知：群聊机器人连接成功！".into(),
                                                is_test_ping: true,
                                            });
                                        }),
                                    )
                                })
                                .child(
                                    icon_button_sm(
                                        format!("ch-del-{cid}"),
                                        ProIcon::Trash,
                                        loc.pick("删除", "Delete"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.agent_space.channels.retain(|c| c.id != cid);
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }),
                                ),
                        ),
                );
            }
        }

        // 4. Collapsible Advanced Infrastructure (SSH / Tailscale / Peer Kar)
        let infra_open = self.agent_space_ui.infra_advanced_open;
        let infra_body = frosted_card(s)
            .p(px(15.))
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(pro_badge(
                        format!(
                            "SSH {} {}",
                            self.remote_infra.ssh_sessions.len(),
                            loc.pick("台在线", "active")
                        ),
                        if self.remote_infra.ssh_sessions.is_empty() {
                            ProTone::Neutral
                        } else {
                            ProTone::Green
                        },
                        true,
                        cx,
                    ))
                    .child(pro_badge(
                        if self.remote_infra.tailscale.online {
                            "Tailscale 在线"
                        } else {
                            "Tailscale 未连接"
                        },
                        if self.remote_infra.tailscale.online {
                            ProTone::Green
                        } else {
                            ProTone::Neutral
                        },
                        true,
                        cx,
                    ))
                    .child(pro_badge(
                        format!(
                            "Peer {} {}",
                            self.remote_infra.peer_links.len(),
                            loc.pick("个节点", "nodes")
                        ),
                        if self.remote_infra.peer_links.is_empty() {
                            ProTone::Neutral
                        } else {
                            ProTone::Blue
                        },
                        true,
                        cx,
                    )),
            )
            .child(
                soft_button_sm(
                    "people-open-remote-settings",
                    loc.pick("管理远端主机与网络 →", "Open Remote Settings →"),
                    s,
                )
                .on_press(cx, |wb, _, cx| {
                    wb.toggle_settings(SettingsTab::Remote, cx);
                    wb.bridge
                        .send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
                }),
            )
            .into_any_element();

        div()
            .id("space-people-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(1080.))
                    .mx_auto()
                    .px(px(26.))
                    .py(px(22.))
                    .flex()
                    .flex_col()
                    .gap(px(22.))
                    .child(invite_hero)
                    .child(members_card)
                    .child(
                        div()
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
                                            .text_size(s.font_size(FS_SECTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(loc.pick("群聊机器人直连", "Team Chat Bots")),
                                    )
                                    .child(
                                        soft_button_sm(
                                            "people-add-channel-btn",
                                            loc.pick("接入飞书 / 钉钉 / 企微群", "Connect chat bot"),
                                            s,
                                        )
                                        .on_press(cx, |wb, _, cx| {
                                            wb.agent_space_ui.channel_creator_open =
                                                !wb.agent_space_ui.channel_creator_open;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(pro_fold(
                                "people-ch-creator-fold",
                                ch_open,
                                240.,
                                0.,
                                move || ch_creator_body,
                            ))
                            .child(channels_list),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                Tactile::ghost("people-infra-toggle", s)
                                    .h(px(30.))
                                    .px(px(6.))
                                    .radius(R_SM)
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.))
                                            .child(pro_icon(ProIcon::Globe, ICON_SM, s.muted))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_CONTROL))
                                                    .text_color(s.muted)
                                                    .child(loc.pick(
                                                        "高级基础设施 · SSH 远端开发机 / Tailscale / 跨机互连",
                                                        "Advanced Infra · SSH Hosts / Tailscale / Peer Nodes",
                                                    )),
                                            ),
                                    )
                                    .child(pro_icon(
                                        if infra_open {
                                            ProIcon::ChevronUp
                                        } else {
                                            ProIcon::ChevronDown
                                        },
                                        12.,
                                        s.muted,
                                    ))
                                    .on_press(cx, |wb, _, cx| {
                                        wb.agent_space_ui.infra_advanced_open =
                                            !wb.agent_space_ui.infra_advanced_open;
                                        cx.notify();
                                    }),
                            )
                            .child(pro_fold(
                                "people-infra-fold",
                                infra_open,
                                80.,
                                0.,
                                move || infra_body,
                            )),
                    ),
            )
            .into_any_element()
    }
}
