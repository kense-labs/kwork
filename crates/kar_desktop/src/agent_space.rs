//! Kwork Agent Space — unified single-player & multi-user shared Agent control plane.
//!
//! Pure-Rust domain engine powering:
//! - Personal (`Solo`) and Multi-User (`SharedTeam`) workspaces with RBAC (`Owner`/`Admin`/`Member`/`Viewer`/`Guest`)
//! - Kanban issue lifecycle (`Backlog` -> `Queued` -> `InProgress` -> `InReview` -> `Blocked` -> `Done`)
//! - Humans, AI Agents (local / SSH / paired Peer Kar), and multi-stage `AgentSquad` pipelines as first-class assignees
//! - Concurrency-capped Shared Agent Pool, automatic retry, Issue Dependencies & Auto-Wakeup, and Review Gates
//! - Skills Compounding (`SKILL.md` generation directly into `<workspace>/.agents/skills/<slug>/SKILL.md` + prompt injection)
//! - Pure-Rust IM & Webhook Channels Bridge (Feishu/Lark, DingTalk, WeCom, Slack, Telegram, Generic Webhook)

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    remote_link::now_epoch_ms,
    types::{ProviderStatusInfo, runtime_display_name},
};

// ── Workspace Mode & RBAC ────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceMode {
    #[default]
    Solo,
    SharedTeam,
}

impl SpaceMode {
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Solo, true) => "个人空间",
            (Self::Solo, false) => "Solo Studio",
            (Self::SharedTeam, true) => "团队共享",
            (Self::SharedTeam, false) => "Shared Space",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceRole {
    Guest,
    Viewer,
    #[default]
    Member,
    Admin,
    Owner,
}

impl SpaceRole {
    pub const ALL: [Self; 5] = [
        Self::Owner,
        Self::Admin,
        Self::Member,
        Self::Viewer,
        Self::Guest,
    ];

    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Owner, true) => "所有者",
            (Self::Owner, false) => "Owner",
            (Self::Admin, true) => "管理员",
            (Self::Admin, false) => "Admin",
            (Self::Member, true) => "成员",
            (Self::Member, false) => "Member",
            (Self::Viewer, true) => "只读",
            (Self::Viewer, false) => "Viewer",
            (Self::Guest, true) => "访客",
            (Self::Guest, false) => "Guest",
        }
    }

    pub fn can_manage_team(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    pub fn can_mutate_issues(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Member)
    }

    pub fn can_approve_review(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Member)
    }

    pub fn can_comment(self) -> bool {
        !matches!(self, Self::Viewer)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccessScope {
    #[default]
    Everyone,
    MembersAndAbove,
    AdminsOnly,
    OwnerOnly,
}

impl AgentAccessScope {
    pub const ALL: [Self; 4] = [
        Self::Everyone,
        Self::MembersAndAbove,
        Self::AdminsOnly,
        Self::OwnerOnly,
    ];

    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Everyone, true) => "全员可用",
            (Self::Everyone, false) => "Everyone",
            (Self::MembersAndAbove, true) => "成员及以上",
            (Self::MembersAndAbove, false) => "Members+",
            (Self::AdminsOnly, true) => "仅管理员",
            (Self::AdminsOnly, false) => "Admins only",
            (Self::OwnerOnly, true) => "仅所有者",
            (Self::OwnerOnly, false) => "Owner only",
        }
    }

    pub fn allows(self, role: SpaceRole) -> bool {
        match self {
            Self::Everyone => !matches!(role, SpaceRole::Viewer),
            Self::MembersAndAbove => role >= SpaceRole::Member,
            Self::AdminsOnly => role >= SpaceRole::Admin,
            Self::OwnerOnly => role == SpaceRole::Owner,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Everyone => Self::MembersAndAbove,
            Self::MembersAndAbove => Self::AdminsOnly,
            Self::AdminsOnly => Self::OwnerOnly,
            Self::OwnerOnly => Self::Everyone,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceMember {
    pub id: Uuid,
    pub name: String,
    pub handle: String,
    pub role: SpaceRole,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub device_label: Option<String>,
    #[serde(default)]
    pub invited: bool,
    pub joined_ms: u64,
}

// ── Runtime Machines & Shared Agent Pool ─────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MachineTarget {
    #[default]
    Local,
    Ssh {
        session_id: Uuid,
        label: String,
        local_url: String,
        remote_root: String,
    },
    PeerEnv {
        environment_id: Uuid,
        label: String,
        origin: String,
    },
}

impl MachineTarget {
    pub fn badge(&self, zh: bool) -> String {
        match self {
            Self::Local => if zh { "本机" } else { "Local" }.into(),
            Self::Ssh { label, .. } => format!("SSH · {label}"),
            Self::PeerEnv { label, .. } => format!("Peer · {label}"),
        }
    }

    pub fn is_remote(&self) -> bool {
        !matches!(self, Self::Local)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPoolStatus {
    #[default]
    Idle,
    Busy,
    Offline,
}

impl AgentPoolStatus {
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Idle, true) => "空闲待命",
            (Self::Idle, false) => "Idle",
            (Self::Busy, true) => "执行中",
            (Self::Busy, false) => "Running",
            (Self::Offline, true) => "未就绪",
            (Self::Offline, false) => "Offline",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolAgent {
    pub id: String,
    pub display_name: String,
    pub runtime_id: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub machine: MachineTarget,
    #[serde(default)]
    pub access_scope: AgentAccessScope,
    #[serde(default = "default_concurrency")]
    pub max_concurrent: u8,
    #[serde(default)]
    pub active_runs: u8,
    #[serde(default = "default_auto_retry")]
    pub auto_retry: u8,
    #[serde(default)]
    pub bound_skills: Vec<String>,
    #[serde(default)]
    pub system_instructions: String,
    #[serde(default)]
    pub status: AgentPoolStatus,
    #[serde(default)]
    pub color_rgb: u32,
    #[serde(default)]
    pub total_runs: u64,
    #[serde(default)]
    pub success_runs: u64,
    #[serde(default)]
    pub total_tokens: u64,
}

fn default_concurrency() -> u8 {
    2
}

fn default_auto_retry() -> u8 {
    1
}

impl PoolAgent {
    pub fn has_capacity(&self) -> bool {
        self.status != AgentPoolStatus::Offline && self.active_runs < self.max_concurrent.max(1)
    }

    pub fn success_rate(&self) -> f32 {
        if self.total_runs == 0 {
            1.0
        } else {
            (self.success_runs as f32 / self.total_runs as f32).clamp(0.0, 1.0)
        }
    }
}

// ── Squads (Multi-Agent Pipeline & Leader Handoff) ───────────────────────────

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SquadStage {
    pub name: String,
    pub agent_id: String,
    pub instruction: String,
    #[serde(default)]
    pub require_review_gate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSquad {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub leader_agent_id: String,
    #[serde(default)]
    pub stages: Vec<SquadStage>,
    #[serde(default)]
    pub human_reviewer_ids: Vec<Uuid>,
    #[serde(default)]
    pub bound_skills: Vec<String>,
    #[serde(default = "default_squad_color")]
    pub color_rgb: u32,
    #[serde(default)]
    pub total_handoffs: u64,
}

fn default_squad_color() -> u32 {
    0x4779e9
}

// ── Kanban Issues, Review Gates, Dependencies & Audit Trail ──────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueColumn {
    #[default]
    Backlog,
    Queued,
    InProgress,
    InReview,
    Blocked,
    Done,
}

impl IssueColumn {
    pub const ALL: [Self; 6] = [
        Self::Backlog,
        Self::Queued,
        Self::InProgress,
        Self::InReview,
        Self::Blocked,
        Self::Done,
    ];

    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Backlog, true) => "待办",
            (Self::Backlog, false) => "Backlog",
            (Self::Queued, true) => "排队中",
            (Self::Queued, false) => "Queued",
            (Self::InProgress, true) => "执行中",
            (Self::InProgress, false) => "In Progress",
            (Self::InReview, true) => "待评审",
            (Self::InReview, false) => "In Review",
            (Self::Blocked, true) => "阻塞",
            (Self::Blocked, false) => "Blocked",
            (Self::Done, true) => "已完成",
            (Self::Done, false) => "Done",
        }
    }

    pub fn is_done(self) -> bool {
        matches!(self, Self::Done)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssuePriority {
    Low,
    #[default]
    Medium,
    High,
    Urgent,
}

impl IssuePriority {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Urgent];

    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Low, true) => "低",
            (Self::Low, false) => "Low",
            (Self::Medium, true) => "中",
            (Self::Medium, false) => "Medium",
            (Self::High, true) => "高",
            (Self::High, false) => "High",
            (Self::Urgent, true) => "紧急",
            (Self::Urgent, false) => "Urgent",
        }
    }

    pub fn active_bars(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High | Self::Urgent => 3,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Urgent,
            Self::Urgent => Self::Low,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IssueAssignee {
    #[default]
    Unassigned,
    Human {
        member_id: Uuid,
    },
    Agent {
        agent_id: String,
    },
    Squad {
        squad_id: Uuid,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ReviewGateState {
    #[default]
    None,
    PendingReview {
        summary: String,
        requested_ms: u64,
    },
    Approved {
        by: String,
        at_ms: u64,
    },
    ChangesRequested {
        by: String,
        note: String,
        at_ms: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubIssue {
    pub id: Uuid,
    pub title: String,
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueComment {
    pub id: Uuid,
    pub author: String,
    pub is_agent: bool,
    pub body: String,
    pub created_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueActivity {
    pub id: Uuid,
    pub actor: String,
    pub summary: String,
    pub created_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceIssue {
    pub id: Uuid,
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub column: IssueColumn,
    #[serde(default)]
    pub priority: IssuePriority,
    #[serde(default)]
    pub assignee: IssueAssignee,
    #[serde(default)]
    pub current_stage_idx: usize,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub blocked_by: Vec<Uuid>,
    #[serde(default)]
    pub worktree_isolation: bool,
    #[serde(default)]
    pub linked_chat_id: Option<Uuid>,
    #[serde(default)]
    pub linked_workspace: Option<PathBuf>,
    #[serde(default)]
    pub target_machine: MachineTarget,
    #[serde(default)]
    pub review_state: ReviewGateState,
    #[serde(default)]
    pub sub_issues: Vec<SubIssue>,
    #[serde(default)]
    pub comments: Vec<IssueComment>,
    #[serde(default)]
    pub activity: Vec<IssueActivity>,
    #[serde(default)]
    pub source_channel: Option<String>,
    #[serde(default)]
    pub tokens_used: u64,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default)]
    pub retry_count: u8,
    #[serde(default)]
    pub last_output_summary: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub created_by: String,
    pub created_ms: u64,
    pub updated_ms: u64,
}

// ── IM & Webhook Channels Bridge ─────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Feishu,
    DingTalk,
    WeCom,
    Slack,
    Telegram,
    GenericWebhook,
}

impl ChannelKind {
    pub const ALL: [Self; 6] = [
        Self::Feishu,
        Self::DingTalk,
        Self::WeCom,
        Self::Slack,
        Self::Telegram,
        Self::GenericWebhook,
    ];

    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Self::Feishu, true) => "飞书 / Lark",
            (Self::Feishu, false) => "Feishu / Lark",
            (Self::DingTalk, true) => "钉钉",
            (Self::DingTalk, false) => "DingTalk",
            (Self::WeCom, true) => "企业微信",
            (Self::WeCom, false) => "WeCom",
            (Self::Slack, _) => "Slack",
            (Self::Telegram, _) => "Telegram",
            (Self::GenericWebhook, true) => "通用 Webhook",
            (Self::GenericWebhook, false) => "Generic Webhook",
        }
    }

    pub fn accent_rgb(self) -> u32 {
        match self {
            Self::Feishu => 0x3370ff,
            Self::DingTalk => 0x0089ff,
            Self::WeCom => 0x26a65b,
            Self::Slack => 0x7c3aed,
            Self::Telegram => 0x24a1de,
            Self::GenericWebhook => 0x64748b,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelConnector {
    pub id: Uuid,
    pub kind: ChannelKind,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Outbound webhook URL (e.g. Feishu bot webhook / Slack incoming webhook / DingTalk robot).
    #[serde(default)]
    pub outbound_webhook_url: String,
    /// Shared secret / verification token checked on inbound webhook requests.
    #[serde(default)]
    pub inbound_secret: String,
    #[serde(default)]
    pub default_assignee: IssueAssignee,
    #[serde(default = "default_true")]
    pub auto_dispatch_inbound: bool,
    #[serde(default = "default_true")]
    pub notify_on_review: bool,
    #[serde(default = "default_true")]
    pub notify_on_blocked: bool,
    #[serde(default)]
    pub notify_on_done: bool,
    #[serde(default)]
    pub deliveries_in: u64,
    #[serde(default)]
    pub deliveries_out: u64,
    #[serde(default)]
    pub last_event_ms: Option<u64>,
}

fn default_true() -> bool {
    true
}

impl ChannelConnector {
    pub fn inbound_path(&self) -> String {
        format!("/v1/channels/{}/webhook", self.id)
    }
}

// ── T3 Code Remote Infrastructure Live Snapshot (SSH / Tailscale / Relay / Peers)

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshHostConfigEntry {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub proxy_jump: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshActiveSession {
    pub id: Uuid,
    pub destination: String,
    pub port: Option<u16>,
    pub remote_root: String,
    pub label: Option<String>,
    pub local_url: String,
    pub local_port: u16,
    pub remote_port: u16,
    pub status: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailscaleInfo {
    pub installed: bool,
    pub online: bool,
    pub backend_state: Option<String>,
    pub tailnet_name: Option<String>,
    pub magic_dns_name: Option<String>,
    pub tailscale_ips: Vec<String>,
    pub https_endpoints: Vec<String>,
    pub cloud_vm_detected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayClientInfo {
    pub installed: bool,
    pub executable_path: Option<String>,
    pub version: Option<String>,
    pub tunnel_state: String,
    pub tunnel_connected: bool,
    pub relay_linked: bool,
    pub relay_url: Option<String>,
    pub relay_user: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerEnvironmentEntry {
    pub environment_id: Uuid,
    pub label: String,
    pub origin: String,
    pub reachable: bool,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInfraSnapshot {
    pub ssh_hosts: Vec<SshHostConfigEntry>,
    pub ssh_sessions: Vec<SshActiveSession>,
    pub tailscale: TailscaleInfo,
    pub relay: RelayClientInfo,
    pub peer_links: Vec<PeerEnvironmentEntry>,
    pub last_ssh_probe: Option<String>,
    pub minted_peer_token: Option<String>,
    pub refreshed_ms: u64,
}

// ── Dispatch Plan & Remote Space Actions ─────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchPlan {
    pub issue_id: Uuid,
    pub issue_key: String,
    pub agent_id: String,
    pub runtime_id: String,
    pub model: Option<String>,
    pub workspace: PathBuf,
    pub use_worktree: bool,
    pub machine: MachineTarget,
    pub existing_chat_id: Option<Uuid>,
    pub prompt: String,
    pub stage_label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RemoteSpaceAction {
    CreateIssue {
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        priority: IssuePriority,
        #[serde(default)]
        assignee: IssueAssignee,
        #[serde(default)]
        worktree_isolation: bool,
        #[serde(default)]
        auto_dispatch: bool,
        #[serde(default)]
        labels: Vec<String>,
        #[serde(default)]
        source_channel: Option<String>,
    },
    MoveIssue {
        issue_id: Uuid,
        column: IssueColumn,
    },
    AssignIssue {
        issue_id: Uuid,
        assignee: IssueAssignee,
    },
    DispatchIssue {
        issue_id: Uuid,
    },
    ApproveReview {
        issue_id: Uuid,
    },
    RequestChanges {
        issue_id: Uuid,
        feedback: String,
    },
    AddComment {
        issue_id: Uuid,
        body: String,
        #[serde(default)]
        steer_if_running: bool,
    },
    ToggleSubIssue {
        issue_id: Uuid,
        sub_issue_id: Uuid,
    },
}

// ── Main Persistent Agent Space State ────────────────────────────────────────

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentSpaceState {
    #[serde(default = "default_space_name")]
    pub space_name: String,
    #[serde(default)]
    pub mode: SpaceMode,
    #[serde(default = "default_next_issue_seq")]
    pub next_issue_seq: u64,
    #[serde(default)]
    pub members: Vec<SpaceMember>,
    #[serde(default)]
    pub agents: Vec<PoolAgent>,
    #[serde(default)]
    pub squads: Vec<AgentSquad>,
    #[serde(default)]
    pub issues: Vec<SpaceIssue>,
    #[serde(default)]
    pub channels: Vec<ChannelConnector>,
    #[serde(default)]
    pub compounded_skills: Vec<String>,
}

fn default_space_name() -> String {
    "Kwork Space".into()
}

fn default_next_issue_seq() -> u64 {
    1
}

impl Default for AgentSpaceState {
    fn default() -> Self {
        let now = now_epoch_ms();
        let owner_name = whoami_display_name();
        let owner_id = Uuid::new_v4();
        let mut state = Self {
            space_name: default_space_name(),
            mode: SpaceMode::Solo,
            next_issue_seq: 1,
            members: vec![SpaceMember {
                id: owner_id,
                name: owner_name.clone(),
                handle: format!(
                    "@{}",
                    owner_name
                        .to_ascii_lowercase()
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                        .collect::<String>()
                ),
                role: SpaceRole::Owner,
                online: true,
                device_label: Some("本机 Mac".into()),
                invited: false,
                joined_ms: now,
            }],
            agents: Vec::new(),
            squads: Vec::new(),
            issues: Vec::new(),
            channels: Vec::new(),
            compounded_skills: Vec::new(),
        };
        state.ensure_default_squads();
        state
    }
}

fn whoami_display_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            let mut chars = s.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => "Owner".into(),
            }
        })
        .unwrap_or_else(|| "Owner".into())
}

fn runtime_accent_color(runtime_id: &str) -> u32 {
    match runtime_id {
        "aster" => 0x18181b,
        "claude" => 0xd97757,
        "codex" => 0x10a37f,
        "cursor" => 0x3b82f6,
        "kimi" => 0x6366f1,
        "opencode" => 0x14b8a6,
        "antigravity" => 0x4779e9,
        "grok" => 0x52525b,
        "qwen" => 0x7c3aed,
        _ => 0x4fb0fe,
    }
}

impl AgentSpaceState {
    pub fn store_path(store_dir: &Path) -> PathBuf {
        store_dir.join("agent-space.json")
    }

    pub fn load_or_default(store_dir: &Path) -> Self {
        let path = Self::store_path(store_dir);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut state) => {
                if state.members.is_empty() {
                    let def = Self::default();
                    state.members = def.members;
                }
                state.ensure_default_squads();
                // On cold restart, reset ephemeral active_runs counters to match InProgress issues
                state.reconcile_active_counts();
                state
            }
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, store_dir: &Path) -> Result<()> {
        fs::create_dir_all(store_dir)?;
        let path = Self::store_path(store_dir);
        let tmp = store_dir.join(format!(".agent-space.{}.tmp", Uuid::new_v4()));
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn ensure_default_squads(&mut self) {
        if !self.squads.is_empty() {
            return;
        }
        let primary = self
            .agents
            .first()
            .map(|a| a.id.clone())
            .unwrap_or_else(|| "aster".into());
        let reviewer = self
            .agents
            .iter()
            .find(|a| a.id == "claude" || a.id == "codex")
            .map(|a| a.id.clone())
            .unwrap_or_else(|| primary.clone());
        let owner_ids: Vec<Uuid> = self
            .members
            .iter()
            .filter(|m| m.role == SpaceRole::Owner)
            .map(|m| m.id)
            .collect();

        self.squads.push(AgentSquad {
            id: Uuid::new_v4(),
            name: "研发交付小队 · Full-Stack Delivery".into(),
            description: "实现智能体完成编码与测试后，自动交接给评审智能体做代码审查，最终进入人工 Review Gate。".into(),
            leader_agent_id: primary.clone(),
            stages: vec![
                SquadStage {
                    name: "编码与验证 · Implement".into(),
                    agent_id: primary.clone(),
                    instruction: "理解需求，修改代码并运行相关测试，输出清晰变更摘要。".into(),
                    require_review_gate: false,
                },
                SquadStage {
                    name: "交叉审查 · Review".into(),
                    agent_id: reviewer,
                    instruction: "检查上一阶段改动、边界条件、回归风险与代码风格，补充必要修复并总结评审结论。".into(),
                    require_review_gate: true,
                },
            ],
            human_reviewer_ids: owner_ids,
            bound_skills: Vec::new(),
            color_rgb: 0x4779e9,
            total_handoffs: 0,
        });
    }

    pub fn reconcile_active_counts(&mut self) {
        for agent in &mut self.agents {
            agent.active_runs = 0;
        }
        for issue in &self.issues {
            if issue.column == IssueColumn::InProgress
                && let Some(agent_id) = self.effective_agent_for_issue(issue)
                && let Some(agent) = self.agents.iter_mut().find(|a| a.id == agent_id)
            {
                agent.active_runs = agent.active_runs.saturating_add(1);
                agent.status = AgentPoolStatus::Busy;
            }
        }
        for agent in &mut self.agents {
            if agent.active_runs == 0 && agent.status == AgentPoolStatus::Busy {
                agent.status = AgentPoolStatus::Idle;
            }
        }
    }

    /// Synchronize probed Kwork providers into the Shared Agent Pool without clobbering user settings.
    pub fn sync_providers_into_pool(&mut self, providers: &[ProviderStatusInfo]) {
        for provider in providers {
            let ready = provider.is_ready();
            let status = if !ready {
                AgentPoolStatus::Offline
            } else {
                AgentPoolStatus::Idle
            };
            if let Some(existing) = self.agents.iter_mut().find(|a| a.id == provider.id) {
                existing.display_name = provider.display_name();
                if existing.active_runs == 0 {
                    existing.status = status;
                }
                if existing.model.is_none() {
                    existing.model = provider.models.first().map(|m| m.id.clone());
                }
            } else if ready || matches!(provider.id.as_str(), "aster" | "claude" | "codex" | "cursor" | "kimi") {
                self.agents.push(PoolAgent {
                    id: provider.id.clone(),
                    display_name: provider.display_name(),
                    runtime_id: provider.id.clone(),
                    model: provider.models.first().map(|m| m.id.clone()),
                    machine: MachineTarget::Local,
                    access_scope: AgentAccessScope::Everyone,
                    max_concurrent: 2,
                    active_runs: 0,
                    auto_retry: 1,
                    bound_skills: Vec::new(),
                    system_instructions: String::new(),
                    status,
                    color_rgb: runtime_accent_color(&provider.id),
                    total_runs: 0,
                    success_runs: 0,
                    total_tokens: 0,
                });
            }
        }
        // Re-bind default squad leader if an actual ready agent exists
        if let Some(best) = self
            .agents
            .iter()
            .find(|a| a.status != AgentPoolStatus::Offline)
            .map(|a| a.id.clone())
            && let Some(first_squad) = self.squads.first_mut()
            && !self.agents.iter().any(|a| a.id == first_squad.leader_agent_id && a.status != AgentPoolStatus::Offline)
        {
            first_squad.leader_agent_id = best.clone();
            if let Some(stage0) = first_squad.stages.first_mut() {
                stage0.agent_id = best;
            }
        }
        self.reconcile_active_counts();
    }

    /// Register connected SSH tunnels and Peer Kar environments as selectable machines in the pool.
    pub fn available_machines(&self, infra: &RemoteInfraSnapshot) -> Vec<MachineTarget> {
        let mut out = vec![MachineTarget::Local];
        for ssh in &infra.ssh_sessions {
            out.push(MachineTarget::Ssh {
                session_id: ssh.id,
                label: ssh
                    .label
                    .clone()
                    .unwrap_or_else(|| ssh.destination.clone()),
                local_url: ssh.local_url.clone(),
                remote_root: ssh.remote_root.clone(),
            });
        }
        for peer in &infra.peer_links {
            out.push(MachineTarget::PeerEnv {
                environment_id: peer.environment_id,
                label: peer.label.clone(),
                origin: peer.origin.clone(),
            });
        }
        out
    }

    pub fn owner_name(&self) -> String {
        self.members
            .iter()
            .find(|m| m.role == SpaceRole::Owner)
            .map(|m| m.name.clone())
            .unwrap_or_else(whoami_display_name)
    }

    pub fn can_role_dispatch_agent(&self, role: SpaceRole, agent_id: &str) -> bool {
        if self.mode == SpaceMode::Solo {
            return true;
        }
        if !role.can_mutate_issues() {
            return false;
        }
        self.agents
            .iter()
            .find(|a| a.id == agent_id)
            .is_none_or(|a| a.access_scope.allows(role))
    }

    pub fn effective_agent_for_issue(&self, issue: &SpaceIssue) -> Option<String> {
        match &issue.assignee {
            IssueAssignee::Agent { agent_id } => Some(agent_id.clone()),
            IssueAssignee::Squad { squad_id } => self.squads.iter().find(|s| s.id == *squad_id).map(|sq| {
                sq.stages
                    .get(issue.current_stage_idx)
                    .map(|st| st.agent_id.clone())
                    .unwrap_or_else(|| sq.leader_agent_id.clone())
            }),
            IssueAssignee::Human { .. } | IssueAssignee::Unassigned => None,
        }
    }

    pub fn assignee_display_name(&self, assignee: &IssueAssignee, zh: bool) -> String {
        match assignee {
            IssueAssignee::Unassigned => if zh { "未指派" } else { "Unassigned" }.into(),
            IssueAssignee::Human { member_id } => self
                .members
                .iter()
                .find(|m| m.id == *member_id)
                .map(|m| m.name.clone())
                .unwrap_or_else(|| if zh { "成员" } else { "Member" }.into()),
            IssueAssignee::Agent { agent_id } => self
                .agents
                .iter()
                .find(|a| a.id == *agent_id)
                .map(|a| a.display_name.clone())
                .unwrap_or_else(|| runtime_display_name(agent_id)),
            IssueAssignee::Squad { squad_id } => self
                .squads
                .iter()
                .find(|s| s.id == *squad_id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| if zh { "智能体小队" } else { "Squad" }.into()),
        }
    }

    pub fn unresolved_blockers(&self, issue: &SpaceIssue) -> Vec<String> {
        issue
            .blocked_by
            .iter()
            .filter_map(|dep_id| {
                self.issues
                    .iter()
                    .find(|other| other.id == *dep_id && other.column != IssueColumn::Done)
                    .map(|other| other.key.clone())
            })
            .collect()
    }

    pub fn is_blocked_by_dependencies(&self, issue: &SpaceIssue) -> bool {
        !self.unresolved_blockers(issue).is_empty()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_issue(
        &mut self,
        title: String,
        description: String,
        priority: IssuePriority,
        assignee: IssueAssignee,
        machine: MachineTarget,
        worktree_isolation: bool,
        blocked_by: Vec<Uuid>,
        labels: Vec<String>,
        actor: &str,
        source_channel: Option<String>,
        workspace: Option<PathBuf>,
        queue_immediately: bool,
    ) -> SpaceIssue {
        let now = now_epoch_ms();
        let key = format!("KW-{}", self.next_issue_seq);
        self.next_issue_seq += 1;

        let has_unfinished_dep = blocked_by.iter().any(|dep| {
            self.issues
                .iter()
                .any(|other| other.id == *dep && other.column != IssueColumn::Done)
        });
        let column = if has_unfinished_dep {
            IssueColumn::Blocked
        } else if queue_immediately
            && matches!(
                assignee,
                IssueAssignee::Agent { .. } | IssueAssignee::Squad { .. }
            )
        {
            IssueColumn::Queued
        } else {
            IssueColumn::Backlog
        };

        let issue = SpaceIssue {
            id: Uuid::new_v4(),
            key: key.clone(),
            title: title.trim().to_owned(),
            description: description.trim().to_owned(),
            column,
            priority,
            assignee,
            current_stage_idx: 0,
            labels,
            blocked_by,
            worktree_isolation,
            linked_chat_id: None,
            linked_workspace: workspace,
            target_machine: machine,
            review_state: ReviewGateState::None,
            sub_issues: Vec::new(),
            comments: Vec::new(),
            activity: vec![IssueActivity {
                id: Uuid::new_v4(),
                actor: actor.to_owned(),
                summary: match &source_channel {
                    Some(ch) => format!("通过 {ch} 创建任务 {key}"),
                    None => format!("创建任务 {key}"),
                },
                created_ms: now,
            }],
            source_channel,
            tokens_used: 0,
            elapsed_ms: 0,
            retry_count: 0,
            last_output_summary: None,
            last_error: None,
            created_by: actor.to_owned(),
            created_ms: now,
            updated_ms: now,
        };
        self.issues.insert(0, issue.clone());
        issue
    }

    pub fn move_issue(&mut self, issue_id: Uuid, column: IssueColumn, actor: &str) -> Result<Vec<Uuid>> {
        let now = now_epoch_ms();
        if !self.issues.iter().any(|i| i.id == issue_id) {
            bail!("未找到对应任务");
        }
        let target_label = column.label(true);
        if let Some(issue) = self.issues.iter_mut().find(|i| i.id == issue_id) {
            if issue.column == column {
                return Ok(Vec::new());
            }
            issue.column = column;
            issue.updated_ms = now;
            if column == IssueColumn::Done
                && !matches!(issue.review_state, ReviewGateState::Approved { .. })
            {
                issue.review_state = ReviewGateState::Approved {
                    by: actor.to_owned(),
                    at_ms: now,
                };
            }
            issue.activity.push(IssueActivity {
                id: Uuid::new_v4(),
                actor: actor.to_owned(),
                summary: format!("状态变更 → {target_label}"),
                created_ms: now,
            });
        }
        self.reconcile_active_counts();
        let woken = if column == IssueColumn::Done {
            self.unblock_dependents(issue_id, actor)
        } else {
            Vec::new()
        };
        Ok(woken)
    }

    pub fn assign_issue(
        &mut self,
        issue_id: Uuid,
        assignee: IssueAssignee,
        actor: &str,
        role: SpaceRole,
    ) -> Result<()> {
        if let IssueAssignee::Agent { ref agent_id } = assignee
            && !self.can_role_dispatch_agent(role, agent_id)
        {
            bail!("当前角色无权指派或调用智能体 {agent_id}");
        }
        let label = self.assignee_display_name(&assignee, true);
        let now = now_epoch_ms();
        let issue = self
            .issues
            .iter_mut()
            .find(|i| i.id == issue_id)
            .context("未找到对应任务")?;
        issue.assignee = assignee;
        issue.current_stage_idx = 0;
        issue.updated_ms = now;
        issue.activity.push(IssueActivity {
            id: Uuid::new_v4(),
            actor: actor.to_owned(),
            summary: format!("指派给 {label}"),
            created_ms: now,
        });
        Ok(())
    }

    pub fn add_comment(&mut self, issue_id: Uuid, author: &str, is_agent: bool, body: String) -> Result<()> {
        let trimmed = body.trim();
        if trimmed.is_empty() {
            bail!("评论内容不能为空");
        }
        let now = now_epoch_ms();
        let issue = self
            .issues
            .iter_mut()
            .find(|i| i.id == issue_id)
            .context("未找到对应任务")?;
        issue.comments.push(IssueComment {
            id: Uuid::new_v4(),
            author: author.to_owned(),
            is_agent,
            body: trimmed.to_owned(),
            created_ms: now,
        });
        issue.updated_ms = now;
        Ok(())
    }

    pub fn add_sub_issue(&mut self, issue_id: Uuid, title: String) -> Result<()> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            bail!("子任务标题不能为空");
        }
        let now = now_epoch_ms();
        let issue = self
            .issues
            .iter_mut()
            .find(|i| i.id == issue_id)
            .context("未找到对应任务")?;
        issue.sub_issues.push(SubIssue {
            id: Uuid::new_v4(),
            title: trimmed.to_owned(),
            done: false,
        });
        issue.updated_ms = now;
        Ok(())
    }

    pub fn toggle_sub_issue(&mut self, issue_id: Uuid, sub_id: Uuid) -> Result<()> {
        let now = now_epoch_ms();
        let issue = self
            .issues
            .iter_mut()
            .find(|i| i.id == issue_id)
            .context("未找到对应任务")?;
        let sub = issue
            .sub_issues
            .iter_mut()
            .find(|s| s.id == sub_id)
            .context("未找到子任务")?;
        sub.done = !sub.done;
        issue.updated_ms = now;
        Ok(())
    }

    pub fn toggle_dependency(&mut self, issue_id: Uuid, blocker_id: Uuid, actor: &str) -> Result<()> {
        if issue_id == blocker_id {
            bail!("任务不能依赖自己");
        }
        let blocker_key = self
            .issues
            .iter()
            .find(|i| i.id == blocker_id)
            .map(|i| (i.key.clone(), i.column == IssueColumn::Done))
            .context("前置依赖任务不存在")?;
        let now = now_epoch_ms();
        let issue = self
            .issues
            .iter_mut()
            .find(|i| i.id == issue_id)
            .context("未找到对应任务")?;
        if let Some(pos) = issue.blocked_by.iter().position(|id| *id == blocker_id) {
            issue.blocked_by.remove(pos);
            issue.activity.push(IssueActivity {
                id: Uuid::new_v4(),
                actor: actor.to_owned(),
                summary: format!("移除前置依赖 {}", blocker_key.0),
                created_ms: now,
            });
        } else {
            issue.blocked_by.push(blocker_id);
            if !blocker_key.1 && matches!(issue.column, IssueColumn::Backlog | IssueColumn::Queued) {
                issue.column = IssueColumn::Blocked;
            }
            issue.activity.push(IssueActivity {
                id: Uuid::new_v4(),
                actor: actor.to_owned(),
                summary: format!("添加前置依赖 {}", blocker_key.0),
                created_ms: now,
            });
        }
        issue.updated_ms = now;
        Ok(())
    }

    /// Review Gate approval: marks issue Done and automatically unblocks & queues downstream issues!
    pub fn approve_review(&mut self, issue_id: Uuid, actor: &str, role: SpaceRole) -> Result<Vec<Uuid>> {
        if self.mode == SpaceMode::SharedTeam && !role.can_approve_review() {
            bail!("当前角色无权通过评审门禁");
        }
        let now = now_epoch_ms();
        let issue = self
            .issues
            .iter_mut()
            .find(|i| i.id == issue_id)
            .context("未找到对应任务")?;
        issue.column = IssueColumn::Done;
        issue.review_state = ReviewGateState::Approved {
            by: actor.to_owned(),
            at_ms: now,
        };
        issue.updated_ms = now;
        issue.activity.push(IssueActivity {
            id: Uuid::new_v4(),
            actor: actor.to_owned(),
            summary: "通过 Review Gate 评审，任务已完成".into(),
            created_ms: now,
        });
        self.reconcile_active_counts();
        Ok(self.unblock_dependents(issue_id, actor))
    }

    /// Review Gate rejection: re-queues issue with explicit human feedback for re-dispatch.
    pub fn request_changes(
        &mut self,
        issue_id: Uuid,
        actor: &str,
        role: SpaceRole,
        feedback: String,
    ) -> Result<()> {
        if self.mode == SpaceMode::SharedTeam && !role.can_approve_review() {
            bail!("当前角色无权退回评审");
        }
        let note = feedback.trim();
        if note.is_empty() {
            bail!("请填写需要修改的评审意见");
        }
        let now = now_epoch_ms();
        let issue = self
            .issues
            .iter_mut()
            .find(|i| i.id == issue_id)
            .context("未找到对应任务")?;
        issue.column = IssueColumn::Queued;
        issue.review_state = ReviewGateState::ChangesRequested {
            by: actor.to_owned(),
            note: note.to_owned(),
            at_ms: now,
        };
        issue.comments.push(IssueComment {
            id: Uuid::new_v4(),
            author: actor.to_owned(),
            is_agent: false,
            body: format!("[Review 退回修改] {note}"),
            created_ms: now,
        });
        issue.activity.push(IssueActivity {
            id: Uuid::new_v4(),
            actor: actor.to_owned(),
            summary: "Review Gate 要求修改，已重新入队".into(),
            created_ms: now,
        });
        issue.updated_ms = now;
        self.reconcile_active_counts();
        Ok(())
    }

    /// Automatically unblock downstream issues whose `blocked_by` dependencies are now all Done.
    pub fn unblock_dependents(&mut self, completed_id: Uuid, actor: &str) -> Vec<Uuid> {
        let done_ids: BTreeSet<Uuid> = self
            .issues
            .iter()
            .filter(|i| i.column == IssueColumn::Done)
            .map(|i| i.id)
            .collect();
        let now = now_epoch_ms();
        let mut woken = Vec::new();
        for issue in &mut self.issues {
            if issue.column == IssueColumn::Blocked
                && issue.blocked_by.contains(&completed_id)
                && issue.blocked_by.iter().all(|dep| done_ids.contains(dep))
            {
                let has_agent = matches!(
                    issue.assignee,
                    IssueAssignee::Agent { .. } | IssueAssignee::Squad { .. }
                );
                issue.column = if has_agent {
                    IssueColumn::Queued
                } else {
                    IssueColumn::Backlog
                };
                issue.updated_ms = now;
                issue.activity.push(IssueActivity {
                    id: Uuid::new_v4(),
                    actor: actor.to_owned(),
                    summary: "所有前置依赖已完成，自动解除阻塞并唤醒".into(),
                    created_ms: now,
                });
                woken.push(issue.id);
            }
        }
        woken
    }

    /// Build a concrete `DispatchPlan` for a specific issue (or claim the highest-priority queued issue).
    pub fn prepare_dispatch(
        &mut self,
        issue_id: Uuid,
        default_workspace: &Path,
        actor: &str,
        role: SpaceRole,
    ) -> Result<DispatchPlan> {
        let Some(issue_snapshot) = self.issues.iter().find(|i| i.id == issue_id).cloned() else {
            bail!("未找到对应任务");
        };
        let blockers = self.unresolved_blockers(&issue_snapshot);
        if !blockers.is_empty() {
            bail!("该任务仍被前置依赖阻塞：{}", blockers.join(", "));
        }
        let agent_id = self
            .effective_agent_for_issue(&issue_snapshot)
            .context("请先将任务指派给智能体或智能体小队")?;
        if !self.can_role_dispatch_agent(role, &agent_id) {
            bail!("当前成员角色无权调用智能体 {agent_id}");
        }
        let agent = self
            .agents
            .iter()
            .find(|a| a.id == agent_id)
            .cloned()
            .unwrap_or_else(|| PoolAgent {
                id: agent_id.clone(),
                display_name: runtime_display_name(&agent_id),
                runtime_id: agent_id.clone(),
                model: None,
                machine: MachineTarget::Local,
                access_scope: AgentAccessScope::Everyone,
                max_concurrent: 2,
                active_runs: 0,
                auto_retry: 1,
                bound_skills: Vec::new(),
                system_instructions: String::new(),
                status: AgentPoolStatus::Idle,
                color_rgb: runtime_accent_color(&agent_id),
                total_runs: 0,
                success_runs: 0,
                total_tokens: 0,
            });
        if !agent.has_capacity() {
            // Leave queued so the concurrency pool claims it when a slot frees up
            if let Some(issue) = self.issues.iter_mut().find(|i| i.id == issue_id) {
                issue.column = IssueColumn::Queued;
                issue.updated_ms = now_epoch_ms();
            }
            bail!(
                "智能体 {} 当前并发已满（{}/{}），任务已进入排队池等待槽位",
                agent.display_name,
                agent.active_runs,
                agent.max_concurrent
            );
        }

        let workspace = issue_snapshot
            .linked_workspace
            .clone()
            .unwrap_or_else(|| default_workspace.to_path_buf());
        let (stage_label, squad_skills, stage_instruction) = match &issue_snapshot.assignee {
            IssueAssignee::Squad { squad_id } => self
                .squads
                .iter()
                .find(|s| s.id == *squad_id)
                .map(|sq| {
                    let st = sq.stages.get(issue_snapshot.current_stage_idx);
                    (
                        st.map(|s| format!("{} · {}", sq.name, s.name)),
                        sq.bound_skills.clone(),
                        st.map(|s| s.instruction.clone()).unwrap_or_default(),
                    )
                })
                .unwrap_or((None, Vec::new(), String::new())),
            _ => (None, Vec::new(), String::new()),
        };

        let mut all_skills = BTreeSet::new();
        for s in &agent.bound_skills {
            all_skills.insert(s.clone());
        }
        for s in &squad_skills {
            all_skills.insert(s.clone());
        }
        let skill_context = load_bound_skill_playbooks(&workspace, &all_skills);

        let prompt = build_dispatch_prompt(
            &issue_snapshot,
            &agent,
            stage_label.as_deref(),
            &stage_instruction,
            &skill_context,
        );
        let machine = if issue_snapshot.target_machine.is_remote() {
            issue_snapshot.target_machine.clone()
        } else {
            agent.machine.clone()
        };

        let now = now_epoch_ms();
        if let Some(issue) = self.issues.iter_mut().find(|i| i.id == issue_id) {
            issue.column = IssueColumn::InProgress;
            issue.last_error = None;
            issue.updated_ms = now;
            issue.activity.push(IssueActivity {
                id: Uuid::new_v4(),
                actor: actor.to_owned(),
                summary: match &stage_label {
                    Some(sl) => format!("派发至 {}（{sl} · {}）", agent.display_name, machine.badge(true)),
                    None => format!("派发至 {}（{}）", agent.display_name, machine.badge(true)),
                },
                created_ms: now,
            });
        }
        self.reconcile_active_counts();

        Ok(DispatchPlan {
            issue_id,
            issue_key: issue_snapshot.key,
            agent_id: agent.id,
            runtime_id: agent.runtime_id,
            model: agent.model,
            workspace,
            use_worktree: issue_snapshot.worktree_isolation,
            machine,
            existing_chat_id: issue_snapshot.linked_chat_id,
            prompt,
            stage_label,
        })
    }

    /// Claim the highest-priority `Queued` issue that has available agent capacity and satisfied dependencies.
    pub fn claim_next_queued(&mut self, default_workspace: &Path) -> Option<DispatchPlan> {
        let mut candidates: Vec<(IssuePriority, u64, Uuid)> = self
            .issues
            .iter()
            .filter(|i| i.column == IssueColumn::Queued && !self.is_blocked_by_dependencies(i))
            .filter_map(|i| {
                let agent_id = self.effective_agent_for_issue(i)?;
                let has_cap = self
                    .agents
                    .iter()
                    .find(|a| a.id == agent_id)
                    .is_some_and(PoolAgent::has_capacity);
                has_cap.then_some((i.priority, i.created_ms, i.id))
            })
            .collect();
        // Highest priority first, then FIFO by created_ms
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let (_, _, next_id) = candidates.into_iter().next()?;
        self.prepare_dispatch(next_id, default_workspace, "调度器", SpaceRole::Owner)
            .ok()
    }

    /// Record chat linkage as soon as the run spawns.
    pub fn link_issue_chat(&mut self, issue_id: Uuid, chat_id: Uuid, workspace: PathBuf) {
        if let Some(issue) = self.issues.iter_mut().find(|i| i.id == issue_id) {
            issue.linked_chat_id = Some(chat_id);
            issue.linked_workspace = Some(workspace);
            issue.updated_ms = now_epoch_ms();
        }
    }

    /// Handle completion or failure of an issue's agent run.
    /// Returns `Some(issue_id)` if the issue should immediately be dispatched for a Squad Handoff or Auto-Retry!
    pub fn finish_issue_run(
        &mut self,
        issue_id: Uuid,
        agent_id: &str,
        succeeded: bool,
        summary: String,
        tokens: u64,
        elapsed_ms: u64,
    ) -> (Option<Uuid>, Option<String>) {
        let now = now_epoch_ms();
        let mut auto_retry_limit = 0u8;
        if let Some(agent) = self.agents.iter_mut().find(|a| a.id == agent_id) {
            agent.total_runs += 1;
            if succeeded {
                agent.success_runs += 1;
            }
            agent.total_tokens = agent.total_tokens.saturating_add(tokens);
            auto_retry_limit = agent.auto_retry;
        }

        let Some(issue_idx) = self.issues.iter().position(|i| i.id == issue_id) else {
            self.reconcile_active_counts();
            return (None, None);
        };

        let squad_next_stage = if succeeded {
            if let IssueAssignee::Squad { squad_id } = self.issues[issue_idx].assignee {
                let next_idx = self.issues[issue_idx].current_stage_idx + 1;
                self.squads
                    .iter()
                    .find(|s| s.id == squad_id)
                    .and_then(|sq| sq.stages.get(next_idx).cloned().map(|st| (squad_id, next_idx, st)))
            } else {
                None
            }
        } else {
            None
        };

        let mut next_dispatch = None;
        let mut notify_message = None;

        if succeeded {
            let issue = &mut self.issues[issue_idx];
            issue.tokens_used = issue.tokens_used.saturating_add(tokens);
            issue.elapsed_ms = issue.elapsed_ms.saturating_add(elapsed_ms);
            issue.last_output_summary = Some(summary.clone());
            issue.last_error = None;
            issue.updated_ms = now;
            issue.comments.push(IssueComment {
                id: Uuid::new_v4(),
                author: runtime_display_name(agent_id),
                is_agent: true,
                body: summary.clone(),
                created_ms: now,
            });

            if let Some((squad_id, next_idx, next_stage)) = squad_next_stage {
                issue.current_stage_idx = next_idx;
                issue.column = IssueColumn::Queued;
                issue.activity.push(IssueActivity {
                    id: Uuid::new_v4(),
                    actor: runtime_display_name(agent_id),
                    summary: format!(
                        "阶段完成，自动交接下一阶段「{}」→ {}",
                        next_stage.name,
                        runtime_display_name(&next_stage.agent_id)
                    ),
                    created_ms: now,
                });
                if let Some(sq) = self.squads.iter_mut().find(|s| s.id == squad_id) {
                    sq.total_handoffs += 1;
                }
                next_dispatch = Some(issue_id);
            } else {
                issue.column = IssueColumn::InReview;
                issue.review_state = ReviewGateState::PendingReview {
                    summary: summary.clone(),
                    requested_ms: now,
                };
                issue.activity.push(IssueActivity {
                    id: Uuid::new_v4(),
                    actor: runtime_display_name(agent_id),
                    summary: "执行完成，已提交人工 Review Gate 待评审".into(),
                    created_ms: now,
                });
                notify_message = Some(format!(
                    "[待评审] {} · {} 已由 {} 完成，等待你的 Review Gate 审批。\n摘要：{}",
                    issue.key,
                    issue.title,
                    runtime_display_name(agent_id),
                    truncate_chars(&summary, 280)
                ));
            }
        } else {
            let issue = &mut self.issues[issue_idx];
            issue.elapsed_ms = issue.elapsed_ms.saturating_add(elapsed_ms);
            issue.last_error = Some(summary.clone());
            issue.updated_ms = now;
            if issue.retry_count < auto_retry_limit {
                issue.retry_count += 1;
                issue.column = IssueColumn::Queued;
                issue.activity.push(IssueActivity {
                    id: Uuid::new_v4(),
                    actor: "调度器".into(),
                    summary: format!(
                        "执行失败（{}），触发第 {}/{} 次自动重试",
                        truncate_chars(&summary, 80),
                        issue.retry_count,
                        auto_retry_limit
                    ),
                    created_ms: now,
                });
                next_dispatch = Some(issue_id);
            } else {
                issue.column = IssueColumn::Blocked;
                issue.activity.push(IssueActivity {
                    id: Uuid::new_v4(),
                    actor: runtime_display_name(agent_id),
                    summary: format!("执行受阻：{}", truncate_chars(&summary, 120)),
                    created_ms: now,
                });
                notify_message = Some(format!(
                    "[任务阻塞] {} · {} 执行失败：{}",
                    issue.key,
                    issue.title,
                    truncate_chars(&summary, 280)
                ));
            }
        }

        self.reconcile_active_counts();
        (next_dispatch, notify_message)
    }

    /// Apply a remote mutation from Mobile Web Companion, Paired Desktop, or IM Webhook with full RBAC checks.
    pub fn apply_remote_action(
        &mut self,
        action: RemoteSpaceAction,
        actor: &str,
        role: SpaceRole,
        default_workspace: &Path,
    ) -> Result<(String, Option<Uuid>)> {
        match action {
            RemoteSpaceAction::CreateIssue {
                title,
                description,
                priority,
                assignee,
                worktree_isolation,
                auto_dispatch,
                labels,
                source_channel,
            } => {
                if self.mode == SpaceMode::SharedTeam && !role.can_mutate_issues() {
                    bail!("当前角色无权创建任务");
                }
                if title.trim().is_empty() {
                    bail!("任务标题不能为空");
                }
                let issue = self.create_issue(
                    title,
                    description,
                    priority,
                    assignee,
                    MachineTarget::Local,
                    worktree_isolation,
                    Vec::new(),
                    labels,
                    actor,
                    source_channel,
                    Some(default_workspace.to_path_buf()),
                    auto_dispatch,
                );
                let dispatch = (auto_dispatch && issue.column == IssueColumn::Queued).then_some(issue.id);
                Ok((format!("已创建任务 {} · {}", issue.key, issue.title), dispatch))
            }
            RemoteSpaceAction::MoveIssue { issue_id, column } => {
                if self.mode == SpaceMode::SharedTeam && !role.can_mutate_issues() {
                    bail!("当前角色无权移动任务");
                }
                let woken = self.move_issue(issue_id, column, actor)?;
                Ok((format!("任务状态已更新为 {}", column.label(true)), woken.into_iter().next()))
            }
            RemoteSpaceAction::AssignIssue { issue_id, assignee } => {
                if self.mode == SpaceMode::SharedTeam && !role.can_mutate_issues() {
                    bail!("当前角色无权重新指派任务");
                }
                self.assign_issue(issue_id, assignee, actor, role)?;
                Ok(("已更新任务指派".into(), None))
            }
            RemoteSpaceAction::DispatchIssue { issue_id } => {
                if self.mode == SpaceMode::SharedTeam && !role.can_mutate_issues() {
                    bail!("当前角色无权派发任务");
                }
                Ok(("已提交派发请求".into(), Some(issue_id)))
            }
            RemoteSpaceAction::ApproveReview { issue_id } => {
                let woken = self.approve_review(issue_id, actor, role)?;
                Ok(("已通过 Review Gate".into(), woken.into_iter().next()))
            }
            RemoteSpaceAction::RequestChanges { issue_id, feedback } => {
                self.request_changes(issue_id, actor, role, feedback)?;
                Ok(("已退回修改并重新入队".into(), Some(issue_id)))
            }
            RemoteSpaceAction::AddComment {
                issue_id,
                body,
                steer_if_running: _,
            } => {
                if self.mode == SpaceMode::SharedTeam && !role.can_comment() {
                    bail!("只读角色无法发表评论");
                }
                self.add_comment(issue_id, actor, false, body)?;
                Ok(("评论已发布".into(), None))
            }
            RemoteSpaceAction::ToggleSubIssue {
                issue_id,
                sub_issue_id,
            } => {
                if self.mode == SpaceMode::SharedTeam && !role.can_mutate_issues() {
                    bail!("当前角色无权更新子任务");
                }
                self.toggle_sub_issue(issue_id, sub_issue_id)?;
                Ok(("已切换子任务状态".into(), None))
            }
        }
    }

    pub fn attention_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| matches!(i.column, IssueColumn::InReview | IssueColumn::Blocked))
            .count()
    }

    pub fn running_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.column == IssueColumn::InProgress)
            .count()
    }
}

// ── Skills Compounding (`SKILL.md` Writer & Reader) ──────────────────────────

pub fn sanitize_skill_slug(raw: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_owned();
    if slug.is_empty() {
        format!("skill-{}", &Uuid::new_v4().to_string()[..8])
    } else {
        slug
    }
}

/// Write a real standards-compliant `SKILL.md` playbook into `<workspace>/.agents/skills/<slug>/SKILL.md`
/// so Kar, Claude Code, Codex, Cursor, and Kwork Agent Space can all reuse it.
pub fn compound_skill_to_workspace(
    workspace: &Path,
    name: &str,
    description: &str,
    playbook_body: &str,
) -> Result<(String, PathBuf)> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        bail!("技能名称不能为空");
    }
    let slug = sanitize_skill_slug(clean_name);
    let skill_dir = workspace.join(".agents").join("skills").join(&slug);
    fs::create_dir_all(&skill_dir)?;
    let skill_path = skill_dir.join("SKILL.md");
    let desc = if description.trim().is_empty() {
        format!("Reusable team playbook compounded from Kwork Agent Space: {clean_name}")
    } else {
        description.trim().replace('\n', " ")
    };
    let content = format!(
        "---\nname: {slug}\ndescription: {desc}\n---\n\n# {clean_name}\n\n{}\n",
        playbook_body.trim()
    );
    fs::write(&skill_path, content)?;
    Ok((slug, skill_path))
}

/// Draft a reusable `SKILL.md` playbook body from a solved `SpaceIssue`.
pub fn draft_skill_from_issue(issue: &SpaceIssue) -> (String, String, String) {
    let title = format!("playbook-{}", issue.key.to_ascii_lowercase());
    let desc = format!("Workflow playbook distilled from {}: {}", issue.key, issue.title);
    let mut body = String::new();
    body.push_str("## Goal\n");
    body.push_str(&issue.title);
    body.push_str("\n\n");
    if !issue.description.is_empty() {
        body.push_str("## Context & Constraints\n");
        body.push_str(&issue.description);
        body.push_str("\n\n");
    }
    if !issue.sub_issues.is_empty() {
        body.push_str("## Checklist\n");
        for sub in &issue.sub_issues {
            body.push_str(&format!("- [{}] {}\n", if sub.done { "x" } else { " " }, sub.title));
        }
        body.push('\n');
    }
    if let Some(ref out) = issue.last_output_summary {
        body.push_str("## Verified Resolution Pattern\n");
        body.push_str(out);
        body.push('\n');
    }
    (title, desc, body)
}

fn load_bound_skill_playbooks(workspace: &Path, skills: &BTreeSet<String>) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for slug in skills {
        let candidates = [
            workspace.join(".agents").join("skills").join(slug).join("SKILL.md"),
            workspace.join(".claude").join("skills").join(slug).join("SKILL.md"),
            workspace.join("skills").join(slug).join("SKILL.md"),
        ];
        if let Some(body) = candidates.iter().find_map(|p| fs::read_to_string(p).ok()) {
            out.push_str(&format!(
                "\n--- Bound Skill: `{slug}` ---\n{}\n",
                truncate_chars(&body, 3200)
            ));
        } else {
            out.push_str(&format!("\n- Apply workspace skill: `{slug}`\n"));
        }
    }
    out
}

fn build_dispatch_prompt(
    issue: &SpaceIssue,
    agent: &PoolAgent,
    stage_label: Option<&str>,
    stage_instruction: &str,
    skill_context: &str,
) -> String {
    let mut parts = Vec::new();
    parts.push(format!("[Kwork Agent Space Task {}] {}", issue.key, issue.title));
    if let Some(stage) = stage_label {
        parts.push(format!("Squad Stage: {stage}"));
    }
    if !agent.system_instructions.trim().is_empty() {
        parts.push(format!("Agent Guidelines:\n{}", agent.system_instructions.trim()));
    }
    if !stage_instruction.trim().is_empty() {
        parts.push(format!("Stage Objective:\n{}", stage_instruction.trim()));
    }
    if !issue.description.trim().is_empty() {
        parts.push(format!("Task Description:\n{}", issue.description.trim()));
    }
    if !issue.sub_issues.is_empty() {
        let list = issue
            .sub_issues
            .iter()
            .map(|s| format!("- [{}] {}", if s.done { "x" } else { " " }, s.title))
            .collect::<Vec<_>>()
            .join("\n");
        parts.push(format!("Sub-issues:\n{list}"));
    }
    if let Some(prev) = &issue.last_output_summary {
        parts.push(format!(
            "Previous Stage / Run Handoff Summary:\n{}",
            truncate_chars(prev, 2400)
        ));
    }
    if let ReviewGateState::ChangesRequested { by, note, .. } = &issue.review_state {
        parts.push(format!("Review Gate Feedback from {by}:\n{note}"));
    }
    if !skill_context.trim().is_empty() {
        parts.push(format!("Bound Reusable Skills:{skill_context}"));
    }
    parts.push(
        "When finished, summarize exact files changed, verification performed, and any open questions for human review.".into(),
    );
    parts.join("\n\n")
}

// ── Pure-Rust IM & Webhook Channels Parser & Outbound Dispatcher ─────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboundChannelResult {
    /// Platform URL verification handshake (e.g. Feishu / Slack `url_verification`).
    Challenge(Value),
    /// Parsed actionable task from an IM message or external webhook.
    CreateTask {
        title: String,
        description: String,
        sender: String,
        priority: IssuePriority,
    },
    /// Valid webhook event that does not spawn a task (e.g. bot self-echo or empty ping).
    Ignored(String),
}

/// Parse inbound payloads from Feishu/Lark, Slack, DingTalk, WeCom, Telegram, or Generic JSON webhooks.
pub fn parse_inbound_channel_payload(
    kind: ChannelKind,
    payload: &Value,
) -> InboundChannelResult {
    // 1. Feishu / Slack URL verification challenge
    if payload["type"].as_str() == Some("url_verification")
        && let Some(challenge) = payload["challenge"].as_str()
    {
        return InboundChannelResult::Challenge(json!({ "challenge": challenge }));
    }

    match kind {
        ChannelKind::Feishu => {
            // Feishu event v2 (`event.message.content` is JSON string `{"text":"..."}`) or simple text
            let raw_content = payload
                .pointer("/event/message/content")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| v["text"].as_str().map(str::to_owned))
                .or_else(|| payload["text"].as_str().map(str::to_owned))
                .or_else(|| payload.pointer("/content/text").and_then(Value::as_str).map(str::to_owned));
            let sender = payload
                .pointer("/event/sender/sender_id/open_id")
                .and_then(Value::as_str)
                .or_else(|| payload["sender"].as_str())
                .unwrap_or("飞书用户")
                .to_owned();
            task_from_text(raw_content, sender)
        }
        ChannelKind::Slack => {
            if payload.pointer("/event/bot_id").is_some() {
                return InboundChannelResult::Ignored("skip bot echo".into());
            }
            let text = payload
                .pointer("/event/text")
                .and_then(Value::as_str)
                .or_else(|| payload["text"].as_str())
                .map(str::to_owned);
            let sender = payload
                .pointer("/event/user")
                .and_then(Value::as_str)
                .or_else(|| payload["user_name"].as_str())
                .unwrap_or("Slack User")
                .to_owned();
            task_from_text(text, sender)
        }
        ChannelKind::DingTalk => {
            let text = payload
                .pointer("/text/content")
                .and_then(Value::as_str)
                .or_else(|| payload["content"].as_str())
                .map(str::to_owned);
            let sender = payload["senderNick"]
                .as_str()
                .or_else(|| payload["sender"].as_str())
                .unwrap_or("钉钉用户")
                .to_owned();
            task_from_text(text, sender)
        }
        ChannelKind::WeCom => {
            let text = payload
                .pointer("/text/content")
                .and_then(Value::as_str)
                .or_else(|| payload["Content"].as_str())
                .or_else(|| payload["content"].as_str())
                .map(str::to_owned);
            let sender = payload["FromUserName"]
                .as_str()
                .or_else(|| payload["sender"].as_str())
                .unwrap_or("企微成员")
                .to_owned();
            task_from_text(text, sender)
        }
        ChannelKind::Telegram => {
            let text = payload
                .pointer("/message/text")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let sender = payload
                .pointer("/message/from/username")
                .and_then(Value::as_str)
                .or_else(|| payload.pointer("/message/from/first_name").and_then(Value::as_str))
                .unwrap_or("Telegram User")
                .to_owned();
            task_from_text(text, sender)
        }
        ChannelKind::GenericWebhook => {
            let title = payload["title"]
                .as_str()
                .or_else(|| payload["text"].as_str())
                .or_else(|| payload["message"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(title) = title else {
                return InboundChannelResult::Ignored("empty generic payload".into());
            };
            let description = payload["description"]
                .as_str()
                .or_else(|| payload["body"].as_str())
                .unwrap_or("")
                .trim()
                .to_owned();
            let sender = payload["sender"]
                .as_str()
                .or_else(|| payload["author"].as_str())
                .unwrap_or("Webhook")
                .to_owned();
            let priority = match payload["priority"].as_str().map(str::to_ascii_lowercase).as_deref() {
                Some("urgent") => IssuePriority::Urgent,
                Some("high") => IssuePriority::High,
                Some("low") => IssuePriority::Low,
                _ => IssuePriority::Medium,
            };
            InboundChannelResult::CreateTask {
                title: truncate_chars(title, 120),
                description,
                sender,
                priority,
            }
        }
    }
}

fn task_from_text(text: Option<String>, sender: String) -> InboundChannelResult {
    let Some(raw) = text else {
        return InboundChannelResult::Ignored("no message text".into());
    };
    let clean = raw.trim();
    if clean.is_empty() {
        return InboundChannelResult::Ignored("empty text".into());
    }
    let priority = if clean.contains("紧急") || clean.to_ascii_lowercase().contains("urgent") || clean.contains("P0") {
        IssuePriority::Urgent
    } else if clean.contains("高优") || clean.contains("P1") || clean.to_ascii_lowercase().contains("high") {
        IssuePriority::High
    } else {
        IssuePriority::Medium
    };
    let mut lines = clean.lines();
    let first = lines.next().unwrap_or(clean).trim();
    let rest = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
    InboundChannelResult::CreateTask {
        title: truncate_chars(first, 100),
        description: if rest.is_empty() { clean.to_owned() } else { rest },
        sender,
        priority,
    }
}

/// Format and POST an outbound notification to Feishu / DingTalk / WeCom / Slack / Telegram / Generic Webhook.
pub fn send_channel_notification(connector: &ChannelConnector, text: &str) -> Result<()> {
    let url = connector.outbound_webhook_url.trim();
    if url.is_empty() {
        bail!("未配置出站 Webhook URL");
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        bail!("Webhook URL 必须以 http:// 或 https:// 开头");
    }
    let body = build_outbound_channel_body(connector.kind, text);
    let payload = serde_json::to_string(&body)?;
    let resp = ureq::post(url)
        .header("content-type", "application/json")
        .send(payload.as_bytes())
        .map_err(|e| anyhow::anyhow!("发送 {} 通知失败：{e}", connector.kind.label(true)))?;
    if !resp.status().is_success() {
        bail!("{} 返回非成功状态：{}", connector.kind.label(true), resp.status());
    }
    Ok(())
}

pub fn build_outbound_channel_body(kind: ChannelKind, text: &str) -> Value {
    match kind {
        ChannelKind::Feishu => json!({
            "msg_type": "text",
            "content": { "text": text }
        }),
        ChannelKind::DingTalk => json!({
            "msgtype": "markdown",
            "markdown": {
                "title": "Kwork Agent Space",
                "text": format!("### Kwork Agent Space\n\n{text}")
            }
        }),
        ChannelKind::WeCom => json!({
            "msgtype": "markdown",
            "markdown": { "content": format!("**Kwork Agent Space**\n{text}") }
        }),
        ChannelKind::Slack => json!({
            "text": format!("*Kwork Agent Space*\n{text}")
        }),
        ChannelKind::Telegram => json!({
            "text": format!("Kwork Agent Space\n\n{text}")
        }),
        ChannelKind::GenericWebhook => json!({
            "source": "kwork-agent-space",
            "text": text,
            "timestamp_ms": now_epoch_ms()
        }),
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

// ── Unit Tests ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> AgentSpaceState {
        let mut state = AgentSpaceState::default();
        state.agents = vec![
            PoolAgent {
                id: "codex".into(),
                display_name: "Codex".into(),
                runtime_id: "codex".into(),
                model: Some("gpt-5.4".into()),
                machine: MachineTarget::Local,
                access_scope: AgentAccessScope::Everyone,
                max_concurrent: 1,
                active_runs: 0,
                auto_retry: 1,
                bound_skills: Vec::new(),
                system_instructions: String::new(),
                status: AgentPoolStatus::Idle,
                color_rgb: 0x10a37f,
                total_runs: 0,
                success_runs: 0,
                total_tokens: 0,
            },
            PoolAgent {
                id: "claude".into(),
                display_name: "Claude Code".into(),
                runtime_id: "claude".into(),
                model: Some("claude-sonnet".into()),
                machine: MachineTarget::Local,
                access_scope: AgentAccessScope::OwnerOnly,
                max_concurrent: 2,
                active_runs: 0,
                auto_retry: 0,
                bound_skills: Vec::new(),
                system_instructions: String::new(),
                status: AgentPoolStatus::Idle,
                color_rgb: 0xd97757,
                total_runs: 0,
                success_runs: 0,
                total_tokens: 0,
            },
        ];
        state.squads.clear();
        state.squads.push(AgentSquad {
            id: Uuid::new_v4(),
            name: "Delivery Squad".into(),
            description: "Code then Review".into(),
            leader_agent_id: "codex".into(),
            stages: vec![
                SquadStage {
                    name: "Code".into(),
                    agent_id: "codex".into(),
                    instruction: "Implement feature".into(),
                    require_review_gate: false,
                },
                SquadStage {
                    name: "Review".into(),
                    agent_id: "claude".into(),
                    instruction: "Review diff".into(),
                    require_review_gate: true,
                },
            ],
            human_reviewer_ids: vec![state.members[0].id],
            bound_skills: Vec::new(),
            color_rgb: 0x4779e9,
            total_handoffs: 0,
        });
        state
    }

    #[test]
    fn rbac_enforces_shared_team_agent_scope_and_review_gates() {
        let mut state = test_state();
        state.mode = SpaceMode::SharedTeam;

        assert!(state.can_role_dispatch_agent(SpaceRole::Member, "codex"));
        assert!(!state.can_role_dispatch_agent(SpaceRole::Member, "claude"));
        assert!(state.can_role_dispatch_agent(SpaceRole::Owner, "claude"));
        assert!(!state.can_role_dispatch_agent(SpaceRole::Viewer, "codex"));

        let issue = state.create_issue(
            "Fix auth".into(),
            "".into(),
            IssuePriority::High,
            IssueAssignee::Agent { agent_id: "codex".into() },
            MachineTarget::Local,
            false,
            vec![],
            vec![],
            "Owner",
            None,
            None,
            false,
        );
        assert!(state.approve_review(issue.id, "GuestUser", SpaceRole::Guest).is_err());
        assert!(state.approve_review(issue.id, "MemberA", SpaceRole::Member).is_ok());
    }

    #[test]
    fn concurrency_queue_dependency_wakeup_and_squad_handoff_work_end_to_end() {
        let mut state = test_state();
        let tmp = std::env::temp_dir().join(format!("kwork-space-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();

        let squad_id = state.squads[0].id;
        let first = state.create_issue(
            "Build API".into(),
            "Add endpoint".into(),
            IssuePriority::High,
            IssueAssignee::Squad { squad_id },
            MachineTarget::Local,
            true,
            vec![],
            vec!["backend".into()],
            "Leon",
            None,
            Some(tmp.clone()),
            true,
        );
        // Second issue depends on `first` -> starts Blocked!
        let second = state.create_issue(
            "Build UI".into(),
            "Wire board".into(),
            IssuePriority::Medium,
            IssueAssignee::Agent { agent_id: "codex".into() },
            MachineTarget::Local,
            false,
            vec![first.id],
            vec![],
            "Leon",
            None,
            Some(tmp.clone()),
            true,
        );
        assert_eq!(
            state.issues.iter().find(|i| i.id == second.id).unwrap().column,
            IssueColumn::Blocked
        );

        // Claim Stage 0 (codex)
        let plan0 = state.claim_next_queued(&tmp).expect("stage 0 claimed");
        assert_eq!(plan0.issue_id, first.id);
        assert_eq!(plan0.agent_id, "codex");
        assert!(plan0.use_worktree);

        // Concurrency cap for codex is 1 -> cannot claim another codex issue while busy
        let third = state.create_issue(
            "Other task".into(),
            "".into(),
            IssuePriority::Urgent,
            IssueAssignee::Agent { agent_id: "codex".into() },
            MachineTarget::Local,
            false,
            vec![],
            vec![],
            "Leon",
            None,
            Some(tmp.clone()),
            true,
        );
        assert!(state.prepare_dispatch(third.id, &tmp, "Leon", SpaceRole::Owner).is_err());

        // Stage 0 completes -> auto-handoffs to Stage 1 (claude)!
        let (handoff_id, notify0) = state.finish_issue_run(first.id, "codex", true, "API implemented".into(), 1200, 5000);
        assert_eq!(handoff_id, Some(first.id));
        assert!(notify0.is_none());
        assert_eq!(state.squads[0].total_handoffs, 1);

        let plan1 = state
            .prepare_dispatch(first.id, &tmp, "调度器", SpaceRole::Owner)
            .expect("stage 1 dispatched");
        assert_eq!(plan1.agent_id, "claude");
        assert!(plan1.prompt.contains("API implemented"));

        // Stage 1 completes -> enters Review Gate (`InReview`) with notification!
        let (handoff_id2, notify1) = state.finish_issue_run(first.id, "claude", true, "LGTM, tests pass".into(), 800, 3000);
        assert!(handoff_id2.is_none());
        assert!(notify1.is_some());
        let first_after = state.issues.iter().find(|i| i.id == first.id).unwrap();
        assert_eq!(first_after.column, IssueColumn::InReview);
        assert_eq!(first_after.tokens_used, 2000);

        // Approve Review Gate -> `first` becomes Done AND `second` automatically wakes to Queued!
        let woken = state.approve_review(first.id, "Leon", SpaceRole::Owner).unwrap();
        assert_eq!(woken, vec![second.id]);
        assert_eq!(
            state.issues.iter().find(|i| i.id == second.id).unwrap().column,
            IssueColumn::Queued
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn compound_skill_writes_skill_md_and_injects_into_dispatch_prompt() {
        let mut state = test_state();
        let tmp = std::env::temp_dir().join(format!("kwork-skill-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();

        let (slug, path) = compound_skill_to_workspace(
            &tmp,
            "Zero-Downtime DB Migration",
            "Always run expand-and-contract migrations",
            "1. Add nullable column\n2. Backfill\n3. Switch reads",
        )
        .unwrap();
        assert_eq!(slug, "zero-downtime-db-migration");
        assert!(path.is_file());

        state.agents[0].bound_skills.push(slug);
        let issue = state.create_issue(
            "Migrate users table".into(),
            "".into(),
            IssuePriority::Medium,
            IssueAssignee::Agent { agent_id: "codex".into() },
            MachineTarget::Local,
            false,
            vec![],
            vec![],
            "Leon",
            None,
            Some(tmp.clone()),
            true,
        );
        let plan = state.prepare_dispatch(issue.id, &tmp, "Leon", SpaceRole::Owner).unwrap();
        assert!(plan.prompt.contains("Zero-Downtime DB Migration"));
        assert!(plan.prompt.contains("Add nullable column"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn channel_parsers_handle_feishu_slack_dingtalk_wecom_telegram() {
        // Feishu challenge
        let ch = parse_inbound_channel_payload(
            ChannelKind::Feishu,
            &json!({"type": "url_verification", "challenge": "abc-123"}),
        );
        assert_eq!(ch, InboundChannelResult::Challenge(json!({"challenge": "abc-123"})));

        // Feishu message
        let msg = parse_inbound_channel_payload(
            ChannelKind::Feishu,
            &json!({
                "event": {
                    "sender": { "sender_id": { "open_id": "ou_test" } },
                    "message": { "content": "{\"text\":\"紧急：修复登录页崩溃\\n补充日志见 Sentry\"}" }
                }
            }),
        );
        match msg {
            InboundChannelResult::CreateTask { title, priority, sender, .. } => {
                assert!(title.contains("修复登录页崩溃"));
                assert_eq!(priority, IssuePriority::Urgent);
                assert_eq!(sender, "ou_test");
            }
            other => panic!("expected CreateTask, got {other:?}"),
        }

        // Slack bot echo ignored
        assert!(matches!(
            parse_inbound_channel_payload(ChannelKind::Slack, &json!({"event":{"bot_id":"B1","text":"hi"}})),
            InboundChannelResult::Ignored(_)
        ));

        // DingTalk message
        assert!(matches!(
            parse_inbound_channel_payload(ChannelKind::DingTalk, &json!({"senderNick":"张三","text":{"content":"跑一下全量测试"}})),
            InboundChannelResult::CreateTask { .. }
        ));

        // Telegram message
        assert!(matches!(
            parse_inbound_channel_payload(ChannelKind::Telegram, &json!({"message":{"from":{"username":"leon"},"text":"Deploy staging"}})),
            InboundChannelResult::CreateTask { .. }
        ));
    }

    #[test]
    fn persistence_round_trips_cleanly() {
        let mut state = test_state();
        state.mode = SpaceMode::SharedTeam;
        state.create_issue(
            "Ship Agent Space".into(),
            "Kanban + Squads".into(),
            IssuePriority::High,
            IssueAssignee::Agent { agent_id: "codex".into() },
            MachineTarget::Local,
            false,
            vec![],
            vec!["space".into()],
            "Leon",
            None,
            None,
            false,
        );
        let tmp = std::env::temp_dir().join(format!("kwork-persist-test-{}", Uuid::new_v4()));
        state.save(&tmp).unwrap();
        let loaded = AgentSpaceState::load_or_default(&tmp);
        assert_eq!(loaded.mode, SpaceMode::SharedTeam);
        assert_eq!(loaded.issues.len(), 1);
        assert_eq!(loaded.issues[0].key, "KW-1");
        let _ = fs::remove_dir_all(&tmp);
    }
}
