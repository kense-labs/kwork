//! Native GPUI + KUI Agent Space (`智能体空间`) built to match Kwork's exact monochrome
//! editorial system (`workspace_toolbar`, `workspace_page`, `section_heading`, `Tactile`,
//! `SelectionStrip`) and KUI Pro screen craft (`kanban.rs`, `agent_inbox_board.rs`,
//! `agent_skills.rs`, `settings_members.rs`).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use gpui::{prelude::*, *};
use kui::{
    components::{
        input::Input,
        pro_chrome::{
            ProPresence, ProTone, pro_agent_avatar, pro_badge, pro_fold, pro_mix_color,
            pro_person_avatar, pro_spring_bar, pro_view_transition_fill,
        },
    },
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        pro_icons::{ProIcon, pro_icon, pro_svg},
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
        Tactile, danger_button_sm, icon_button_sm, primary_button_sm,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        CTRL_H, FS_CONTROL, FS_META, FS_METRIC, FS_SECTION, FS_TAG, FS_TITLE, FS_UI, ICON_SM,
        ICON_XS, LH_META, R_CARD, R_CTRL, R_PILL, R_SM, SkillCardGlyph, StarterChipIcon,
        StudioPalette, UiLocale, mono_font, section_heading, tnum_features, workspace_page,
    },
    ui_settings::SettingsTab,
    workbench::KarWorkbench,
};

// ── KUI Kanban Vector Marks (from `kui::components::kanban`) ─────────────────

const SVG_STATUS_REVIEW: &str = r#"<circle cx="7" cy="7" r="5.4" fill="none" stroke="currentColor" stroke-width="1.5" opacity="0.32"></circle><path d="M7 3.4A3.6 3.6 0 0 1 7 10.6Z" fill="currentColor"></path>"#;
const SVG_STATUS_PROGRESS: &str = r#"<circle cx="7" cy="7" r="5.4" fill="none" stroke="currentColor" stroke-width="1.5" opacity="0.32"></circle><path d="M7 3.4A3.6 3.6 0 0 1 10.6 7H7Z" fill="currentColor"></path>"#;
const SVG_STATUS_ATTENTION: &str = r#"<path d="M7 2.2 12.4 11.4H1.6Z" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"></path>"#;
const SVG_MARK_DONE: &str = r#"<path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"></path>"#;
const SVG_SUB_DONE: &str = r##"<circle cx="8" cy="8" r="7" fill="currentColor"></circle><path d="M4.8 8.2l2.1 2.1 4.3-4.6" fill="none" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"></path>"##;
const SVG_COMMENT_BUBBLE: &str = r#"<path d="M21.5 12C21.5 17.2467 17.2467 21.5 12 21.5C10.3719 21.5 8.8394 21.0904 7.5 20.3687C5.63177 19.362 4.37462 20.2979 3.26592 20.4658C3.09774 20.4913 2.93024 20.4302 2.80997 20.31C2.62741 20.1274 2.59266 19.8451 2.6935 19.6074C3.12865 18.5818 3.5282 16.6382 2.98341 15C2.6698 14.057 2.5 13.0483 2.5 12C2.5 6.75329 6.75329 2.5 12 2.5C17.2467 2.5 21.5 6.75329 21.5 12Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.9"></path><path d="M12.1257 12H12.0007M8.125 12H8M16.125 12H16" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2.2"></path>"#;
const SVG_QR_CODE: &str = r#"<rect x="3" y="3" width="7" height="7" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="5.5" y="5.5" width="2" height="2" rx="0.45" fill="currentColor"/><rect x="14" y="3" width="7" height="7" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="16.5" y="5.5" width="2" height="2" rx="0.45" fill="currentColor"/><rect x="3" y="14" width="7" height="7" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="5.5" y="16.5" width="2" height="2" rx="0.45" fill="currentColor"/><rect x="14" y="14" width="2.2" height="2.2" rx="0.5" fill="currentColor"/><rect x="18.8" y="14" width="2.2" height="2.2" rx="0.5" fill="currentColor"/><rect x="16.4" y="16.4" width="2.2" height="2.2" rx="0.5" fill="currentColor"/><rect x="14" y="18.8" width="2.2" height="2.2" rx="0.5" fill="currentColor"/><rect x="18.8" y="18.8" width="2.2" height="2.2" rx="0.5" fill="currentColor"/>"#;

pub(crate) const KANBAN_DRAG_THRESHOLD_PX: f32 = 5.0;

pub(crate) fn kanban_drag_exceeded_threshold(
    start: Point<Pixels>,
    current: Point<Pixels>,
) -> bool {
    let dx = f32::from(current.x) - f32::from(start.x);
    let dy = f32::from(current.y) - f32::from(start.y);
    (dx * dx + dy * dy) >= KANBAN_DRAG_THRESHOLD_PX * KANBAN_DRAG_THRESHOLD_PX
}

pub(crate) fn hit_test_kanban_lane(
    pos: Point<Pixels>,
    rects: &[(FocusLane, Bounds<Pixels>)],
) -> Option<FocusLane> {
    rects
        .iter()
        .find(|(_, bounds)| bounds.contains(&pos))
        .map(|(lane, _)| *lane)
}

pub(crate) fn hit_test_kanban_column(
    pos: Point<Pixels>,
    rects: &[(IssueColumn, Bounds<Pixels>)],
) -> Option<IssueColumn> {
    rects
        .iter()
        .find(|(_, bounds)| bounds.contains(&pos))
        .map(|(col, _)| *col)
}

/// Compute horizontal auto-scroll delta (applied to `ScrollHandle::offset().x`) when
/// dragging a Kanban card within `56px` of the left/right viewport edge of a scrollable board.
pub(crate) fn kanban_edge_autoscroll_delta(
    cursor_x: f32,
    board_left: f32,
    board_width: f32,
) -> f32 {
    if board_width <= 160. {
        return 0.;
    }
    let edge = 56.;
    let right = board_left + board_width;
    if cursor_x < board_left + edge {
        let ratio = ((board_left + edge - cursor_x) / edge).clamp(0., 1.);
        10. + 18. * ratio
    } else if cursor_x > right - edge {
        let ratio = ((cursor_x - (right - edge)) / edge).clamp(0., 1.);
        -(10. + 18. * ratio)
    } else {
        0.
    }
}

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
    List,
    Kanban6,
}

pub struct AgentSpaceUiState {
    pub sub_view: AgentSpaceSubView,
    pub board_mode: BoardPresentation,
    pub search_editor: Entity<Editor>,
    pub quick_editor: Entity<Editor>,
    pub composer_picker_open: bool,
    pub composer_options_open: bool,
    pub selected_issue_id: Option<Uuid>,
    pub detail_title_editor: Entity<Editor>,
    pub detail_desc_editor: Entity<Editor>,
    pub comment_editor: Entity<Editor>,
    pub sub_issue_editor: Entity<Editor>,
    pub review_feedback_editor: Entity<Editor>,
    pub inspector_advanced_open: bool,
    pub dragging_issue_id: Option<Uuid>,
    pub drag_start_pos: Option<Point<Pixels>>,
    pub drag_cursor_pos: Option<Point<Pixels>>,
    pub drag_grab_offset: Point<Pixels>,
    pub drag_card_w: f32,
    pub drag_active: bool,
    pub drag_target_lane: Option<FocusLane>,
    pub drag_target_col: Option<IssueColumn>,
    pub suppress_next_card_click: bool,
    pub lane_bounds: Rc<RefCell<Vec<(FocusLane, Bounds<Pixels>)>>>,
    pub col_bounds: Rc<RefCell<Vec<(IssueColumn, Bounds<Pixels>)>>>,
    pub board_6col_scroll: ScrollHandle,
    pub board_6col_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub expanded_agent_id: Option<String>,
    pub infra_advanced_open: bool,
    pub boot_instant: Instant,
    // New-task optional fields
    pub new_issue_desc: Entity<Input>,
    pub new_issue_priority: IssuePriority,
    pub new_issue_assignee: IssueAssignee,
    pub new_issue_machine: MachineTarget,
    pub new_issue_worktree: bool,
    pub new_issue_blocker: Option<Uuid>,
    // Shared with ui_skills_mcp.rs for SKILL.md compounding
    pub skill_drawer_open: bool,
    pub skill_source_issue_id: Option<Uuid>,
    pub skill_name_input: Entity<Input>,
    pub skill_desc_input: Entity<Input>,
    pub skill_body_input: Entity<Input>,
    // Workflow team creator
    pub squad_creator_open: bool,
    pub squad_name_input: Entity<Input>,
    pub squad_desc_input: Entity<Input>,
    pub squad_stage1_agent: String,
    pub squad_stage2_agent: String,
    // Member invite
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
            let mut ed = Editor::new("搜索任务", InputMode::Search, window, cx);
            ed.set_placeholder("搜索标题、编号或负责人…");
            ed.font_size = FS_CONTROL;
            ed
        });
        cx.subscribe(&search_editor, |_, _, _: &EditEvent, cx| {
            cx.notify();
        })
        .detach();

        let quick_editor = cx.new(|cx| {
            let mut ed = Editor::new("新建任务", InputMode::Single, window, cx);
            ed.set_placeholder("输入任务内容，按回车分配给团队");
            ed.font_size = FS_UI;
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

        let detail_title_editor = cx.new(|cx| {
            let mut ed = Editor::new("任务标题", InputMode::Single, window, cx);
            ed.set_placeholder("输入标题");
            ed.font_size = FS_SECTION;
            ed
        });
        cx.subscribe_in(&detail_title_editor, window, |wb, _, ev: &EditEvent, _, cx| match ev {
            EditEvent::Changed => cx.notify(),
            EditEvent::Submitted => wb.commit_selected_issue_edits(cx),
            _ => {}
        })
        .detach();

        let detail_desc_editor = cx.new(|cx| {
            let mut ed = Editor::new("任务说明", InputMode::Single, window, cx);
            ed.set_placeholder("补充背景、要求或验收标准…");
            ed.font_size = FS_CONTROL;
            ed
        });
        cx.subscribe_in(&detail_desc_editor, window, |wb, _, ev: &EditEvent, _, cx| match ev {
            EditEvent::Changed => cx.notify(),
            EditEvent::Submitted => wb.commit_selected_issue_edits(cx),
            _ => {}
        })
        .detach();

        let comment_editor = cx.new(|cx| {
            let mut ed = Editor::new("添加评论", InputMode::Single, window, cx);
            ed.set_placeholder("留言讨论，或向运行中的助手补充要求…");
            ed.font_size = FS_CONTROL;
            ed
        });
        cx.subscribe_in(&comment_editor, window, |wb, _, ev: &EditEvent, window, cx| match ev {
            EditEvent::Changed => cx.notify(),
            EditEvent::Submitted => wb.submit_selected_issue_comment(window, cx),
            _ => {}
        })
        .detach();

        let sub_issue_editor = cx.new(|cx| {
            let mut ed = Editor::new("添加子步骤", InputMode::Single, window, cx);
            ed.set_placeholder("输入子步骤后按回车添加…");
            ed.font_size = FS_CONTROL;
            ed
        });
        cx.subscribe_in(&sub_issue_editor, window, |wb, _, ev: &EditEvent, window, cx| match ev {
            EditEvent::Changed => cx.notify(),
            EditEvent::Submitted => wb.submit_selected_sub_issue(window, cx),
            _ => {}
        })
        .detach();

        let review_feedback_editor = cx.new(|cx| {
            let mut ed = Editor::new("修改意见", InputMode::Single, window, cx);
            ed.set_placeholder("填写需要调整的地方，按回车退回修改…");
            ed.font_size = FS_CONTROL;
            ed
        });
        cx.subscribe_in(
            &review_feedback_editor,
            window,
            |wb, _, ev: &EditEvent, window, cx| match ev {
                EditEvent::Changed => cx.notify(),
                EditEvent::Submitted => wb.submit_selected_review_revision(window, cx),
                _ => {}
            },
        )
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
            selected_issue_id: None,
            detail_title_editor,
            detail_desc_editor,
            comment_editor,
            sub_issue_editor,
            review_feedback_editor,
            inspector_advanced_open: false,
            dragging_issue_id: None,
            drag_start_pos: None,
            drag_cursor_pos: None,
            drag_grab_offset: point(px(124.), px(28.)),
            drag_card_w: 256.,
            drag_active: false,
            drag_target_lane: None,
            drag_target_col: None,
            suppress_next_card_click: false,
            lane_bounds: Rc::new(RefCell::new(Vec::new())),
            col_bounds: Rc::new(RefCell::new(Vec::new())),
            board_6col_scroll: ScrollHandle::new(),
            board_6col_bounds: Rc::new(Cell::new(Bounds::default())),
            expanded_agent_id: None,
            infra_advanced_open: false,
            boot_instant: Instant::now(),
            new_issue_desc: mk(
                "space-new-desc",
                "补充说明",
                "可选：填写背景、受众、格式或涉及文件",
                window,
                cx,
            ),
            new_issue_priority: IssuePriority::Medium,
            new_issue_assignee: IssueAssignee::Unassigned,
            new_issue_machine: MachineTarget::Local,
            new_issue_worktree: false,
            new_issue_blocker: None,
            skill_drawer_open: false,
            skill_source_issue_id: None,
            skill_name_input: mk(
                "space-skill-name",
                "规范名称",
                "例如：周报结论先行规范",
                window,
                cx,
            ),
            skill_desc_input: mk(
                "space-skill-desc",
                "适用场景",
                "例如：撰写汇报、方案或总结文档时参考",
                window,
                cx,
            ),
            skill_body_input: mk(
                "space-skill-body",
                "规范内容",
                "列出需要团队与助手统一遵守的步骤或检查要点",
                window,
                cx,
            ),
            squad_creator_open: false,
            squad_name_input: mk(
                "space-squad-name",
                "流程名称",
                "例如：客户方案评审流程",
                window,
                cx,
            ),
            squad_desc_input: mk(
                "space-squad-desc",
                "适用说明",
                "简述适用任务与交付标准",
                window,
                cx,
            ),
            squad_stage1_agent: "aster".into(),
            squad_stage2_agent: "claude".into(),
            member_name_input: mk("space-member-name", "姓名", "例如：林知行", window, cx),
            member_handle_input: mk("space-member-handle", "邮箱或标识", "@lin", window, cx),
            member_invite_role: SpaceRole::Member,
            channel_creator_open: false,
            channel_kind: ChannelKind::Feishu,
            channel_name_input: mk(
                "space-ch-name",
                "群聊名称",
                "例如：产品周会群",
                window,
                cx,
            ),
            channel_outbound_input: mk(
                "space-ch-out",
                "Webhook 地址（可选）",
                "https://open.feishu.cn/open-apis/bot/v2/hook/...",
                window,
                cx,
            ),
            channel_secret_input: mk(
                "space-ch-sec",
                "校验密钥（可选）",
                "用于校验入站消息请求头 x-kwork-secret",
                window,
                cx,
            ),
            channel_default_assignee: IssueAssignee::Unassigned,
            channel_auto_dispatch: true,
        }
    }
}

// ── Concise Starter Chips (matching `assistant_home.rs` restraint) ───────────

struct QuickStarter {
    id: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    prompt_zh: &'static str,
    prompt_en: &'static str,
    icon: StarterChipIcon,
}

const QUICK_STARTERS: [QuickStarter; 5] = [
    QuickStarter {
        id: "weekly",
        label_zh: "起草周报",
        label_en: "Draft weekly report",
        prompt_zh: "整理本周项目进展与下周计划，按核心成果、待确认事项、下周重点输出汇报文档",
        prompt_en: "Draft a weekly progress update with key outcomes, decisions needed, and next priorities",
        icon: StarterChipIcon::Document,
    },
    QuickStarter {
        id: "deck",
        label_zh: "整理汇报大纲",
        label_en: "Outline presentation",
        prompt_zh: "梳理项目核心指标并整理一份 8 页汇报 PPT 大纲，注明每页核心结论与图表建议",
        prompt_en: "Outline an 8-slide presentation with headline takeaways and suggested tables",
        icon: StarterChipIcon::Presentation,
    },
    QuickStarter {
        id: "research",
        label_zh: "竞品对比分析",
        label_en: "Compare competitors",
        prompt_zh: "调研主要竞品的功能与定价差异，整理为对比表格并给出三条差异化建议",
        prompt_en: "Compare top competitors on features and pricing in a table with three differentiators",
        icon: StarterChipIcon::Research,
    },
    QuickStarter {
        id: "review",
        label_zh: "审校文档与方案",
        label_en: "Review document",
        prompt_zh: "审校当前工作区最新文档，指出逻辑漏洞、表述不清与潜在风险并给出修改建议",
        prompt_en: "Review the latest workspace draft, flag ambiguities or risks, and suggest edits",
        icon: StarterChipIcon::Knowledge,
    },
    QuickStarter {
        id: "build",
        label_zh: "功能开发与审查",
        label_en: "Build and review",
        prompt_zh: "实现需求改动并补齐单元测试，完成后交叉审查边界条件与回归风险",
        prompt_en: "Implement the requested change with tests, then cross-review edge cases",
        icon: StarterChipIcon::Visualize,
    },
];

// ── Shared Visual Primitives ─────────────────────────────────────────────────

fn render_priority_bars(priority: IssuePriority, s: &StudioPalette) -> Div {
    let active = priority.active_bars();
    let color = match priority {
        IssuePriority::Low => s.pro.blue,
        IssuePriority::Medium => s.pro.amber,
        IssuePriority::High | IssuePriority::Urgent => s.pro.red,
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

fn render_lane_mark(lane: FocusLane, s: &StudioPalette) -> AnyElement {
    match lane {
        FocusLane::NeedsYou => pro_svg("0 0 14 14", SVG_STATUS_ATTENTION, 14., s.pro.amber),
        FocusLane::Active => pro_svg("0 0 14 14", SVG_STATUS_PROGRESS, 14., s.pro.accent_info),
        FocusLane::UpNext => pro_svg("0 0 14 14", SVG_STATUS_REVIEW, 14., s.muted),
        FocusLane::Delivered => pro_svg("0 0 16 16", SVG_MARK_DONE, 15., s.pro.green_ink),
    }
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
        IssueColumn::InProgress => s.pro.accent_info,
        IssueColumn::InReview => s.pro.amber,
        IssueColumn::Blocked => s.pro.red,
        IssueColumn::Done => s.pro.green_ink,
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

fn role_label(role: SpaceRole, zh: bool) -> &'static str {
    match (role, zh) {
        (SpaceRole::Owner, true) => "所有者",
        (SpaceRole::Owner, false) => "Owner",
        (SpaceRole::Admin, true) => "管理员",
        (SpaceRole::Admin, false) => "Admin",
        (SpaceRole::Member, true) => "成员",
        (SpaceRole::Member, false) => "Member",
        (SpaceRole::Viewer, true) => "只读",
        (SpaceRole::Viewer, false) => "Viewer",
        (SpaceRole::Guest, true) => "访客",
        (SpaceRole::Guest, false) => "Guest",
    }
}

/// Click-to-focus single-line editor frame with proper explicit line height so clicking
/// anywhere in the box reliably focuses the KUI `Editor`.
fn editor_box(
    id: impl Into<ElementId>,
    editor: Entity<Editor>,
    height: f32,
    s: &StudioPalette,
    window: &Window,
    cx: &mut Context<KarWorkbench>,
) -> Stateful<Div> {
    let focused = editor.read(cx).focus.is_focused(window);
    let target = editor.clone();
    div()
        .id(id)
        .h(px(height))
        .px(px(10.))
        .rounded(px(R_CTRL))
        .bg(s.card)
        .border_1()
        .border_color(if focused { s.line_strong } else { s.line })
        .flex()
        .items_center()
        .cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_, _, win, cx| {
                target.update(cx, |ed, cx| ed.focus(win, cx));
            }),
        )
        .child(div().flex_1().min_w_0().h(px(21.)).child(editor))
}

// ── State Actions & Sync on KarWorkbench ─────────────────────────────────────

impl KarWorkbench {
    pub(crate) fn persist_and_sync_agent_space(&mut self) {
        let _ = self.agent_space.save(&self.config.chat_dir);
        self.bridge
            .send(KarCommand::SyncAgentSpaceSnapshot(Box::new(
                self.agent_space.clone(),
            )));
    }

    pub(crate) fn select_agent_space_issue(
        &mut self,
        issue_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.agent_space_ui.selected_issue_id != issue_id;
        self.agent_space_ui.selected_issue_id = issue_id;
        if changed {
            if let Some(id) = issue_id
                && let Some(issue) = self.agent_space.issues.iter().find(|i| i.id == id).cloned()
            {
                self.agent_space_ui.detail_title_editor.update(cx, |ed, cx| {
                    ed.set_value(issue.title, window, cx);
                });
                self.agent_space_ui.detail_desc_editor.update(cx, |ed, cx| {
                    ed.set_value(issue.description, window, cx);
                });
            }
            self.agent_space_ui.comment_editor.update(cx, |ed, cx| {
                ed.set_value("", window, cx);
            });
            self.agent_space_ui.sub_issue_editor.update(cx, |ed, cx| {
                ed.set_value("", window, cx);
            });
            self.agent_space_ui
                .review_feedback_editor
                .update(cx, |ed, cx| {
                    ed.set_value("", window, cx);
                });
        }
        cx.notify();
    }

    pub(crate) fn commit_selected_issue_edits(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.agent_space_ui.selected_issue_id else {
            return;
        };
        let title = self
            .agent_space_ui
            .detail_title_editor
            .read(cx)
            .value()
            .to_string();
        let desc = self
            .agent_space_ui
            .detail_desc_editor
            .read(cx)
            .value()
            .to_string();
        let actor = self.agent_space.owner_name();
        match self.agent_space.update_issue_details(id, title, desc, &actor) {
            Ok(()) => {
                self.persist_and_sync_agent_space();
                self.notify_toast(self.ui_locale.pick("已保存任务修改", "Changes saved"), cx);
                cx.notify();
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    pub(crate) fn submit_selected_issue_comment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(issue_id) = self.agent_space_ui.selected_issue_id else {
            return;
        };
        let body = self
            .agent_space_ui
            .comment_editor
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if body.is_empty() {
            return;
        }
        let running_chat = self
            .agent_space
            .issues
            .iter()
            .find(|i| i.id == issue_id && i.column == IssueColumn::InProgress)
            .and_then(|i| i.linked_chat_id);
        let actor = self.agent_space.owner_name();
        if self
            .agent_space
            .add_comment(issue_id, &actor, false, body.clone())
            .is_ok()
        {
            if let Some(cid) = running_chat {
                self.bridge.send(KarCommand::SteerSpaceIssue {
                    chat_id: cid,
                    text: body,
                });
            }
            self.agent_space_ui.comment_editor.update(cx, |ed, cx| {
                ed.set_value("", window, cx);
            });
            self.persist_and_sync_agent_space();
            cx.notify();
        }
    }

    pub(crate) fn submit_selected_sub_issue(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(issue_id) = self.agent_space_ui.selected_issue_id else {
            return;
        };
        let title = self
            .agent_space_ui
            .sub_issue_editor
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if title.is_empty() {
            return;
        }
        if self.agent_space.add_sub_issue(issue_id, title).is_ok() {
            self.agent_space_ui.sub_issue_editor.update(cx, |ed, cx| {
                ed.set_value("", window, cx);
            });
            self.persist_and_sync_agent_space();
            cx.notify();
        }
    }

    pub(crate) fn submit_selected_review_revision(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(issue_id) = self.agent_space_ui.selected_issue_id else {
            return;
        };
        let note = self
            .agent_space_ui
            .review_feedback_editor
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if note.is_empty() {
            self.notify_warning(
                self.ui_locale
                    .pick("请先填写修改意见", "Enter revision feedback first"),
                cx,
            );
            return;
        }
        let actor = self.agent_space.owner_name();
        match self
            .agent_space
            .request_changes(issue_id, &actor, SpaceRole::Owner, note)
        {
            Ok(()) => {
                self.agent_space_ui
                    .review_feedback_editor
                    .update(cx, |ed, cx| ed.set_value("", window, cx));
                self.dispatch_agent_space_issue(issue_id, cx);
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    pub(crate) fn approve_agent_space_issue(&mut self, issue_id: Uuid, cx: &mut Context<Self>) {
        let actor = self.agent_space.owner_name();
        let done_summary = self
            .agent_space
            .issues
            .iter()
            .find(|i| i.id == issue_id)
            .map(|i| format!("[已完成] {} · {} 已由 {} 确认通过。", i.key, i.title, actor));
        match self
            .agent_space
            .approve_review(issue_id, &actor, SpaceRole::Owner)
        {
            Ok(woken) => {
                self.persist_and_sync_agent_space();
                if let Some(msg) = done_summary {
                    self.notify_enabled_channels(msg, false, false, true);
                }
                for wid in woken {
                    self.dispatch_agent_space_issue(wid, cx);
                }
                self.notify_toast(
                    self.ui_locale.pick("已确认完成", "Marked as done"),
                    cx,
                );
                cx.notify();
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    pub(crate) fn move_issue_to_lane(
        &mut self,
        issue_id: Uuid,
        lane: FocusLane,
        cx: &mut Context<Self>,
    ) {
        let actor = self.agent_space.owner_name();
        let done_summary = (lane == FocusLane::Delivered).then(|| {
            self.agent_space
                .issues
                .iter()
                .find(|i| i.id == issue_id)
                .map(|i| format!("[已完成] {} · {} 已由 {} 确认通过。", i.key, i.title, actor))
        }).flatten();
        match self
            .agent_space
            .move_to_focus_lane(issue_id, lane, &actor, SpaceRole::Owner)
        {
            Ok((woken, dispatch_self)) => {
                self.persist_and_sync_agent_space();
                if let Some(msg) = done_summary {
                    self.notify_enabled_channels(msg, false, false, true);
                }
                if dispatch_self {
                    self.dispatch_agent_space_issue(issue_id, cx);
                }
                for wid in woken {
                    self.dispatch_agent_space_issue(wid, cx);
                }
                let zh = self.ui_locale == UiLocale::Zh;
                let lane_lbl = lane.label(zh);
                self.notify_toast(
                    match self.ui_locale {
                        UiLocale::Zh => format!("已移至「{lane_lbl}」"),
                        UiLocale::En => format!("Moved to {lane_lbl}"),
                    },
                    cx,
                );
                cx.notify();
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    pub(crate) fn move_issue_to_column(
        &mut self,
        issue_id: Uuid,
        column: IssueColumn,
        cx: &mut Context<Self>,
    ) {
        let actor = self.agent_space.owner_name();
        let done_summary = (column == IssueColumn::Done)
            .then(|| {
                self.agent_space
                    .issues
                    .iter()
                    .find(|i| i.id == issue_id)
                    .map(|i| format!("[已完成] {} · {} 已由 {} 确认通过。", i.key, i.title, actor))
            })
            .flatten();
        let should_dispatch = column == IssueColumn::InProgress
            && self.agent_space.issues.iter().any(|i| {
                i.id == issue_id
                    && matches!(
                        i.assignee,
                        IssueAssignee::Agent { .. } | IssueAssignee::Squad { .. }
                    )
            });
        match self.agent_space.move_issue(issue_id, column, &actor) {
            Ok(woken) => {
                self.persist_and_sync_agent_space();
                if let Some(msg) = done_summary {
                    self.notify_enabled_channels(msg, false, false, true);
                }
                if should_dispatch {
                    self.dispatch_agent_space_issue(issue_id, cx);
                }
                for wid in woken {
                    self.dispatch_agent_space_issue(wid, cx);
                }
                let zh = self.ui_locale == UiLocale::Zh;
                let col_lbl = column.label(zh);
                self.notify_toast(
                    match self.ui_locale {
                        UiLocale::Zh => format!("已移至「{col_lbl}」"),
                        UiLocale::En => format!("Moved to {col_lbl}"),
                    },
                    cx,
                );
                cx.notify();
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    pub(crate) fn update_kanban_drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag_id) = self.agent_space_ui.dragging_issue_id else {
            return;
        };
        self.agent_space_ui.drag_cursor_pos = Some(pos);
        if !self.agent_space_ui.drag_active {
            let Some(start) = self.agent_space_ui.drag_start_pos else {
                return;
            };
            if !kanban_drag_exceeded_threshold(start, pos) {
                return;
            }
            self.agent_space_ui.drag_active = true;
            self.agent_space_ui.suppress_next_card_click = true;
        }
        let source_col = self
            .agent_space
            .issues
            .iter()
            .find(|i| i.id == drag_id)
            .map(|i| i.column);
        match self.agent_space_ui.board_mode {
            BoardPresentation::Focus4 => {
                let hovered = hit_test_kanban_lane(pos, &self.agent_space_ui.lane_bounds.borrow());
                let source_lane = source_col.map(|c| c.focus_lane());
                self.agent_space_ui.drag_target_lane =
                    hovered.filter(|lane| Some(*lane) != source_lane);
                self.agent_space_ui.drag_target_col = None;
            }
            BoardPresentation::Kanban6 => {
                let board_b = self.agent_space_ui.board_6col_bounds.get();
                let delta_x = kanban_edge_autoscroll_delta(
                    f32::from(pos.x),
                    f32::from(board_b.origin.x),
                    f32::from(board_b.size.width),
                );
                if delta_x.abs() > 0.1 {
                    let max_x = f32::from(self.agent_space_ui.board_6col_scroll.max_offset().x);
                    if max_x > 1. {
                        let cur = self.agent_space_ui.board_6col_scroll.offset();
                        let next_x = (f32::from(cur.x) + delta_x).clamp(-max_x, 0.);
                        self.agent_space_ui
                            .board_6col_scroll
                            .set_offset(point(px(next_x), cur.y));
                    }
                }
                let hovered = hit_test_kanban_column(pos, &self.agent_space_ui.col_bounds.borrow());
                self.agent_space_ui.drag_target_col = hovered.filter(|col| Some(*col) != source_col);
                self.agent_space_ui.drag_target_lane = None;
            }
            BoardPresentation::List => {
                self.agent_space_ui.drag_target_lane = None;
                self.agent_space_ui.drag_target_col = None;
            }
        }
        cx.notify();
    }

    pub(crate) fn cancel_kanban_drag(&mut self, cx: &mut Context<Self>) -> bool {
        if self.agent_space_ui.dragging_issue_id.is_none() {
            return false;
        }
        self.agent_space_ui.dragging_issue_id = None;
        self.agent_space_ui.drag_start_pos = None;
        self.agent_space_ui.drag_cursor_pos = None;
        self.agent_space_ui.drag_active = false;
        self.agent_space_ui.drag_target_lane = None;
        self.agent_space_ui.drag_target_col = None;
        cx.notify();
        true
    }

    pub(crate) fn finish_kanban_drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag_id) = self.agent_space_ui.dragging_issue_id else {
            return;
        };
        if self.agent_space_ui.drag_active {
            self.update_kanban_drag(pos, cx);
        }
        let was_active = self.agent_space_ui.drag_active;
        let target_lane = self.agent_space_ui.drag_target_lane.take();
        let target_col = self.agent_space_ui.drag_target_col.take();
        self.agent_space_ui.dragging_issue_id = None;
        self.agent_space_ui.drag_start_pos = None;
        self.agent_space_ui.drag_cursor_pos = None;
        self.agent_space_ui.drag_active = false;
        if was_active {
            self.agent_space_ui.suppress_next_card_click = true;
            if let Some(lane) = target_lane {
                self.move_issue_to_lane(drag_id, lane, cx);
            } else if let Some(col) = target_col {
                self.move_issue_to_column(drag_id, col, cx);
            } else {
                cx.notify();
            }
        } else {
            cx.notify();
        }
    }

    pub(crate) fn capture_kanban_drag(&self, cx: &mut Context<Self>) -> AnyElement {
        let moved = cx.listener(|wb, ev: &MouseMoveEvent, _, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                wb.update_kanban_drag(ev.position, cx);
            } else {
                wb.cancel_kanban_drag(cx);
            }
        });
        let up = cx.listener(|wb, ev: &MouseUpEvent, _, cx| {
            wb.finish_kanban_drag(ev.position, cx);
        });
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase.capture() {
                        moved(e, w, cx);
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase.capture() && e.button == MouseButton::Left {
                        up(e, w, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.))
        .into_any_element()
    }

    pub(crate) fn render_kanban_drag_overlay(
        &self,
        s: &StudioPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.agent_space_ui.drag_active
            || self.main_stage_view != crate::workbench::MainStageView::AgentSpace
            || self.agent_space_ui.sub_view != AgentSpaceSubView::Board
        {
            return None;
        }
        let drag_id = self.agent_space_ui.dragging_issue_id?;
        let cursor = self.agent_space_ui.drag_cursor_pos?;
        let issue = self.agent_space.issues.iter().find(|i| i.id == drag_id)?;
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let vp = window.viewport_size();
        let card_w = self.agent_space_ui.drag_card_w.clamp(224., 320.);
        let grab_x = f32::from(self.agent_space_ui.drag_grab_offset.x).clamp(24., card_w - 24.);
        let grab_y = f32::from(self.agent_space_ui.drag_grab_offset.y).clamp(16., 76.);
        let left = (f32::from(cursor.x) - grab_x).clamp(8., (f32::from(vp.width) - card_w - 8.).max(8.));
        let top = (f32::from(cursor.y) - grab_y).clamp(8., (f32::from(vp.height) - 118.).max(8.));
        let target_label = self
            .agent_space_ui
            .drag_target_lane
            .map(|l| l.label(zh))
            .or_else(|| self.agent_space_ui.drag_target_col.map(|c| c.label(zh)));
        let assignee_name = self.friendly_assignee_label(&issue.assignee, zh);
        let is_running = issue.column == IssueColumn::InProgress;
        let is_human = matches!(issue.assignee, IssueAssignee::Human { .. });
        let elapsed_ms = self.agent_space_ui.boot_instant.elapsed().as_secs_f32() * 1000.;
        let preview = issue
            .last_output_summary
            .as_deref()
            .or_else(|| (!issue.description.is_empty()).then_some(issue.description.as_str()))
            .map(|t| t.replace('\n', " "));

        let card_bg: Hsla = s.card;
        let card_border = if target_label.is_some() {
            s.pro.accent_info.opacity(if s.dark { 0.78 } else { 0.68 })
        } else {
            s.line_strong
        };
        let lift_shadow = vec![
            BoxShadow {
                color: black().opacity(if s.dark { 0.46 } else { 0.18 }),
                offset: point(px(0.), px(14.)),
                blur_radius: px(32.),
                spread_radius: px(-2.),
                inset: false,
            },
            BoxShadow {
                color: black().opacity(if s.dark { 0.28 } else { 0.08 }),
                offset: point(px(0.), px(3.)),
                blur_radius: px(10.),
                spread_radius: px(0.),
                inset: false,
            },
        ];

        let ghost = div()
            .id("space-kanban-drag-ghost")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(card_w))
            .pt(px(11.))
            .pb(px(10.))
            .px(px(13.))
            .rounded(px(12.))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .shadow(lift_shadow)
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .min_h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.render_assignee_avatar(
                        &issue.assignee,
                        16.,
                        is_running && !is_human,
                        elapsed_ms,
                        s,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_CONTROL))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(issue.title.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(mono_font(cx))
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(issue.key.clone()),
                    ),
            )
            .when_some(preview, |card, text| {
                card.child(
                    div()
                        .ml(px(24.))
                        .truncate()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(text),
                )
            })
            .child(
                div()
                    .ml(px(24.))
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(assignee_name),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(R_PILL))
                            .bg(if target_label.is_some() {
                                s.pro.accent_info.opacity(if s.dark { 0.22 } else { 0.13 })
                            } else {
                                s.tray
                            })
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if target_label.is_some() {
                                s.pro.accent_info
                            } else {
                                s.muted
                            })
                            .child(match target_label {
                                Some(lbl) => format!("→ {lbl}"),
                                None => loc.pick("拖至目标列", "Drop in column").to_owned(),
                            }),
                    ),
            );

        Some(deferred(ghost).with_priority(6).into_any_element())
    }

    pub(crate) fn start_or_dispatch_space_issue(&mut self, issue_id: Uuid, cx: &mut Context<Self>) {
        let zh = self.ui_locale == UiLocale::Zh;
        let assignee = self
            .agent_space
            .issues
            .iter()
            .find(|i| i.id == issue_id)
            .map(|i| (i.assignee.clone(), i.title.clone()));
        let Some((assignee, title)) = assignee else {
            return;
        };
        match assignee {
            IssueAssignee::Human { .. } => {
                let actor = self.agent_space.owner_name();
                if self
                    .agent_space
                    .move_issue(issue_id, IssueColumn::InProgress, &actor)
                    .is_ok()
                {
                    self.persist_and_sync_agent_space();
                    self.notify_toast(
                        self.ui_locale.pick("已移至进行中", "Moved to In progress"),
                        cx,
                    );
                    cx.notify();
                }
            }
            IssueAssignee::Unassigned => {
                let rec = self.agent_space.smart_route_intent(&title, zh);
                let actor = self.agent_space.owner_name();
                let _ = self
                    .agent_space
                    .assign_issue(issue_id, rec.assignee, &actor, SpaceRole::Owner);
                self.dispatch_agent_space_issue(issue_id, cx);
            }
            IssueAssignee::Agent { .. } | IssueAssignee::Squad { .. } => {
                self.dispatch_agent_space_issue(issue_id, cx);
            }
        }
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
                    .pick("请输入任务内容", "Enter a task title"),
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
        let (assignee, labels) =
            if self.agent_space_ui.new_issue_assignee == IssueAssignee::Unassigned {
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
        let is_ai = matches!(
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
            dispatch_now && is_ai,
        );

        self.agent_space_ui.quick_editor.update(cx, |ed, cx| {
            ed.set_value("", window, cx);
        });
        self.agent_space_ui.new_issue_desc.update(cx, |f, cx| {
            f.set_value("", window, cx);
        });
        self.agent_space_ui.composer_options_open = false;
        self.agent_space_ui.composer_picker_open = false;
        self.agent_space_ui.new_issue_priority = IssuePriority::Medium;
        self.agent_space_ui.new_issue_worktree = false;
        self.agent_space_ui.new_issue_blocker = None;

        if dispatch_now && is_ai && issue.column == IssueColumn::Queued {
            self.dispatch_agent_space_issue(issue.id, cx);
        } else if dispatch_now && matches!(assignee, IssueAssignee::Human { .. }) {
            let _ = self
                .agent_space
                .move_issue(issue.id, IssueColumn::InProgress, &actor);
            self.persist_and_sync_agent_space();
            self.notify_toast(
                if zh {
                    format!("已创建并开始 · {}", issue.key)
                } else {
                    format!("Created and started · {}", issue.key)
                },
                cx,
            );
            cx.notify();
        } else {
            self.persist_and_sync_agent_space();
            self.notify_toast(
                if zh {
                    format!("已加入待办 · {}", issue.key)
                } else {
                    format!("Added to To do · {}", issue.key)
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
    ) -> bool {
        let clean_title = title.trim().to_owned();
        if clean_title.is_empty() {
            self.notify_warning(
                self.ui_locale
                    .pick("请填写规范名称", "Enter a standard name"),
                cx,
            );
            return false;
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
                format!("已保存规范「{clean_title}」")
            } else {
                format!("Saved standard \"{clean_title}\"")
            },
            cx,
        );
        cx.notify();
        true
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
                        format!("已分配给 {role_title} · {key}")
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
                if working {
                    crate::ui_motion::isolated_agent_avatar(
                        SharedString::from(format!("space-av-ag-{agent_id}-{}", side as u32)),
                        agent_id.clone(),
                        color,
                        side,
                        true,
                    )
                } else {
                    pro_agent_avatar(agent_id, color, side, false, elapsed_ms, cx)
                }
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
                if working {
                    crate::ui_motion::isolated_agent_avatar(
                        SharedString::from(format!("space-av-sq-{squad_id}-{}", side as u32)),
                        seed.to_owned(),
                        color,
                        side,
                        true,
                    )
                } else {
                    pro_agent_avatar(seed, color, side, false, elapsed_ms, cx)
                }
            }
            IssueAssignee::Unassigned => div()
                .size(px(side))
                .flex_none()
                .rounded(px((side * 0.28).clamp(4., 6.)))
                .bg(s.soft)
                .flex()
                .items_center()
                .justify_center()
                .child(pro_icon(ProIcon::User, side * 0.58, s.muted))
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

    // ── Top-Level Screen (Matches `ui_inbox_tasks.rs` & `ui_files_gallery.rs`) ──

    pub(crate) fn render_agent_space_screen(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let s = StudioPalette::get(cx);
        let compact = avail_w < 760.;
        let running_count = self.agent_space.running_count();
        let elapsed_ms = 0.0_f32;
        let _ = running_count;

        let sharing_online = self.remote_telemetry.listen_url.is_some()
            || self.active_http_server_url.is_some();

        let toolbar_actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                Tactile::ghost("space-mode-toggle", &s)
                    .h(px(28.))
                    .px(px(9.))
                    .radius(R_CTRL)
                    .gap(px(5.))
                    .child(pro_icon(
                        if self.agent_space.mode == SpaceMode::SharedTeam {
                            ProIcon::Users
                        } else {
                            ProIcon::User
                        },
                        ICON_XS,
                        s.muted,
                    ))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.text)
                            .child(self.agent_space.mode.label(zh)),
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space.mode = match wb.agent_space.mode {
                            SpaceMode::Solo => SpaceMode::SharedTeam,
                            SpaceMode::SharedTeam => SpaceMode::Solo,
                        };
                        wb.persist_and_sync_agent_space();
                        wb.notify_toast(
                            match wb.agent_space.mode {
                                SpaceMode::Solo => wb.ui_locale.pick("已切换为个人空间", "Personal studio"),
                                SpaceMode::SharedTeam => {
                                    wb.ui_locale.pick("已切换为团队共享", "Shared team space")
                                }
                            },
                            cx,
                        );
                        cx.notify();
                    }),
            )
            .child({
                let pill_bg: Hsla = if sharing_online {
                    s.pro.green_soft
                } else if s.dark {
                    hsla(0., 0., 1., 0.055)
                } else {
                    s.card
                };
                let pill_hover = if sharing_online {
                    s.pro.green_soft.blend(s.pro.green.opacity(0.10))
                } else if s.dark {
                    hsla(0., 0., 1., 0.10)
                } else {
                    s.hover
                };
                let pill_border = if sharing_online {
                    s.pro.green.opacity(if s.dark { 0.42 } else { 0.34 })
                } else {
                    s.line
                };
                let pill_border_hover = if sharing_online {
                    s.pro.green.opacity(if s.dark { 0.56 } else { 0.48 })
                } else {
                    s.line_strong
                };
                let pill_fg = if sharing_online { s.pro.green_ink } else { s.ink };
                Tactile::ghost("space-invite-shortcut", &s)
                    .h(px(28.))
                    .px(px(11.))
                    .radius(999.)
                    .gap(px(6.))
                    .fills(pill_bg, pill_hover)
                    .outlined(pill_border, pill_border_hover)
                    .elevated(true)
                    .child(pro_svg(
                        "0 0 24 24",
                        SVG_QR_CODE,
                        13.,
                        if sharing_online { s.pro.green } else { s.muted },
                    ))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pill_fg)
                            .child(if sharing_online {
                                loc.pick("协作在线", "Live")
                            } else {
                                loc.pick("扫码协作", "QR Share")
                            }),
                    )
                    .when(sharing_online, |btn| {
                        btn.child(div().size(px(6.)).rounded_full().bg(s.pro.green))
                    })
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.sub_view = AgentSpaceSubView::TeamChannels;
                        wb.bridge
                            .send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
                        cx.notify();
                    })
            })
            .into_any_element();

        // Standard Kwork macOS titlebar — zero seams against sidebar or window chrome!
        let toolbar = self.workspace_toolbar(
            loc.pick("智能体空间", "Agent Space"),
            Some(toolbar_actions),
            &s,
            window,
        );

        let nav_tabs = SelectionStrip::options(
            "agent-space-subtabs",
            loc.pick("空间分区", "Space sections"),
            Group::Tabs,
            [
                (AgentSpaceSubView::Board, loc.pick("任务", "Tasks")),
                (AgentSpaceSubView::Squads, loc.pick("团队", "Teams")),
                (AgentSpaceSubView::Playbooks, loc.pick("规范", "Standards")),
                (AgentSpaceSubView::TeamChannels, loc.pick("成员", "Members")),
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

        let right_controls: Option<AnyElement> = match self.agent_space_ui.sub_view {
            AgentSpaceSubView::Board => {
                let view_strip = SelectionStrip::options(
                    "space-board-layout",
                    loc.pick("视图", "Layout"),
                    Group::Choices,
                    [
                        (BoardPresentation::Focus4, loc.pick("看板", "Board")),
                        (BoardPresentation::List, loc.pick("列表", "List")),
                        (BoardPresentation::Kanban6, loc.pick("全流程", "6-Col")),
                    ],
                    self.agent_space_ui.board_mode,
                    &s,
                    cx,
                    |wb, mode, _, cx| {
                        wb.agent_space_ui.board_mode = mode;
                        cx.notify();
                    },
                );
                let queued_ready = self
                    .agent_space
                    .issues
                    .iter()
                    .filter(|i| {
                        i.column == IssueColumn::Queued
                            && !self.agent_space.is_blocked_by_dependencies(i)
                    })
                    .count();
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(self.agent_space.has_demo_issues(), |row| {
                            row.child(
                                text_button_sm(
                                    "space-clear-demo",
                                    loc.pick("清空示例", "Clear demo"),
                                    &s,
                                )
                                .on_press(cx, |wb, window, cx| {
                                    wb.agent_space.clear_demo_issues();
                                    wb.select_agent_space_issue(None, window, cx);
                                    wb.persist_and_sync_agent_space();
                                }),
                            )
                        })
                        .when(queued_ready > 0, |row| {
                            row.child(
                                soft_button_sm(
                                    "space-claim-queued",
                                    format!(
                                        "{} ({queued_ready})",
                                        loc.pick("开始排队", "Start queued")
                                    ),
                                    &s,
                                )
                                .on_press(cx, |wb, _, cx| wb.claim_next_agent_space_queued(cx)),
                            )
                        })
                        .when(!compact && !self.agent_space.issues.is_empty(), |row| {
                            row.child(div().w(px(210.)).child(
                                self.collection_search_field(
                                    self.agent_space_ui.search_editor.clone(),
                                    &s,
                                    cx,
                                ),
                            ))
                        })
                        .when(!self.agent_space.issues.is_empty(), |row| {
                            row.child(view_strip)
                        })
                        .into_any_element(),
                )
            }
            AgentSpaceSubView::Squads => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(self.agent_space.squads.len() < 3, |row| {
                        row.child(
                            soft_button_sm(
                                "space-add-starter-teams",
                                loc.pick("补充默认流程", "Add defaults"),
                                &s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.agent_space.install_starter_teams();
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }),
                        )
                    })
                    .child(
                        primary_button_sm(
                            "space-new-squad-btn",
                            loc.pick("新建流程", "New workflow"),
                            &s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.agent_space_ui.squad_creator_open =
                                !wb.agent_space_ui.squad_creator_open;
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            ),
            AgentSpaceSubView::Playbooks => Some(
                primary_button_sm("space-new-pb-btn", loc.pick("新建规范", "New standard"), &s)
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.skill_source_issue_id = None;
                        wb.agent_space_ui.skill_drawer_open = !wb.agent_space_ui.skill_drawer_open;
                        cx.notify();
                    })
                    .into_any_element(),
            ),
            AgentSpaceSubView::TeamChannels => Some(
                soft_button_sm(
                    "space-open-schedules",
                    loc.pick("定时任务", "Schedules"),
                    &s,
                )
                .child(pro_icon(ProIcon::Clock, ICON_XS, s.muted))
                .on_press(cx, |wb, _, cx| {
                    wb.toggle_settings(SettingsTab::Schedules, cx);
                })
                .into_any_element(),
            ),
        };

        let subbar = div()
            .w_full()
            .px(px(if compact { 16. } else { 24. }))
            .pt(px(4.))
            .pb(px(10.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.))
            .child(nav_tabs)
            .when_some(right_controls, |row, right| row.child(right));

        let (sub_key, body) = match self.agent_space_ui.sub_view {
            AgentSpaceSubView::Board => (
                "space-board",
                self.render_space_board_view(avail_w, elapsed_ms, &s, window, cx),
            ),
            AgentSpaceSubView::Squads => (
                "space-teams",
                self.render_space_teams_view(avail_w, elapsed_ms, &s, window, cx),
            ),
            AgentSpaceSubView::Playbooks => (
                "space-standards",
                self.render_space_playbooks_view(avail_w, &s, window, cx),
            ),
            AgentSpaceSubView::TeamChannels => (
                "space-members",
                self.render_space_members_view(avail_w, &s, window, cx),
            ),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(toolbar)
            .child(subbar)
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

    // ── View 1: 任务 (KUI Pro Kanban + Quick Composer + Docked Inspector) ────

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
        let compact = avail_w < 780.;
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

        let filtered: Vec<SpaceIssue> = self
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

        let insp_w = if has_selected {
            (if avail_w < 1100. { 360.0_f32 } else { 420.0_f32 }).min((avail_w - 24.).max(220.))
        } else {
            0.
        };
        let board_avail_w = (avail_w - insp_w).max(0.);
        let quick_compact = compact || (has_selected && board_avail_w < 540.);
        let quick_bar = self.render_quick_create_bar(quick_compact, s, window, cx);

        let main_area = if self.agent_space.issues.is_empty() {
            self.render_board_empty_state(quick_bar, s, window, cx)
        } else {
            let board_content: AnyElement = if !query.is_empty() && filtered.is_empty() {
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_UI))
                            .text_color(s.muted)
                            .child(if zh {
                                format!("未找到与「{query}」相关的任务")
                            } else {
                                format!("No tasks matching \"{query}\"")
                            }),
                    )
                    .child(
                        soft_button_sm("space-clear-search", loc.pick("清除搜索", "Clear search"), s)
                            .on_press(cx, |wb, win, cx| {
                                wb.agent_space_ui
                                    .search_editor
                                    .update(cx, |ed, cx| ed.set_value("", win, cx));
                                cx.notify();
                            }),
                    )
                    .into_any_element()
            } else {
                match self.agent_space_ui.board_mode {
                    BoardPresentation::Focus4 => self
                        .render_kui_focus_board(&filtered, compact || has_selected, elapsed_ms, s, cx)
                        .into_any_element(),
                    BoardPresentation::List => self
                        .render_kui_list_view(&filtered, elapsed_ms, s, cx)
                        .into_any_element(),
                    BoardPresentation::Kanban6 => self
                        .render_kui_6col_board(&filtered, elapsed_ms, s, cx)
                        .into_any_element(),
                }
            };

            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .when(self.agent_space_ui.drag_active, |d| d.cursor_grabbing())
                .child(
                    div()
                        .flex_none()
                        .px(px(if compact { 12. } else { 20. }))
                        .pt(px(14.))
                        .pb(px(10.))
                        .child(quick_bar),
                )
                .child(board_content)
                .into_any_element()
        };

        let mut split = div()
            .size_full()
            .flex()
            .min_h_0()
            .overflow_hidden()
            .child(main_area);

        if has_selected
            && let Some(selected_id) = self.agent_space_ui.selected_issue_id
            && let Some(issue) = self
                .agent_space
                .issues
                .iter()
                .find(|i| i.id == selected_id)
                .cloned()
        {
            split = split.child(self.render_kui_inspector(&issue, avail_w, elapsed_ms, s, window, cx));
        }

        split.into_any_element()
    }

    /// Clean, understated Kwork-style empty state matching `ui_inbox_tasks.rs` & `assistant_home.rs`.
    fn render_board_empty_state(
        &self,
        quick_bar: Div,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;

        let mut chips = div()
            .w_full()
            .max_w(px(720.))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(8.));

        for starter in &QUICK_STARTERS {
            let label = if zh { starter.label_zh } else { starter.label_en };
            let prompt = if zh { starter.prompt_zh } else { starter.prompt_en };
            let icon = starter.icon;
            chips = chips.child(
                Tactile::soft(format!("space-chip-{}", starter.id), s)
                    .fills(s.card, pro_mix_color(s.card, s.ink, 0.04))
                    .outlined(s.line, s.line_strong)
                    .h(px(32.))
                    .px(px(12.))
                    .radius(R_PILL)
                    .gap(px(7.))
                    .child(icon.render(14., s.muted))
                    .child(
                        div()
                            .text_size(s.font_size(FS_CONTROL))
                            .text_color(s.ink)
                            .child(label),
                    )
                    .on_press(cx, move |wb, win, cx| {
                        wb.agent_space_ui.new_issue_assignee = IssueAssignee::Unassigned;
                        wb.agent_space_ui.quick_editor.update(cx, |ed, cx| {
                            ed.set_value(prompt, win, cx);
                            ed.focus(win, cx);
                        });
                        cx.notify();
                    }),
            );
        }

        div()
            .id("space-empty-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .min_h_full()
                    .px(px(28.))
                    .py(px(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(18.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(38.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(s.line)
                                    .bg(s.card)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(pro_icon(ProIcon::Grid, 18., s.muted)),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TITLE))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(loc.pick("智能体空间", "Agent Space")),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(s.font_size(FS_UI))
                                    .text_color(s.muted)
                                    .child(loc.pick(
                                        "在这里分配任务给成员与 AI 助手，跟进状态并沉淀团队规范。",
                                        "Assign tasks to teammates and AI assistants, track progress, and save team standards.",
                                    )),
                            ),
                    )
                    .child(div().w_full().max_w(px(720.)).child(quick_bar))
                    .child(chips)
                    .child(
                        div().pt(px(4.)).child(
                            text_button_sm(
                                "space-load-demo",
                                loc.pick("加载 3 条示例任务", "Load 3 sample tasks"),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                let zh = wb.ui_locale == UiLocale::Zh;
                                if wb.agent_space.seed_friendly_demo_showcase(zh) > 0 {
                                    wb.persist_and_sync_agent_space();
                                }
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// Quiet, crisp inline quick-create bar with click-to-focus Editor & smart routing pill.
    fn render_quick_create_bar(
        &self,
        compact: bool,
        s: &StudioPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let draft = self.agent_space_ui.quick_editor.read(cx).value().to_string();
        let focused = self.agent_space_ui.quick_editor.read(cx).focus.is_focused(window);
        let smart_rec = self.agent_space.smart_route_intent(&draft, zh);
        let is_auto = self.agent_space_ui.new_issue_assignee == IssueAssignee::Unassigned;
        let active_assignee = if is_auto {
            smart_rec.assignee.clone()
        } else {
            self.agent_space_ui.new_issue_assignee.clone()
        };
        let route_text = if is_auto {
            format!("{} {}", loc.pick("自动：", "Auto:"), smart_rec.display_label)
        } else {
            self.friendly_assignee_label(&active_assignee, zh)
        };

        let picker_open = self.agent_space_ui.composer_picker_open;
        let options_open = self.agent_space_ui.composer_options_open;
        let quick_ed = self.agent_space_ui.quick_editor.clone();

        let picker_body = {
            let mut row = div()
                .pt(px(10.))
                .mt(px(8.))
                .border_t_1()
                .border_color(s.line_soft)
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.));
            row = row.child(
                Tactile::soft("space-pick-auto", s)
                    .h(px(26.))
                    .px(px(9.))
                    .radius(R_CTRL)
                    .lit(is_auto)
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.ink)
                            .child(loc.pick("自动匹配", "Auto-assign")),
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
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_CTRL)
                        .gap(px(6.))
                        .lit(active)
                        .child(div().size(px(6.5)).rounded_full().bg(rgb(sq.color_rgb)))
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
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_CTRL)
                        .gap(px(6.))
                        .lit(active)
                        .child(pro_agent_avatar(&ag.id, rgb(ag.color_rgb).into(), 14., false, 0., cx))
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
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_CTRL)
                        .gap(px(6.))
                        .lit(active)
                        .child(pro_person_avatar(&m.name, 14., false, None, cx))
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

        let machines = self.agent_space.available_machines(&self.remote_infra);
        let options_body = {
            let mut opt = div()
                .pt(px(10.))
                .mt(px(8.))
                .border_t_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(self.agent_space_ui.new_issue_desc.clone());

            let mut row = div().flex().flex_wrap().items_center().gap(px(6.));
            row = row.child(
                Tactile::soft("space-opt-prio", s)
                    .h(px(26.))
                    .px(px(9.))
                    .radius(R_CTRL)
                    .gap(px(6.))
                    .child(render_priority_bars(self.agent_space_ui.new_issue_priority, s))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.ink)
                            .child(format!(
                                "{}：{}",
                                loc.pick("优先级", "Priority"),
                                self.agent_space_ui.new_issue_priority.label(zh)
                            )),
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.new_issue_priority =
                            wb.agent_space_ui.new_issue_priority.next();
                        cx.notify();
                    }),
            );
            row = row.child(
                Tactile::soft("space-opt-wt", s)
                    .h(px(26.))
                    .px(px(9.))
                    .radius(R_CTRL)
                    .gap(px(5.))
                    .lit(self.agent_space_ui.new_issue_worktree)
                    .child(pro_icon(ProIcon::GitBranch, ICON_XS, s.muted))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.ink)
                            .child(loc.pick("独立分支隔离 (Worktree)", "Git Worktree isolation")),
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.agent_space_ui.new_issue_worktree =
                            !wb.agent_space_ui.new_issue_worktree;
                        cx.notify();
                    }),
            );
            if machines.len() > 1 {
                for (ix, m) in machines.iter().enumerate() {
                    let mc = m.clone();
                    row = row.child(
                        Tactile::soft(format!("space-opt-m-{ix}"), s)
                            .h(px(26.))
                            .px(px(9.))
                            .radius(R_CTRL)
                            .lit(self.agent_space_ui.new_issue_machine == *m)
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.ink)
                                    .child(m.badge(zh)),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                wb.agent_space_ui.new_issue_machine = mc.clone();
                                cx.notify();
                            }),
                    );
                }
            }
            opt = opt.child(row);
            opt.into_any_element()
        };

        div()
            .w_full()
            .px(px(14.))
            .py(px(10.))
            .rounded(px(12.))
            .bg(s.card)
            .border_1()
            .border_color(if focused { s.line_strong } else { s.line })
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("space-quick-input-area")
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_, _, win, cx| {
                                    quick_ed.update(cx, |ed, cx| ed.focus(win, cx));
                                }),
                            )
                            .child(pro_icon(ProIcon::Plus, 15., s.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(21.))
                                    .child(self.agent_space_ui.quick_editor.clone()),
                            ),
                    )
                    .when(!compact, |row| {
                        row.child(
                            Tactile::ghost("space-route-btn", s)
                                .min_w_0()
                                .max_w(px(148.))
                                .h(px(26.))
                                .px(px(8.))
                                .radius(R_CTRL)
                                .gap(px(5.))
                                .lit(picker_open)
                                .child(self.render_assignee_avatar(
                                    &active_assignee,
                                    14.,
                                    false,
                                    0.,
                                    s,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(route_text),
                                )
                                .child(div().flex_none().child(pro_icon(ProIcon::ChevronDown, 11., s.faint)))
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.composer_picker_open =
                                        !wb.agent_space_ui.composer_picker_open;
                                    wb.agent_space_ui.composer_options_open = false;
                                    cx.notify();
                                }),
                        )
                    })
                    .child(
                        icon_button_sm(
                            "space-more-opts",
                            ProIcon::Sliders,
                            loc.pick("更多选项", "Options"),
                            s,
                        )
                        .lit(options_open)
                        .on_press(cx, |wb, _, cx| {
                            wb.agent_space_ui.composer_options_open =
                                !wb.agent_space_ui.composer_options_open;
                            wb.agent_space_ui.composer_picker_open = false;
                            cx.notify();
                        }),
                    )
                    .when(!compact, |row| {
                        row.child(
                            text_button_sm("space-plan-btn", loc.pick("待办", "To do"), s)
                                .on_press(cx, |wb, win, cx| {
                                    wb.submit_quick_agent_space_task(false, win, cx);
                                }),
                        )
                    })
                    .child(
                        primary_button_sm("space-hero-submit", loc.pick("开始", "Start"), s)
                            .on_press(cx, |wb, win, cx| {
                                wb.submit_quick_agent_space_task(true, win, cx);
                            }),
                    ),
            )
            .child(pro_fold(
                "space-picker-fold",
                picker_open,
                104.,
                0.,
                move || picker_body,
            ))
            .child(pro_fold(
                "space-opts-fold",
                options_open,
                136.,
                0.,
                move || options_body,
            ))
    }

    /// KUI `kanban.rs`-grade 4-Column Board with crisp hairline cards & real pointer drag-and-drop.
    fn render_kui_focus_board(
        &self,
        issues: &[SpaceIssue],
        narrow: bool,
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let zh = self.ui_locale == UiLocale::Zh;
        let frame_bg = if s.dark {
            hsla(0., 0., 1., 0.03)
        } else {
            hsla(0., 0., 0., 0.022)
        };
        let drag_id = self.agent_space_ui.dragging_issue_id;
        let drag_lane = self.agent_space_ui.drag_target_lane;
        let drag_active = self.agent_space_ui.drag_active && drag_id.is_some();
        self.agent_space_ui.lane_bounds.borrow_mut().clear();

        let mut board = div()
            .id("space-kui-board-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(if narrow { 12. } else { 20. }))
            .pb(px(16.))
            .flex()
            .items_stretch()
            .gap(px(10.))
            .overflow_x_scroll();

        for lane in FocusLane::ALL {
            let lane_issues: Vec<&SpaceIssue> = issues
                .iter()
                .filter(|i| i.column.focus_lane() == lane)
                .collect();
            let is_drop_target = drag_active && drag_lane == Some(lane);
            let lane_bounds_sink = self.agent_space_ui.lane_bounds.clone();
            let lane_bounds_probe = canvas(
                |bounds, _, _| bounds,
                move |bounds, _, _, _| {
                    lane_bounds_sink.borrow_mut().push((lane, bounds));
                },
            )
            .absolute()
            .inset_0();

            let col_head = div()
                .h(px(36.))
                .px(px(8.))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(render_lane_mark(lane, s))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if lane == FocusLane::NeedsYou && !lane_issues.is_empty()
                                {
                                    s.pro.amber_ink
                                } else {
                                    s.muted
                                })
                                .child(lane.label(zh)),
                        ),
                )
                .child(
                    div()
                        .min_w(px(20.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded(px(6.))
                        .bg(s.soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_TAG))
                        .text_color(s.muted)
                        .child(lane_issues.len().to_string()),
                );

            let mut cards_list = div()
                .id(SharedString::from(format!("space-lane-cards-{lane:?}")))
                .flex_1()
                .min_h_0()
                .pb(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .overflow_y_scroll();

            if is_drop_target {
                cards_list = cards_list.child(
                    div()
                        .mx(px(4.))
                        .my(px(2.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().size(px(6.)).rounded_full().bg(s.pro.accent_info))
                        .child(div().flex_1().h(px(2.5)).rounded_full().bg(s.pro.accent_info))
                        .child(div().size(px(6.)).rounded_full().bg(s.pro.accent_info)),
                );
            }

            if lane_issues.is_empty() {
                cards_list = cards_list.child(
                    div()
                        .px(px(10.))
                        .py(px(10.))
                        .text_size(s.font_size(FS_META))
                        .text_color(if is_drop_target {
                            s.pro.accent_info
                        } else {
                            s.faint
                        })
                        .child(if is_drop_target {
                            self.ui_locale
                                .pick("松开以放入此列", "Release to drop here")
                        } else {
                            lane.empty_hint(zh)
                        }),
                );
            } else {
                for issue in lane_issues {
                    cards_list = cards_list.child(self.render_kui_card(
                        issue,
                        lane,
                        drag_active && drag_id == Some(issue.id),
                        elapsed_ms,
                        s,
                        cx,
                    ));
                }
            }

            board = board.child(
                div()
                    .id(SharedString::from(format!("space-lane-{lane:?}")))
                    .relative()
                    .flex_1()
                    .min_w(px(if narrow { 236. } else { 244. }))
                    .min_h_0()
                    .p(px(4.))
                    .rounded(px(14.))
                    .bg(if is_drop_target {
                        s.pro.accent_info.opacity(if s.dark { 0.09 } else { 0.06 })
                    } else {
                        frame_bg
                    })
                    .border_1()
                    .border_color(if is_drop_target {
                        s.pro.accent_info.opacity(if s.dark { 0.48 } else { 0.42 })
                    } else {
                        transparent_black()
                    })
                    .flex()
                    .flex_col()
                    .child(lane_bounds_probe)
                    .child(col_head)
                    .child(cards_list),
            );
        }

        div().flex_1().min_h_0().w_full().flex().child(board)
    }

    /// Exact KUI `kanban.rs` card craft: flat crisp hairline card, uniform 2-line preview,
    /// non-bubbling sibling footer action, and drag handle support.
    fn render_kui_card(
        &self,
        issue: &SpaceIssue,
        lane: FocusLane,
        is_dragging: bool,
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let issue_id = issue.id;
        let selected = self.agent_space_ui.selected_issue_id == Some(issue_id);
        let is_running = issue.column == IssueColumn::InProgress;
        let is_human = matches!(issue.assignee, IssueAssignee::Human { .. });
        let assignee_name = self.friendly_assignee_label(&issue.assignee, zh);
        let age = localized_relative_age(Some(issue.updated_ms), now_epoch_ms(), loc);

        let stage_info = if let IssueAssignee::Squad { squad_id } = issue.assignee {
            self.agent_space
                .squads
                .iter()
                .find(|sq| sq.id == squad_id)
                .and_then(|sq| {
                    let total = sq.stages.len().max(1);
                    let cur = issue.current_stage_idx.min(total - 1);
                    sq.stages
                        .get(cur)
                        .map(|st| format!("{} {}/{}", st.name, cur + 1, total))
                })
        } else {
            None
        };

        let preview: (String, bool) = if issue.column == IssueColumn::Blocked {
            let blockers = self.agent_space.unresolved_blockers(issue);
            if !blockers.is_empty() {
                (
                    format!("{} {}", loc.pick("等待前置任务：", "Blocked by:"), blockers.join(", ")),
                    true,
                )
            } else {
                (
                    issue
                        .last_error
                        .as_deref()
                        .unwrap_or(loc.pick("执行遇到问题，可查看详情重试", "Needs attention"))
                        .to_owned(),
                    true,
                )
            }
        } else if let Some(ref summary) = issue.last_output_summary {
            (summary.replace('\n', " "), false)
        } else if !issue.description.is_empty() {
            (issue.description.replace('\n', " "), false)
        } else {
            (
                loc.pick("暂无补充说明", "No description").to_owned(),
                false,
            )
        };
        let preview_is_empty = issue.last_output_summary.is_none()
            && issue.description.is_empty()
            && issue.column != IssueColumn::Blocked;

        // Sibling contextual action (never nested inside card open click -> zero bubbling!)
        let action_el: Option<AnyElement> = match lane {
            FocusLane::NeedsYou if issue.column == IssueColumn::InReview => Some(
                Tactile::soft(format!("card-ok-{issue_id}"), s)
                    .fills(s.pro.green_soft, s.pro.green_soft)
                    .h(px(22.))
                    .px(px(8.))
                    .radius(R_SM)
                    .ink(s.pro.green_ink, s.pro.green_ink)
                    .child(
                        div()
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .child(loc.pick("通过", "Approve")),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.approve_agent_space_issue(issue_id, cx);
                    })
                    .into_any_element(),
            ),
            FocusLane::NeedsYou => Some(
                soft_button_sm(format!("card-retry-{issue_id}"), loc.pick("重试", "Retry"), s)
                    .h(px(22.))
                    .px(px(8.))
                    .on_press(cx, move |wb, _, cx| {
                        wb.start_or_dispatch_space_issue(issue_id, cx);
                    })
                    .into_any_element(),
            ),
            FocusLane::UpNext => Some(
                soft_button_sm(format!("card-go-{issue_id}"), loc.pick("开始", "Start"), s)
                    .h(px(22.))
                    .px(px(8.))
                    .on_press(cx, move |wb, _, cx| {
                        wb.start_or_dispatch_space_issue(issue_id, cx);
                    })
                    .into_any_element(),
            ),
            FocusLane::Active if is_human => Some(
                soft_button_sm(format!("card-done-{issue_id}"), loc.pick("完成", "Done"), s)
                    .h(px(22.))
                    .px(px(8.))
                    .on_press(cx, move |wb, _, cx| {
                        wb.approve_agent_space_issue(issue_id, cx);
                    })
                    .into_any_element(),
            ),
            FocusLane::Delivered if issue.compounded_skill_slug.is_none() => {
                let snap = issue.clone();
                Some(
                    text_button_sm(
                        format!("card-save-std-{issue_id}"),
                        loc.pick("存为规范", "Save rule"),
                        s,
                    )
                    .h(px(22.))
                    .px(px(6.))
                    .on_press(cx, move |wb, _, cx| {
                        let (title, desc, body) = draft_skill_from_issue(&snap);
                        let name = if wb.ui_locale == UiLocale::Zh {
                            format!("规范 · {}", truncate_chars(&snap.title, 18))
                        } else {
                            title
                        };
                        wb.save_team_playbook(name, desc, body, Some(issue_id), true, cx);
                    })
                    .into_any_element(),
                )
            }
            _ => None,
        };

        let footer_left = if let Some(ref st) = stage_info
            && lane == FocusLane::Active
        {
            format!("{st} · {assignee_name}")
        } else {
            format!("{assignee_name} · {age}")
        };

        let card_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let card_bounds_down = card_bounds.clone();
        let card_bounds_probe = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| {
                card_bounds.set(bounds);
            },
        )
        .absolute()
        .inset_0();

        // Top selectable body (entire card surface including footer opens inspector or starts drag!)
        let clickable_body = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .min_h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.render_assignee_avatar(
                        &issue.assignee,
                        16.,
                        is_running && !is_human,
                        elapsed_ms,
                        s,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_CONTROL))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(issue.title.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(mono_font(cx))
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(issue.key.clone()),
                    ),
            )
            .child(
                div()
                    .ml(px(24.))
                    .h(px(36.))
                    .overflow_hidden()
                    .text_size(s.font_size(FS_META))
                    .line_height(px(18.))
                    .text_color(if preview.1 {
                        s.pro.red_ink
                    } else if preview_is_empty {
                        s.faint
                    } else {
                        s.muted
                    })
                    .child(preview.0),
            );

        let footer_row = div()
            .ml(px(24.))
            .mt(px(4.))
            .min_h(px(22.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(
                        matches!(issue.priority, IssuePriority::High | IssuePriority::Urgent),
                        |r| r.child(render_priority_bars(issue.priority, s)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(footer_left),
                    )
                    .when(!issue.comments.is_empty(), |r| {
                        r.child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(pro_svg("0 0 24 24", SVG_COMMENT_BUBBLE, 11., s.faint))
                                .child(issue.comments.len().to_string()),
                        )
                    }),
            )
            .when_some(action_el, |row, act| {
                row.child(
                    div()
                        .flex_none()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(act),
                )
            });

        div()
            .id(SharedString::from(format!("space-focus-card-{issue_id}")))
            .relative()
            .pt(px(11.))
            .pb(px(9.))
            .px(px(13.))
            .rounded(px(10.))
            .map(|d| {
                if self.agent_space_ui.drag_active {
                    d.cursor_grabbing()
                } else {
                    d.cursor_grab()
                }
            })
            .on_click(cx.listener(move |wb, _, win, cx| {
                if std::mem::take(&mut wb.agent_space_ui.suppress_next_card_click) {
                    return;
                }
                wb.cancel_kanban_drag(cx);
                wb.select_agent_space_issue(Some(issue_id), win, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                    gpui_kit::component::GlobalState::suppress_text_selection(cx);
                    let b = card_bounds_down.get();
                    let grab_offset = if f32::from(b.size.width) > 40. {
                        point(ev.position.x - b.origin.x, ev.position.y - b.origin.y)
                    } else {
                        point(px(124.), px(28.))
                    };
                    wb.agent_space_ui.dragging_issue_id = Some(issue_id);
                    wb.agent_space_ui.drag_start_pos = Some(ev.position);
                    wb.agent_space_ui.drag_cursor_pos = Some(ev.position);
                    wb.agent_space_ui.drag_grab_offset = grab_offset;
                    wb.agent_space_ui.drag_card_w = if f32::from(b.size.width) > 40. {
                        f32::from(b.size.width)
                    } else {
                        256.
                    };
                    wb.agent_space_ui.drag_active = false;
                    wb.agent_space_ui.drag_target_lane = None;
                    wb.agent_space_ui.drag_target_col = None;
                    wb.agent_space_ui.suppress_next_card_click = false;
                    cx.notify();
                }),
            )
            .bg(if is_dragging {
                s.soft.opacity(if s.dark { 0.52 } else { 0.72 })
            } else {
                s.card
            })
            .border_1()
            .border_color(if is_dragging {
                s.pro.accent_info.opacity(0.45)
            } else if selected {
                s.line_strong
            } else {
                s.line
            })
            .when(!is_dragging, |d| d.hover(|st| st.border_color(s.line_strong)))
            .flex()
            .flex_col()
            .child(card_bounds_probe)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .when(is_dragging, |d| d.opacity(0.24))
                    .child(clickable_body)
                    .child(footer_row),
            )
    }

    fn render_kui_6col_board(
        &self,
        issues: &[SpaceIssue],
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let zh = self.ui_locale == UiLocale::Zh;
        let frame_bg = if s.dark {
            hsla(0., 0., 1., 0.03)
        } else {
            hsla(0., 0., 0., 0.022)
        };
        let drag_id = self.agent_space_ui.dragging_issue_id;
        let drag_col = self.agent_space_ui.drag_target_col;
        let drag_active = self.agent_space_ui.drag_active && drag_id.is_some();
        self.agent_space_ui.col_bounds.borrow_mut().clear();

        let board_6col_bounds_sink = self.agent_space_ui.board_6col_bounds.clone();
        let board_6col_bounds_probe = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| {
                board_6col_bounds_sink.set(bounds);
            },
        )
        .absolute()
        .inset_0();

        let mut board = div()
            .id("space-6col-scroll")
            .track_scroll(&self.agent_space_ui.board_6col_scroll)
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(20.))
            .pb(px(16.))
            .flex()
            .items_stretch()
            .gap(px(10.))
            .overflow_x_scroll();

        for col in IssueColumn::ALL {
            let col_issues: Vec<&SpaceIssue> =
                issues.iter().filter(|i| i.column == col).collect();
            let is_drop_target = drag_active && drag_col == Some(col);
            let col_bounds_sink = self.agent_space_ui.col_bounds.clone();
            let col_bounds_probe = canvas(
                |bounds, _, _| bounds,
                move |bounds, _, _, _| {
                    col_bounds_sink.borrow_mut().push((col, bounds));
                },
            )
            .absolute()
            .inset_0();
            let mut list = div()
                .id(SharedString::from(format!("space-6col-{col:?}")))
                .flex_1()
                .min_h_0()
                .pb(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .overflow_y_scroll();
            if is_drop_target {
                list = list.child(
                    div()
                        .mx(px(4.))
                        .my(px(2.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().size(px(6.)).rounded_full().bg(s.pro.accent_info))
                        .child(div().flex_1().h(px(2.5)).rounded_full().bg(s.pro.accent_info))
                        .child(div().size(px(6.)).rounded_full().bg(s.pro.accent_info)),
                );
            }
            if col_issues.is_empty() && is_drop_target {
                list = list.child(
                    div()
                        .px(px(10.))
                        .py(px(10.))
                        .text_size(s.font_size(FS_META))
                        .text_color(s.pro.accent_info)
                        .child(self.ui_locale.pick("松开以放入此列", "Release to drop here")),
                );
            }
            for issue in &col_issues {
                list = list.child(self.render_kui_card(
                    issue,
                    col.focus_lane(),
                    drag_active && drag_id == Some(issue.id),
                    elapsed_ms,
                    s,
                    cx,
                ));
            }
            board = board.child(
                div()
                    .relative()
                    .w(px(268.))
                    .flex_none()
                    .min_h_0()
                    .p(px(4.))
                    .rounded(px(14.))
                    .bg(if is_drop_target {
                        s.pro.accent_info.opacity(if s.dark { 0.09 } else { 0.06 })
                    } else {
                        frame_bg
                    })
                    .border_1()
                    .border_color(if is_drop_target {
                        s.pro.accent_info.opacity(if s.dark { 0.48 } else { 0.42 })
                    } else {
                        transparent_black()
                    })
                    .flex()
                    .flex_col()
                    .child(col_bounds_probe)
                    .child(
                        div()
                            .h(px(36.))
                            .px(px(8.))
                            .flex_none()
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.muted)
                                            .child(col.label(zh)),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w(px(20.))
                                    .h(px(18.))
                                    .px(px(5.))
                                    .rounded(px(6.))
                                    .bg(s.soft)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(col_issues.len().to_string()),
                            ),
                    )
                    .child(list),
            );
        }

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .child(board_6col_bounds_probe)
            .child(board)
    }

    fn render_kui_list_view(
        &self,
        issues: &[SpaceIssue],
        elapsed_ms: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let mut page = workspace_page().pt(px(4.)).pb(px(28.)).gap(px(18.));

        for lane in FocusLane::ALL {
            let group: Vec<&SpaceIssue> = issues
                .iter()
                .filter(|i| i.column.focus_lane() == lane)
                .collect();
            if group.is_empty() {
                continue;
            }
            let mut sec = div()
                .flex()
                .flex_col()
                .child(section_heading(lane.label(zh), Some(group.len()), s));

            for issue in group {
                let issue_id = issue.id;
                let selected = self.agent_space_ui.selected_issue_id == Some(issue_id);
                let is_running = issue.column == IssueColumn::InProgress
                    && !matches!(issue.assignee, IssueAssignee::Human { .. });
                sec = sec.child(
                    Tactile::ghost(format!("space-list-row-{issue_id}"), s)
                        .w_full()
                        .min_h(px(48.))
                        .px(px(8.))
                        .gap(px(12.))
                        .lit(selected)
                        .child(self.render_assignee_avatar(
                            &issue.assignee,
                            18.,
                            is_running,
                            elapsed_ms,
                            s,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_none()
                                .font_family(mono_font(cx))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(issue.key.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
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
                                .text_size(s.font_size(FS_META))
                                .text_color(s.faint)
                                .child(localized_relative_age(
                                    Some(issue.updated_ms),
                                    now_epoch_ms(),
                                    loc,
                                )),
                        )
                        .child(pro_icon(ProIcon::ChevronRight, 13., s.muted))
                        .on_press(cx, move |wb, win, cx| {
                            wb.select_agent_space_issue(Some(issue_id), win, cx);
                        }),
                );
            }
            page = page.child(sec);
        }

        div()
            .id("space-list-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(page)
            .into_any_element()
    }

    // ── Docked KUI Right-Hand Issue Inspector (Inline Edit + Sub-Tasks + Unified Activity) ──

    fn render_kui_inspector(
        &self,
        issue: &SpaceIssue,
        avail_w: f32,
        elapsed_ms: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let issue_id = issue.id;
        let is_running = issue.column == IssueColumn::InProgress
            && !matches!(issue.assignee, IssueAssignee::Human { .. });
        let dirty_edit = self
            .agent_space_ui
            .detail_title_editor
            .read(cx)
            .value()
            .trim()
            != issue.title.trim()
            || self
                .agent_space_ui
                .detail_desc_editor
                .read(cx)
                .value()
                .trim()
                != issue.description.trim();

        let top_bar = div()
            .h(px(44.))
            .px(px(16.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex_none()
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
                            .font_family(mono_font(cx))
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(issue.key.clone()),
                    )
                    .child(pro_badge(
                        issue.column.focus_lane().label(zh),
                        column_tone(issue.column),
                        true,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when_some(issue.linked_chat_id, |row, cid| {
                        row.child(
                            text_button_sm("insp-open-chat", loc.pick("打开对话", "Open chat"), s)
                                .on_press(cx, move |wb, win, cx| {
                                    wb.open_chat(cid, win, cx);
                                }),
                        )
                    })
                    .child(
                        icon_button_sm("insp-close", ProIcon::Close, loc.pick("关闭", "Close"), s)
                            .on_press(cx, |wb, win, cx| {
                                wb.select_agent_space_issue(None, win, cx);
                            }),
                    ),
            );

        // Editable title & description
        let title_ed = self.agent_space_ui.detail_title_editor.clone();
        let desc_ed = self.agent_space_ui.detail_desc_editor.clone();
        let edit_block = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .id("insp-title-wrap")
                    .px(px(6.))
                    .py(px(4.))
                    .mx(px(-6.))
                    .rounded(px(R_SM))
                    .hover(|st| st.bg(s.hover))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _, win, cx| {
                            title_ed.update(cx, |ed, cx| ed.focus(win, cx));
                        }),
                    )
                    .child(
                        div()
                            .h(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.agent_space_ui.detail_title_editor.clone()),
                    ),
            )
            .child(
                div()
                    .id("insp-desc-wrap")
                    .px(px(6.))
                    .py(px(5.))
                    .mx(px(-6.))
                    .rounded(px(R_SM))
                    .hover(|st| st.bg(s.hover))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _, win, cx| {
                            desc_ed.update(cx, |ed, cx| ed.focus(win, cx));
                        }),
                    )
                    .child(
                        div()
                            .h(px(21.))
                            .child(self.agent_space_ui.detail_desc_editor.clone()),
                    ),
            )
            .when(dirty_edit, |col| {
                col.child(
                    div().flex().justify_end().child(
                        primary_button_sm("insp-save-edit", loc.pick("保存修改", "Save"), s)
                            .on_press(cx, |wb, _, cx| wb.commit_selected_issue_edits(cx)),
                    ),
                )
            });

        // Quick 4-lane status strip
        let lane_strip = SelectionStrip::options(
            "insp-lane-strip",
            loc.pick("状态", "Status"),
            Group::Choices,
            [
                (FocusLane::NeedsYou, FocusLane::NeedsYou.label(zh)),
                (FocusLane::Active, FocusLane::Active.label(zh)),
                (FocusLane::UpNext, FocusLane::UpNext.label(zh)),
                (FocusLane::Delivered, FocusLane::Delivered.label(zh)),
            ],
            issue.column.focus_lane(),
            s,
            cx,
            move |wb, next_lane, _, cx| {
                wb.move_issue_to_lane(issue_id, next_lane, cx);
            },
        );

        // Deliverable & Review Decision Section
        let review_block = (issue.column == IssueColumn::InReview
            || issue.column == IssueColumn::Done
            || issue.last_output_summary.is_some())
        .then(|| {
            let is_pending = issue.column == IssueColumn::InReview;
            let issue_for_std = issue.clone();
            let mut box_el = div()
                .p(px(14.))
                .rounded(px(R_CARD))
                .bg(if is_pending {
                    s.pro.amber_soft.opacity(if s.dark { 0.42 } else { 0.6 })
                } else {
                    s.tray
                })
                .border_1()
                .border_color(if is_pending {
                    s.pro.amber.opacity(0.4)
                } else {
                    s.line
                })
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_pending { s.pro.amber_ink } else { s.ink })
                        .child(if is_pending {
                            loc.pick("等待确认", "Pending review")
                        } else {
                            loc.pick("执行摘要", "Outcome summary")
                        }),
                );

            if let Some(ref summary) = issue.last_output_summary {
                box_el = box_el.child(
                    div()
                        .p(px(10.))
                        .rounded(px(R_CTRL))
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line_soft)
                        .text_size(s.font_size(FS_META))
                        .line_height(s.line_height(18.))
                        .text_color(s.text)
                        .child(truncate_chars(summary, 520)),
                );
            }

            if is_pending {
                box_el = box_el
                    .child(editor_box(
                        "insp-rev-fb-box",
                        self.agent_space_ui.review_feedback_editor.clone(),
                        CTRL_H,
                        s,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                primary_button_sm("insp-ok", loc.pick("通过", "Approve"), s)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.approve_agent_space_issue(issue_id, cx);
                                    }),
                            )
                            .child(
                                soft_button_sm(
                                    "insp-revise",
                                    loc.pick("退回修改", "Request changes"),
                                    s,
                                )
                                .on_press(cx, |wb, win, cx| {
                                    wb.submit_selected_review_revision(win, cx);
                                }),
                            ),
                    );
            } else if issue.column == IssueColumn::Done && issue.compounded_skill_slug.is_none() {
                box_el = box_el.child(
                    div().flex().justify_end().child(
                        soft_button_sm("insp-to-std", loc.pick("存为团队规范", "Save as standard"), s)
                            .on_press(cx, move |wb, _, cx| {
                                let (title, desc, body) = draft_skill_from_issue(&issue_for_std);
                                let name = if wb.ui_locale == UiLocale::Zh {
                                    format!("规范 · {}", truncate_chars(&issue_for_std.title, 18))
                                } else {
                                    title
                                };
                                wb.save_team_playbook(name, desc, body, Some(issue_id), true, cx);
                            }),
                    ),
                );
            }
            box_el
        });

        // Assignee chips
        let mut assignees = div().flex().flex_wrap().gap(px(6.));
        for sq in &self.agent_space.squads {
            let sid = sq.id;
            let active = matches!(
                issue.assignee,
                IssueAssignee::Squad { squad_id } if squad_id == sid
            );
            assignees = assignees.child(
                Tactile::soft(format!("insp-sq-{sid}"), s)
                    .h(px(26.))
                    .px(px(8.))
                    .radius(R_CTRL)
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
                Tactile::soft(format!("insp-ag-{aid}"), s)
                    .h(px(26.))
                    .px(px(8.))
                    .radius(R_CTRL)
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
                Tactile::soft(format!("insp-hm-{mid}"), s)
                    .h(px(26.))
                    .px(px(8.))
                    .radius(R_CTRL)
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

        // Sub-issues with KUI `kanban.rs` spring bar & circular done checkboxes
        let done_subs = issue.sub_issues.iter().filter(|sub| sub.done).count();
        let total_subs = issue.sub_issues.len();
        let mut sub_sec = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.muted)
                            .child(loc.pick("子步骤", "Sub-tasks")),
                    )
                    .when(total_subs > 0, |r| {
                        r.child(
                            div()
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.muted)
                                .child(format!("{done_subs}/{total_subs}")),
                        )
                    }),
            )
            .when(total_subs > 0, |d| {
                d.child(pro_spring_bar(
                    format!("insp-sub-bar-{issue_id}"),
                    (done_subs as f32 / total_subs as f32).clamp(0., 1.),
                    4.,
                    2.,
                    s.soft,
                    s.pro.green_ink,
                ))
            });

        for sub in &issue.sub_issues {
            let sid = sub.id;
            let done = sub.done;
            sub_sec = sub_sec.child(
                Tactile::ghost(format!("insp-sub-{sid}"), s)
                    .h(px(30.))
                    .mx(px(-6.))
                    .px(px(6.))
                    .radius(R_SM)
                    .gap(px(9.))
                    .child(if done {
                        pro_svg("0 0 16 16", SVG_SUB_DONE, 15., s.pro.green_ink)
                    } else {
                        div()
                            .size(px(15.))
                            .rounded_full()
                            .border_1()
                            .border_color(s.line_strong)
                            .into_any_element()
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_CONTROL))
                            .text_color(if done { s.muted } else { s.ink })
                            .when(done, |d| d.line_through())
                            .child(sub.title.clone()),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        let _ = wb.agent_space.toggle_sub_issue(issue_id, sid);
                        wb.persist_and_sync_agent_space();
                        cx.notify();
                    }),
            );
        }
        sub_sec = sub_sec.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().child(editor_box(
                    "insp-sub-add-box",
                    self.agent_space_ui.sub_issue_editor.clone(),
                    30.,
                    s,
                    window,
                    cx,
                )))
                .child(
                    soft_button_sm("insp-sub-add-btn", loc.pick("添加", "Add"), s).on_press(
                        cx,
                        |wb, win, cx| wb.submit_selected_sub_issue(win, cx),
                    ),
                ),
        );

        // Unified Activity & Comments Timeline (exact `kanban.rs` style)
        let mut activity_sec = div()
            .pt(px(14.))
            .border_t_1()
            .border_color(s.line_soft)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.muted)
                    .child(loc.pick("讨论与记录", "Activity")),
            );

        for c in &issue.comments {
            activity_sec = activity_sec.child(
                div()
                    .p(px(11.))
                    .rounded(px(10.))
                    .bg(s.tray)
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
                                    .gap(px(7.))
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
                            .ml(px(23.))
                            .text_size(s.font_size(FS_META))
                            .line_height(s.line_height(18.))
                            .text_color(s.text)
                            .child(c.body.clone()),
                    ),
            );
        }

        for act in issue.activity.iter().rev().take(6) {
            activity_sec = activity_sec.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(s.muted)
                    .child(div().size(px(5.)).rounded_full().bg(s.faint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{} · {}", act.actor, act.summary)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(s.faint)
                            .child(localized_relative_age(
                                Some(act.created_ms),
                                now_epoch_ms(),
                                loc,
                            )),
                    ),
            );
        }

        activity_sec = activity_sec.child(
            div()
                .pt(px(4.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().child(editor_box(
                    "insp-comment-box",
                    self.agent_space_ui.comment_editor.clone(),
                    CTRL_H,
                    s,
                    window,
                    cx,
                )))
                .child(
                    primary_button_sm(
                        "insp-comment-send",
                        if is_running {
                            loc.pick("补充", "Steer")
                        } else {
                            loc.pick("发送", "Send")
                        },
                        s,
                    )
                    .on_press(cx, |wb, win, cx| wb.submit_selected_issue_comment(win, cx)),
                ),
        );

        // Collapsible Advanced / Engineering Controls
        let adv_open = self.agent_space_ui.inspector_advanced_open;
        let machines = self.agent_space.available_machines(&self.remote_infra);
        let others: Vec<(Uuid, String, String)> = self
            .agent_space
            .issues
            .iter()
            .filter(|o| o.id != issue_id)
            .take(5)
            .map(|o| (o.id, o.key.clone(), o.title.clone()))
            .collect();

        let adv_body = {
            let mut adv = div().pt(px(10.)).flex().flex_col().gap(px(10.));

            // Priority & Worktree & Machines
            let mut row = div().flex().flex_wrap().gap(px(6.));
            row = row.child(
                Tactile::soft("insp-prio-cycle", s)
                    .h(px(24.))
                    .px(px(8.))
                    .radius(R_CTRL)
                    .gap(px(5.))
                    .child(render_priority_bars(issue.priority, s))
                    .child(
                        div()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.ink)
                            .child(issue.priority.label(zh)),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        if let Some(it) = wb.agent_space.issues.iter_mut().find(|i| i.id == issue_id)
                        {
                            it.priority = it.priority.next();
                            wb.persist_and_sync_agent_space();
                            cx.notify();
                        }
                    }),
            );
            row = row.child(
                Tactile::soft("insp-wt-toggle", s)
                    .h(px(24.))
                    .px(px(8.))
                    .radius(R_CTRL)
                    .lit(issue.worktree_isolation)
                    .child(
                        div()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.ink)
                            .child("Worktree"),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        if let Some(it) = wb.agent_space.issues.iter_mut().find(|i| i.id == issue_id)
                        {
                            it.worktree_isolation = !it.worktree_isolation;
                            wb.persist_and_sync_agent_space();
                            cx.notify();
                        }
                    }),
            );
            for (ix, m) in machines.iter().enumerate() {
                let mc = m.clone();
                row = row.child(
                    Tactile::soft(format!("insp-m-{ix}"), s)
                        .h(px(24.))
                        .px(px(8.))
                        .radius(R_CTRL)
                        .lit(issue.target_machine == *m)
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
                                it.target_machine = mc.clone();
                                wb.persist_and_sync_agent_space();
                                cx.notify();
                            }
                        }),
                );
            }
            adv = adv.child(row);

            if !others.is_empty() {
                let mut deps = div().flex().flex_wrap().gap(px(5.));
                for (oid, okey, otitle) in others {
                    deps = deps.child(
                        Tactile::soft(format!("insp-dep-{oid}"), s)
                            .h(px(24.))
                            .px(px(8.))
                            .radius(R_CTRL)
                            .lit(issue.blocked_by.contains(&oid))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.ink)
                                    .child(format!("{okey} {}", truncate_chars(&otitle, 10))),
                            )
                            .on_press(cx, move |wb, _, cx| {
                                let actor = wb.agent_space.owner_name();
                                match wb.agent_space.toggle_dependency(issue_id, oid, &actor) {
                                    Ok(()) => {
                                        wb.persist_and_sync_agent_space();
                                        cx.notify();
                                    }
                                    Err(err) => wb.notify_warning(err.to_string(), cx),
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
                                .child(loc.pick("前置依赖", "Blocked by")),
                        )
                        .child(deps),
                );
            }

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
                                loc.pick("次退回", "revisions")
                            )),
                    )
                    .child(
                        danger_button_sm("insp-del", loc.pick("删除任务", "Delete"), s).on_press(
                            cx,
                            move |wb, win, cx| {
                                let actor = wb.agent_space.owner_name();
                                let woken = wb.agent_space.delete_issue(issue_id, &actor);
                                wb.select_agent_space_issue(None, win, cx);
                                wb.persist_and_sync_agent_space();
                                for wid in woken {
                                    wb.dispatch_agent_space_issue(wid, cx);
                                }
                                cx.notify();
                            },
                        ),
                    ),
            );
            adv.into_any_element()
        };

        let insp_w =
            (if avail_w < 1100. { 360.0_f32 } else { 420.0_f32 }).min((avail_w - 24.).max(220.));
        div()
            .w(px(insp_w))
            .flex_none()
            .h_full()
            .bg(s.card)
            .border_l_1()
            .border_color(s.line)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(top_bar)
            .child(
                div()
                    .id("space-insp-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(edit_block)
                    .child(lane_strip)
                    .when_some(review_block, |col, rb| col.child(rb))
                    .when(
                        matches!(issue.column, IssueColumn::Backlog | IssueColumn::Blocked),
                        |col| {
                            col.child(
                                primary_button_sm(
                                    "insp-start",
                                    loc.pick("开始执行", "Start task"),
                                    s,
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    wb.start_or_dispatch_space_issue(issue_id, cx);
                                }),
                            )
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.muted)
                                    .child(loc.pick("负责人", "Assignee")),
                            )
                            .child(assignees),
                    )
                    .child(sub_sec)
                    .child(activity_sec)
                    .child(
                        div()
                            .pt(px(10.))
                            .border_t_1()
                            .border_color(s.line_soft)
                            .flex()
                            .flex_col()
                            .child(
                                Tactile::ghost("insp-adv-toggle", s)
                                    .h(px(28.))
                                    .px(px(6.))
                                    .radius(R_SM)
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(loc.pick("高级选项", "Advanced")),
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
                            .child(pro_fold("insp-adv-fold", adv_open, 280., 0., move || adv_body)),
                    ),
            )
    }

    // ── View 2: 团队 (Workflow Pipelines + AI Assistants Roster) ─────────────

    fn render_space_teams_view(
        &self,
        avail_w: f32,
        elapsed_ms: f32,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let creator_open = self.agent_space_ui.squad_creator_open;

        let creator_body = {
            let mut s1_picks = div().flex().flex_wrap().gap(px(6.));
            let mut s2_picks = div().flex().flex_wrap().gap(px(6.));
            for ag in &self.agent_space.agents {
                let id1 = ag.id.clone();
                let id2 = ag.id.clone();
                let (role_title, _) = friendly_agent_persona(&ag.runtime_id, zh);
                s1_picks = s1_picks.child(
                    Tactile::soft(format!("sq-s1-{id1}"), s)
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_CTRL)
                        .lit(self.agent_space_ui.squad_stage1_agent == id1)
                        .child(div().text_size(s.font_size(FS_TAG)).text_color(s.ink).child(role_title))
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.squad_stage1_agent = id1.clone();
                            cx.notify();
                        }),
                );
                s2_picks = s2_picks.child(
                    Tactile::soft(format!("sq-s2-{id2}"), s)
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_CTRL)
                        .lit(self.agent_space_ui.squad_stage2_agent == id2)
                        .child(div().text_size(s.font_size(FS_TAG)).text_color(s.ink).child(role_title))
                        .on_press(cx, move |wb, _, cx| {
                            wb.agent_space_ui.squad_stage2_agent = id2.clone();
                            cx.notify();
                        }),
                );
            }
            div()
                .p(px(16.))
                .rounded(px(R_CARD))
                .bg(s.card)
                .border_1()
                .border_color(s.line)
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
                                .child(loc.pick("阶段 1 · 起草与执行", "Stage 1 · Execute")),
                        )
                        .child(s1_picks),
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
                                .child(loc.pick("阶段 2 · 审校与复核", "Stage 2 · Review")),
                        )
                        .child(s2_picks),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            text_button_sm("sq-cancel", loc.pick("取消", "Cancel"), s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space_ui.squad_creator_open = false;
                                    cx.notify();
                                }),
                        )
                        .child(
                            primary_button_sm("sq-save", loc.pick("创建流程", "Create"), s)
                                .on_press(cx, |wb, win, cx| {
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
                                            wb.ui_locale.pick("请输入流程名称", "Enter a name"),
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
                                            "自动完成起草与审校后提交人工确认。".into()
                                        } else {
                                            desc
                                        },
                                        leader_agent_id: s1.clone(),
                                        stages: vec![
                                            SquadStage {
                                                name: "起草执行".into(),
                                                agent_id: s1,
                                                instruction: "完成第一版产出并列出关键变更。".into(),
                                                require_review_gate: false,
                                            },
                                            SquadStage {
                                                name: "审校复核".into(),
                                                agent_id: s2,
                                                instruction: "检查逻辑、细节与边界风险并给出结论。".into(),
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
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui
                                        .squad_desc_input
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui.squad_creator_open = false;
                                    wb.persist_and_sync_agent_space();
                                    wb.notify_toast(format!("已创建流程「{name}」"), cx);
                                    cx.notify();
                                }),
                        ),
                )
                .into_any_element()
        };

        let mut workflows = div().flex().flex_col().gap(px(10.));
        for sq in &self.agent_space.squads {
            let sid = sq.id;
            let accent: Hsla = rgb(sq.color_rgb).into();
            let mut pipe = div().flex().flex_wrap().items_center().gap(px(8.));
            for (idx, st) in sq.stages.iter().enumerate() {
                let (role_title, _) = friendly_agent_persona(&st.agent_id, zh);
                if idx > 0 {
                    pipe = pipe.child(pro_icon(ProIcon::ArrowRight, 12., s.faint));
                }
                pipe = pipe.child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(s.tray)
                        .border_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(pro_agent_avatar(&st.agent_id, accent, 16., false, elapsed_ms, cx))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.ink)
                                .child(format!("{}. {} · {role_title}", idx + 1, st.name)),
                        ),
                );
            }
            pipe = pipe
                .child(pro_icon(ProIcon::ArrowRight, 12., s.faint))
                .child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(s.tray)
                        .border_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(pro_icon(ProIcon::Check, 12., s.pro.green_ink))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(loc.pick("人工确认", "Human review")),
                        ),
                );

            workflows = workflows.child(
                div()
                    .p(px(16.))
                    .rounded(px(R_CARD))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line)
                    .flex()
                    .flex_col()
                    .gap(px(12.))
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
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(div().size(px(8.)).rounded_full().bg(accent))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_UI))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(s.ink)
                                                    .child(sq.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(sq.description.clone()),
                                    ),
                            )
                            .child(
                                soft_button_sm(
                                    format!("wf-use-{sid}"),
                                    loc.pick("使用此流程", "Use workflow"),
                                    s,
                                )
                                .on_press(cx, move |wb, win, cx| {
                                    wb.agent_space_ui.new_issue_assignee =
                                        IssueAssignee::Squad { squad_id: sid };
                                    wb.agent_space_ui.sub_view = AgentSpaceSubView::Board;
                                    wb.agent_space_ui.quick_editor.update(cx, |ed, cx| {
                                        ed.focus(win, cx);
                                    });
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(pipe),
            );
        }

        // AI Assistants 2-column grid
        let machines = self.agent_space.available_machines(&self.remote_infra);
        let skills = self.merged_space_skills();
        let mut agents_grid = div().w_full().flex().flex_wrap().gap(px(10.));

        for ag in &self.agent_space.agents {
            let aid = ag.id.clone();
            let (role_title, tagline) = friendly_agent_persona(&ag.runtime_id, zh);
            let accent: Hsla = rgb(ag.color_rgb).into();
            let is_busy = ag.status == AgentPoolStatus::Busy;
            let is_online = ag.status != AgentPoolStatus::Offline;
            let expanded = self.agent_space_ui.expanded_agent_id.as_deref() == Some(&aid);
            let load = if ag.max_concurrent == 0 {
                0.
            } else {
                (ag.active_runs as f32 / ag.max_concurrent as f32).clamp(0., 1.)
            };

            let tune_body = {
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
                    .gap(px(8.))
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
                                            .child(loc.pick("并发上限", "Max concurrent")),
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
                                            .child(ag.max_concurrent.to_string()),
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
                                        ag.access_scope.label(zh),
                                        s,
                                    )
                                    .h(px(22.))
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
                        let mc = m.clone();
                        let aid_m = aid.clone();
                        m_row = m_row.child(
                            Tactile::soft(format!("ag-m-{aid_m}-{ix}"), s)
                                .h(px(22.))
                                .px(px(8.))
                                .radius(R_CTRL)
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
                                        a.machine = mc.clone();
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
                                .radius(R_CTRL)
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
            let aid_use = aid.clone();
            agents_grid = agents_grid.child(
                div()
                    .flex_1()
                    .min_w(px(300.))
                    .max_w_full()
                    .p(px(15.))
                    .rounded(px(R_CARD))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line)
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(if is_busy {
                                        crate::ui_motion::isolated_agent_avatar(
                                            SharedString::from(format!("space-team-av-{}", ag.id)),
                                            ag.id.clone(),
                                            accent,
                                            30.,
                                            true,
                                        )
                                    } else {
                                        pro_agent_avatar(&ag.id, accent, 30., false, elapsed_ms, cx)
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(s.font_size(FS_UI))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(s.ink)
                                                            .child(role_title),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .text_size(s.font_size(FS_TAG))
                                                            .text_color(s.faint)
                                                            .child(ag.display_name.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(s.font_size(FS_META))
                                                    .text_color(s.muted)
                                                    .child(tagline),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(6.5))
                                            .rounded_full()
                                            .bg(if is_busy {
                                                s.pro.accent_info
                                            } else if is_online {
                                                s.pro.green
                                            } else {
                                                s.faint
                                            }),
                                    )
                                    .child(
                                        div()
                                            .font_features(tnum_features())
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.muted)
                                            .child(format!(
                                                "{} {}/{}",
                                                ag.status.label(zh),
                                                ag.active_runs,
                                                ag.max_concurrent
                                            )),
                                    ),
                            ),
                    )
                    .child(pro_spring_bar(
                        format!("ag-load-{aid}"),
                        load,
                        3.,
                        1.5,
                        s.soft,
                        accent,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.faint)
                                    .child(format!(
                                        "{} {} · {}",
                                        ag.total_runs,
                                        loc.pick("次运行", "runs"),
                                        format_compact_tokens(ag.total_tokens)
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(is_online, |r| {
                                        r.child(
                                            text_button_sm(
                                                format!("ag-use-{aid_use}"),
                                                loc.pick("指派任务", "Assign"),
                                                s,
                                            )
                                            .on_press(cx, move |wb, win, cx| {
                                                wb.agent_space_ui.new_issue_assignee =
                                                    IssueAssignee::Agent {
                                                        agent_id: aid_use.clone(),
                                                    };
                                                wb.agent_space_ui.sub_view =
                                                    AgentSpaceSubView::Board;
                                                wb.agent_space_ui
                                                    .quick_editor
                                                    .update(cx, |ed, cx| ed.focus(win, cx));
                                                cx.notify();
                                            }),
                                        )
                                    })
                                    .child(
                                        text_button_sm(
                                            format!("ag-tune-{aid_toggle}"),
                                            loc.pick("配置", "Configure"),
                                            s,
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
                    .child(pro_fold(
                        format!("ag-fold-{aid}"),
                        expanded,
                        180.,
                        0.,
                        move || tune_body,
                    )),
            );
        }

        div()
            .id("space-teams-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                workspace_page()
                    .px(px(if avail_w < 600. { 16. } else { 28. }))
                    .pt(px(18.))
                    .child(pro_fold(
                        "space-sq-creator-fold",
                        creator_open,
                        360.,
                        0.,
                        move || creator_body,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(section_heading(
                                loc.pick("协作流程", "Workflows"),
                                Some(self.agent_space.squads.len()),
                                s,
                            ))
                            .child(workflows),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(section_heading(
                                loc.pick("AI 助手", "Assistants"),
                                Some(self.agent_space.agents.len()),
                                s,
                            ))
                            .child(agents_grid),
                    ),
            )
            .into_any_element()
    }

    // ── View 3: 规范 (KUI `settings_members` Stat Bar + `agent_skills` Cards) ──

    fn render_space_playbooks_view(
        &self,
        avail_w: f32,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let narrow = avail_w < 680.;
        let pulse = self.agent_space.optimization_pulse(zh);
        let pct = (pulse.first_pass_rate * 100.).round() as u32;
        let total_uses: u64 = self
            .agent_space
            .playbook_notes
            .iter()
            .map(|p| p.usage_count)
            .sum();
        let drawer_open = self.agent_space_ui.skill_drawer_open;

        // KUI `settings_members.rs` 3-column overview card
        let stats_bar = div()
            .rounded(px(12.))
            .bg(s.card)
            .border_1()
            .border_color(s.line)
            .flex()
            .when(narrow, |d| d.flex_col())
            .child(
                div()
                    .flex_1()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("一次通过率", "First-pass rate")),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_METRIC))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(format!("{pct}%")),
                    )
                    .child(div().mt(px(4.)).child(pro_spring_bar(
                        "std-pass-bar",
                        pulse.first_pass_rate,
                        4.,
                        2.,
                        s.soft,
                        s.pro.green_ink,
                    ))),
            )
            .child(
                div()
                    .flex_1()
                    .p(px(16.))
                    .when(narrow, |d| d.border_t_1().border_color(s.line))
                    .when(!narrow, |d| d.border_l_1().border_color(s.line))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("已启用规范", "Active standards")),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_METRIC))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(pulse.playbooks_count.to_string()),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(format!(
                                "{} {} {}",
                                loc.pick("累计自动应用", "Applied"),
                                total_uses,
                                loc.pick("次", "times")
                            )),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .p(px(16.))
                    .when(narrow, |d| d.border_t_1().border_color(s.line))
                    .when(!narrow, |d| d.border_l_1().border_color(s.line))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("待沉淀反馈", "Pending lessons")),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_METRIC))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(pulse.suggestions.len().to_string()),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(format!(
                                "{} {} · {} {}",
                                pulse.delivered_count,
                                loc.pick("项已完成", "done"),
                                pulse.total_revisions,
                                loc.pick("次修订", "revisions")
                            )),
                    ),
            );

        let drawer_body = div()
            .p(px(16.))
            .rounded(px(R_CARD))
            .bg(s.card)
            .border_1()
            .border_color(s.line)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(self.agent_space_ui.skill_name_input.clone())
            .child(self.agent_space_ui.skill_desc_input.clone())
            .child(self.agent_space_ui.skill_body_input.clone())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        text_button_sm("std-cancel", loc.pick("取消", "Cancel"), s).on_press(
                            cx,
                            |wb, _, cx| {
                                wb.agent_space_ui.skill_drawer_open = false;
                                cx.notify();
                            },
                        ),
                    )
                    .child(
                        primary_button_sm("std-save", loc.pick("保存并启用", "Save"), s)
                            .on_press(cx, |wb, win, cx| {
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
                                let src = wb.agent_space_ui.skill_source_issue_id;
                                if wb.save_team_playbook(title, when, body, src, true, cx) {
                                    wb.agent_space_ui.skill_source_issue_id = None;
                                    wb.agent_space_ui
                                        .skill_name_input
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui
                                        .skill_desc_input
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui
                                        .skill_body_input
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui.skill_drawer_open = false;
                                    cx.notify();
                                }
                            }),
                    ),
            )
            .into_any_element();

        let suggestions_section = (!pulse.suggestions.is_empty()).then(|| {
            let mut list = div().flex().flex_col().gap(px(8.));
            let count = pulse.suggestions.len();
            for sugg in pulse.suggestions {
                let is_rev = sugg.kind == OptimizationSuggestionKind::FromRevision;
                let s_save = sugg.clone();
                let s_edit = sugg.clone();
                list = list.child(
                    div()
                        .p(px(14.))
                        .rounded(px(10.))
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(220.))
                                .max_w_full()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.5))
                                                .rounded_full()
                                                .bg(if is_rev { s.pro.amber } else { s.pro.green }),
                                        )
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_CONTROL))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(s.ink)
                                                .child(sugg.headline),
                                        ),
                                )
                                .child(
                                    div()
                                        .pl(px(14.))
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(sugg.lesson_preview),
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
                                    .on_press(cx, move |wb, win, cx| {
                                        wb.agent_space_ui.skill_source_issue_id =
                                            Some(s_edit.issue_id);
                                        wb.agent_space_ui.skill_name_input.update(cx, |f, cx| {
                                            f.set_value(s_edit.draft_title.clone(), win, cx);
                                        });
                                        wb.agent_space_ui.skill_desc_input.update(cx, |f, cx| {
                                            f.set_value(s_edit.draft_when.clone(), win, cx);
                                        });
                                        wb.agent_space_ui.skill_body_input.update(cx, |f, cx| {
                                            f.set_value(s_edit.draft_body.clone(), win, cx);
                                        });
                                        wb.agent_space_ui.skill_drawer_open = true;
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    soft_button_sm(
                                        format!("sugg-save-{}", sugg.issue_id),
                                        loc.pick("存为规范", "Save standard"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.save_team_playbook(
                                            s_save.draft_title.clone(),
                                            s_save.draft_when.clone(),
                                            s_save.draft_body.clone(),
                                            Some(s_save.issue_id),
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
                .child(section_heading(
                    loc.pick("待沉淀反馈", "Lessons to save"),
                    Some(count),
                    s,
                ))
                .child(list)
        });

        let mut active_grid = div().w_full().flex().flex_wrap().gap(px(10.));
        for pb in &self.agent_space.playbook_notes {
            let slug = pb.slug.clone();
            let applied = pb.apply_to_all;
            active_grid = active_grid.child(
                div()
                    .flex_1()
                    .min_w(px(280.))
                    .max_w_full()
                    .p(px(14.))
                    .rounded(px(10.))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line)
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        SkillCardGlyph::from_name(&pb.title)
                                            .render_tile(28., s.pro.accent_info),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_UI))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(s.ink)
                                                    .child(pb.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_META))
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
                                soft_button_sm(
                                    format!("std-auto-{slug}"),
                                    if applied {
                                        loc.pick("自动生效", "Auto")
                                    } else {
                                        loc.pick("手动绑定", "Manual")
                                    },
                                    s,
                                )
                                .h(px(24.))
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
                                        loc.pick("已应用", "Used"),
                                        pb.usage_count,
                                        loc.pick("次", "times")
                                    )),
                            )
                            .when_some(pb.source_issue_key.clone(), |r, k| r.child(k)),
                    ),
            );
        }

        let mut starters_grid = div().w_full().flex().flex_wrap().gap(px(10.));
        for (idx, (title, when, body)) in starter_team_playbooks(zh).into_iter().enumerate() {
            let slug = sanitize_skill_slug(title);
            let enabled = self
                .agent_space
                .playbook_notes
                .iter()
                .any(|p| p.slug == slug)
                || self.agent_space.compounded_skills.contains(&slug);
            starters_grid = starters_grid.child(
                div()
                    .flex_1()
                    .min_w(px(260.))
                    .p(px(14.))
                    .rounded(px(10.))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(title),
                            )
                            .child(if enabled {
                                pro_badge(loc.pick("已启用", "Active"), ProTone::Green, false, cx)
                                    .into_any_element()
                            } else {
                                soft_button_sm(
                                    format!("std-tpl-{idx}"),
                                    loc.pick("启用", "Enable"),
                                    s,
                                )
                                .h(px(24.))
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
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .line_height(s.line_height(LH_META))
                            .text_color(s.muted)
                            .child(when),
                    ),
            );
        }

        div()
            .id("space-standards-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                workspace_page()
                    .px(px(if avail_w < 600. { 16. } else { 28. }))
                    .pt(px(18.))
                    .child(stats_bar)
                    .child(pro_fold(
                        "space-std-drawer-fold",
                        drawer_open,
                        300.,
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
                                .child(section_heading(
                                    loc.pick("团队规范", "Team standards"),
                                    Some(self.agent_space.playbook_notes.len()),
                                    s,
                                ))
                                .child(active_grid),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(section_heading(
                                loc.pick("常用规范模板", "Starter standards"),
                                None,
                                s,
                            ))
                            .child(starters_grid),
                    ),
            )
            .into_any_element()
    }

    // ── View 4: 成员 (KUI `settings_members.rs` Layout + Live QR + IM Bots) ──

    fn render_space_members_view(
        &self,
        avail_w: f32,
        s: &StudioPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == UiLocale::Zh;
        let narrow = avail_w < 680.;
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

        let total_members = self.agent_space.members.len();
        let active_members = self
            .agent_space
            .members
            .iter()
            .filter(|m| !m.invited)
            .count();
        let admin_count = self
            .agent_space
            .members
            .iter()
            .filter(|m| m.role.can_manage_team())
            .count();

        // KUI `settings_members.rs` 3-column stat bar
        let seat_bar = div()
            .rounded(px(12.))
            .bg(s.card)
            .border_1()
            .border_color(s.line)
            .flex()
            .when(narrow, |d| d.flex_col())
            .child(
                div()
                    .flex_1()
                    .p(px(15.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("成员总数", "Members")),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_METRIC))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(total_members.to_string()),
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(format!(
                                "{active_members} {} · {} {}",
                                loc.pick("已加入", "active"),
                                total_members.saturating_sub(active_members),
                                loc.pick("待确认", "invited")
                            )),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .p(px(15.))
                    .when(narrow, |d| d.border_t_1().border_color(s.line))
                    .when(!narrow, |d| d.border_l_1().border_color(s.line))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("管理员", "Admins")),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_METRIC))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(admin_count.to_string()),
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("可管理成员与权限", "Can manage members & roles")),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .p(px(15.))
                    .when(narrow, |d| d.border_t_1().border_color(s.line))
                    .when(!narrow, |d| d.border_l_1().border_color(s.line))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("群聊通道", "Chat bots")),
                    )
                    .child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_METRIC))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(self.agent_space.channels.len().to_string()),
                    )
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick("飞书 / 钉钉 / 企微 / Slack", "Feishu / DingTalk / Slack")),
                    ),
            );

        // Live QR Code Collaboration Card
        let qr_card = {
            let mut left = div()
                .flex_1()
                .min_w(px(260.))
                .flex()
                .flex_col()
                .gap(px(8.))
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
                                .child(loc.pick("扫码协作", "QR team access")),
                        )
                        .child(pro_badge(
                            if listen_url.is_some() {
                                loc.pick("在线", "Online")
                            } else {
                                loc.pick("未开启", "Off")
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
                        .text_size(s.font_size(FS_META))
                        .line_height(s.line_height(18.))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "手机或局域网浏览器扫码后即可直接参与任务分配、查看进度和确认交付，无需安装客户端。",
                            "Scan from a phone or open in any browser to assign tasks, track status, and approve work without installing an app.",
                        )),
                );

            if let Some(ref url) = listen_url {
                let remote_url = format!("{}/remote", url.trim_end_matches('/'));
                let remote_copy = remote_url.clone();
                if let Some(ref ticket) = active_ticket {
                    let ticket_for_label = ticket.clone();
                    let suffix = loc.pick("有效", "left");
                    let spaced = format!(
                        "{} {}",
                        &ticket.code[..3.min(ticket.code.len())],
                        &ticket.code[3.min(ticket.code.len())..]
                    );
                    let meta_sz = f32::from(s.font_size(FS_META));
                    left = left.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(5.))
                                    .rounded(px(R_CTRL))
                                    .bg(s.tray)
                                    .border_1()
                                    .border_color(s.line)
                                    .font_family(mono_font(cx))
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_SECTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(spaced),
                            )
                            .child(crate::ui_motion::isolated_second_text(
                                "space-ticket-countdown",
                                Rc::new(move || {
                                    let secs = ticket_for_label
                                        .remaining_seconds(crate::remote_link::now_epoch_ms());
                                    format!("{secs}s {suffix}").into()
                                }),
                                s.muted,
                                meta_sz,
                                false,
                                true,
                            )),
                    );
                }
                left = left.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            primary_button_sm("mem-new-code", loc.pick("刷新邀请码", "New code"), s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.agent_space.mode = SpaceMode::SharedTeam;
                                    wb.persist_and_sync_agent_space();
                                    wb.start_sharing_and_issue_code(cx);
                                }),
                        )
                        .child(
                            soft_button_sm("mem-copy-link", loc.pick("复制链接", "Copy link"), s)
                                .on_press(cx, move |wb, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        remote_copy.clone(),
                                    ));
                                    wb.notify_toast(
                                        wb.ui_locale.pick("已复制协作链接", "Link copied"),
                                        cx,
                                    );
                                }),
                        ),
                );
            } else {
                let cta_bg: Hsla = if s.dark {
                    rgb(0xf4f4f5).into()
                } else {
                    rgb(0x18181b).into()
                };
                let cta_hover: Hsla = if s.dark {
                    rgb(0xffffff).into()
                } else {
                    rgb(0x27272a).into()
                };
                let cta_fg: Hsla = if s.dark {
                    rgb(0x111113).into()
                } else {
                    rgb(0xffffff).into()
                };
                let cta_border: Hsla = if s.dark {
                    white().opacity(0.28)
                } else {
                    white().opacity(0.14)
                };
                let cta_shadow = vec![
                    BoxShadow {
                        color: black().opacity(if s.dark { 0.36 } else { 0.16 }),
                        offset: point(px(0.), px(4.)),
                        blur_radius: px(12.),
                        spread_radius: px(-2.),
                        inset: false,
                    },
                    BoxShadow {
                        color: black().opacity(if s.dark { 0.22 } else { 0.08 }),
                        offset: point(px(0.), px(1.)),
                        blur_radius: px(2.),
                        spread_radius: px(0.),
                        inset: false,
                    },
                ];
                let feature_tags = [
                    loc.pick("局域网直连", "LAN Direct"),
                    loc.pick("免装客户端", "Zero Install"),
                    loc.pick("实时任务同步", "Live Sync"),
                ];
                left = left.child(
                    div()
                        .pt(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div().flex().items_center().gap(px(10.)).child(
                                Tactile::ghost("mem-start-share", s)
                                    .h(px(36.))
                                    .px(px(16.))
                                    .rounded(px(9.))
                                    .radius(9.)
                                    .gap(px(8.))
                                    .fills(cta_bg, cta_hover)
                                    .ink(cta_fg, cta_fg)
                                    .outlined(cta_border, cta_border)
                                    .elevated(true)
                                    .shadow(cta_shadow)
                                    .child(pro_svg("0 0 24 24", SVG_QR_CODE, 15., cta_fg))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cta_fg)
                                            .child(loc.pick("开启扫码协作", "Enable QR Sharing")),
                                    )
                                    .child(pro_icon(
                                        ProIcon::ArrowRight,
                                        12.5,
                                        cta_fg.opacity(0.72),
                                    ))
                                    .on_press(cx, |wb, _, cx| {
                                        wb.agent_space.mode = SpaceMode::SharedTeam;
                                        wb.prefs.lan_listen_enabled = true;
                                        wb.save_prefs();
                                        wb.persist_and_sync_agent_space();
                                        wb.start_sharing_and_issue_code(cx);
                                        cx.notify();
                                    }),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(feature_tags.into_iter().map(|tag| {
                                    div()
                                        .px(px(8.))
                                        .py(px(2.5))
                                        .rounded(px(999.))
                                        .bg(s.tray)
                                        .border_1()
                                        .border_color(s.line_soft)
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(tag)
                                })),
                        ),
                );
            }

            let right_qr = match listen_url.as_ref() {
                Some(url) => {
                    let payload = match &active_ticket {
                        Some(t) => format!("{}/remote?code={}", url.trim_end_matches('/'), t.code),
                        None => format!("{}/remote", url.trim_end_matches('/')),
                    };
                    div()
                        .p(px(10.))
                        .rounded(px(14.))
                        .bg(rgb(0xffffff))
                        .border_1()
                        .border_color(s.line)
                        .shadow(vec![BoxShadow {
                            color: black().opacity(if s.dark { 0.28 } else { 0.08 }),
                            offset: point(px(0.), px(4.)),
                            blur_radius: px(14.),
                            spread_radius: px(-2.),
                            inset: false,
                        }])
                        .child(render_qr_canvas(
                            &payload,
                            120.,
                            rgb(0x18181b).into(),
                            rgb(0xffffff).into(),
                        ))
                }
                None => div()
                    .w(px(108.))
                    .h(px(108.))
                    .rounded(px(14.))
                    .bg(if s.dark {
                        hsla(0., 0., 1., 0.03)
                    } else {
                        s.tray.opacity(0.85)
                    })
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(pro_svg(
                        "0 0 24 24",
                        SVG_QR_CODE,
                        32.,
                        s.faint.opacity(0.65),
                    ))
                    .child(
                        div()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(loc.pick("扫码入口", "QR Preview")),
                    ),
            };

            div()
                .p(px(20.))
                .rounded(px(14.))
                .bg(s.card)
                .border_1()
                .border_color(s.line)
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(18.))
                .child(left)
                .child(right_qr)
        };

        // Tabular Members Card
        let mut members_box = div()
            .rounded(px(12.))
            .bg(s.card)
            .border_1()
            .border_color(s.line)
            .overflow_hidden()
            .flex()
            .flex_col();

        for (ix, m) in self.agent_space.members.iter().enumerate() {
            let mid = m.id;
            let is_owner = m.role == SpaceRole::Owner;
            members_box = members_box.child(
                div()
                    .px(px(16.))
                    .py(px(11.))
                    .when(ix > 0, |d| d.border_t_1().border_color(s.line_soft))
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
                                28.,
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
                                pro_badge(role_label(m.role, zh), ProTone::Neutral, false, cx)
                                    .into_any_element()
                            } else {
                                soft_button_sm(
                                    format!("mem-role-{mid}"),
                                    role_label(m.role, zh),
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

        members_box = members_box.child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(s.line_soft)
                .bg(s.tray)
                .flex()
                .flex_wrap()
                .items_end()
                .gap(px(8.))
                .child(div().flex_1().min_w(px(140.)).child(self.agent_space_ui.member_name_input.clone()))
                .child(div().flex_1().min_w(px(140.)).child(self.agent_space_ui.member_handle_input.clone()))
                .child(
                    soft_button_sm(
                        "mem-inv-role",
                        role_label(self.agent_space_ui.member_invite_role, zh),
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
                    primary_button_sm("mem-add", loc.pick("添加成员", "Add"), s).on_press(
                        cx,
                        |wb, win, cx| {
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
                                    wb.ui_locale.pick("请输入姓名", "Enter a name"),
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
                                .update(cx, |f, cx| f.set_value("", win, cx));
                            wb.agent_space_ui
                                .member_handle_input
                                .update(cx, |f, cx| f.set_value("", win, cx));
                            wb.persist_and_sync_agent_space();
                            wb.notify_toast(format!("已添加成员 {name}"), cx);
                            cx.notify();
                        },
                    ),
                ),
        );

        // Chat Bots Section
        let ch_open = self.agent_space_ui.channel_creator_open;
        let ch_creator = {
            let mut kinds = div().flex().flex_wrap().gap(px(6.));
            for k in ChannelKind::ALL {
                kinds = kinds.child(
                    Tactile::soft(format!("ch-k-{k:?}"), s)
                        .h(px(26.))
                        .px(px(9.))
                        .radius(R_CTRL)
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
            div()
                .p(px(16.))
                .rounded(px(12.))
                .bg(s.card)
                .border_1()
                .border_color(s.line)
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
                            text_button_sm("ch-cancel", loc.pick("取消", "Cancel"), s).on_press(
                                cx,
                                |wb, _, cx| {
                                    wb.agent_space_ui.channel_creator_open = false;
                                    cx.notify();
                                },
                            ),
                        )
                        .child(
                            primary_button_sm("ch-save", loc.pick("保存", "Save"), s).on_press(
                                cx,
                                |wb, win, cx| {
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
                                        kind.label(true).to_owned()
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
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui
                                        .channel_outbound_input
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui
                                        .channel_secret_input
                                        .update(cx, |f, cx| f.set_value("", win, cx));
                                    wb.agent_space_ui.channel_creator_open = false;
                                    wb.persist_and_sync_agent_space();
                                    wb.notify_toast(format!("已接入群聊「{final_name}」"), cx);
                                    cx.notify();
                                },
                            ),
                        ),
                )
                .into_any_element()
        };

        let mut ch_list = div().flex().flex_col().gap(px(8.));
        let base_url = listen_url
            .clone()
            .unwrap_or_else(|| "http://127.0.0.1:18090".into());
        for ch in &self.agent_space.channels {
            let cid = ch.id;
            let inbound = format!("{}{}", base_url.trim_end_matches('/'), ch.inbound_path());
            let inbound_copy = inbound.clone();
            let ch_clone = ch.clone();
            ch_list = ch_list.child(
                div()
                    .p(px(14.))
                    .rounded(px(10.))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line)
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
                            .child(div().flex_none().size(px(8.)).rounded_full().bg(rgb(ch.kind.accent_rgb())))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(format!("{} · {}", ch.name, ch.kind.label(zh))),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono_font(cx))
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(truncate_chars(&inbound, 54)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                soft_button_sm(format!("ch-cp-{cid}"), loc.pick("复制地址", "Copy URL"), s)
                                    .on_press(cx, move |wb, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            inbound_copy.clone(),
                                        ));
                                        wb.notify_toast(
                                            wb.ui_locale.pick("已复制回调地址", "URL copied"),
                                            cx,
                                        );
                                    }),
                            )
                            .when(!ch.outbound_webhook_url.is_empty(), |r| {
                                r.child(
                                    soft_button_sm(format!("ch-ping-{cid}"), loc.pick("测试", "Test"), s)
                                        .on_press(cx, move |wb, _, _| {
                                            wb.bridge.send(KarCommand::SendChannelNotification {
                                                connector: ch_clone.clone(),
                                                message: "Kwork 智能体空间测试通知".into(),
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

        // Collapsible Remote Compute Infrastructure
        let infra_open = self.agent_space_ui.infra_advanced_open;
        let infra_body = div()
            .p(px(14.))
            .rounded(px(10.))
            .bg(s.card)
            .border_1()
            .border_color(s.line)
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(pro_badge(
                        format!("SSH · {}", self.remote_infra.ssh_sessions.len()),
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
                        format!("Peer · {}", self.remote_infra.peer_links.len()),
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
                soft_button_sm("mem-open-remote", loc.pick("管理远端主机", "Remote settings"), s)
                    .on_press(cx, |wb, _, cx| {
                        wb.toggle_settings(SettingsTab::Remote, cx);
                        wb.bridge
                            .send(KarCommand::RemoteInfra(RemoteInfraAction::RefreshAll));
                    }),
            )
            .into_any_element();

        div()
            .id("space-members-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                workspace_page()
                    .px(px(if avail_w < 600. { 16. } else { 28. }))
                    .pt(px(18.))
                    .child(seat_bar)
                    .child(qr_card)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(section_heading(
                                loc.pick("成员列表", "Members"),
                                Some(total_members),
                                s,
                            ))
                            .child(members_box),
                    )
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
                                    .pb(px(10.))
                                    .border_b_1()
                                    .border_color(s.line)
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_SECTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(loc.pick("群聊接入", "Chat integrations")),
                                    )
                                    .child(
                                        soft_button_sm("ch-add", loc.pick("添加群机器人", "Add bot"), s)
                                            .on_press(cx, |wb, _, cx| {
                                                wb.agent_space_ui.channel_creator_open =
                                                    !wb.agent_space_ui.channel_creator_open;
                                                cx.notify();
                                            }),
                                    ),
                            )
                            .child(pro_fold("ch-creator-fold", ch_open, 300., 0., move || ch_creator))
                            .when(self.agent_space.channels.is_empty() && !ch_open, |c| {
                                c.child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(loc.pick(
                                            "支持接入飞书、钉钉、企业微信、Slack 与 Telegram，在群聊中触发任务并接收待确认提醒。",
                                            "Connect Feishu, DingTalk, WeCom, Slack, or Telegram to trigger tasks and receive review notices.",
                                        )),
                                )
                            })
                            .child(ch_list),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                Tactile::ghost("mem-infra-toggle", s)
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
                                                        "远端算力与网络（SSH / Tailscale / Peer）",
                                                        "Remote compute & network (SSH / Tailscale / Peer)",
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
                            .child(pro_fold("mem-infra-fold", infra_open, 108., 0., move || infra_body)),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod kanban_drag_tests {
    use super::{
        FocusLane, IssueColumn, hit_test_kanban_column, hit_test_kanban_lane,
        kanban_drag_exceeded_threshold, kanban_edge_autoscroll_delta,
    };
    use gpui::{Bounds, point, px, size};

    #[test]
    fn kanban_edge_autoscroll_nudges_only_within_edge_zones() {
        // Center of board -> zero scroll
        assert_eq!(kanban_edge_autoscroll_delta(500., 200., 800.), 0.);
        // Near left edge -> positive delta (scrolls left / increases offset.x toward 0)
        let left_delta = kanban_edge_autoscroll_delta(210., 200., 800.);
        assert!(left_delta > 10. && left_delta <= 28.);
        // Near right edge -> negative delta (scrolls right / decreases offset.x toward -max)
        let right_delta = kanban_edge_autoscroll_delta(990., 200., 800.);
        assert!(right_delta < -10. && right_delta >= -28.);
        // Too narrow board -> safe no-op
        assert_eq!(kanban_edge_autoscroll_delta(50., 0., 120.), 0.);
    }

    #[test]
    fn kanban_drag_threshold_distinguishes_click_from_drag() {
        let start = point(px(100.), px(200.));
        assert!(!kanban_drag_exceeded_threshold(start, point(px(103.), px(202.))));
        assert!(!kanban_drag_exceeded_threshold(start, point(px(100.), px(204.9))));
        assert!(kanban_drag_exceeded_threshold(start, point(px(105.), px(200.))));
        assert!(kanban_drag_exceeded_threshold(start, point(px(103.), px(204.))));
    }

    #[test]
    fn kanban_hit_testing_resolves_focus4_and_kanban6_columns() {
        let lanes = vec![
            (FocusLane::UpNext, Bounds::new(point(px(0.), px(0.)), size(px(240.), px(600.)))),
            (FocusLane::Active, Bounds::new(point(px(250.), px(0.)), size(px(240.), px(600.)))),
            (FocusLane::NeedsYou, Bounds::new(point(px(500.), px(0.)), size(px(240.), px(600.)))),
            (FocusLane::Delivered, Bounds::new(point(px(750.), px(0.)), size(px(240.), px(600.)))),
        ];
        assert_eq!(hit_test_kanban_lane(point(px(300.), px(120.)), &lanes), Some(FocusLane::Active));
        assert_eq!(hit_test_kanban_lane(point(px(800.), px(500.)), &lanes), Some(FocusLane::Delivered));
        assert_eq!(hit_test_kanban_lane(point(px(245.), px(120.)), &lanes), None);

        let cols = vec![
            (IssueColumn::Backlog, Bounds::new(point(px(0.), px(0.)), size(px(268.), px(600.)))),
            (IssueColumn::InReview, Bounds::new(point(px(278.), px(0.)), size(px(268.), px(600.)))),
        ];
        assert_eq!(hit_test_kanban_column(point(px(310.), px(200.)), &cols), Some(IssueColumn::InReview));
        assert_eq!(hit_test_kanban_column(point(px(900.), px(200.)), &cols), None);
    }
}
